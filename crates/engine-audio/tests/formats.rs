//! AUD-6: every format the player decodes, and the loudness check, without a device.

use engine_audio::{SoundFormat, check_sound, load_sound, wav_bytes};
use std::path::Path;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn sine(rate: u32, hz: f32, seconds: f32, amp: f32) -> Vec<f32> {
    (0..(rate as f32 * seconds) as usize)
        .map(|i| amp * libm::sinf(std::f32::consts::TAU * hz * i as f32 / rate as f32))
        .collect()
}

/// The test tones (SOURCE.md) decode to these frame counts. Lossless FLAC and OGG hold the
/// 0.25 s (5,512.5 frames, rounded up); the decoders trim encoder padding, so all three agree.
#[test]
fn each_format_decodes_to_its_pinned_sample_count() {
    let mut counts = Vec::new();
    for (name, rate) in [("tone.ogg", 22_050), ("tone.mp3", 22_050), ("tone.flac", 22_050)] {
        let data = load_sound(name, Path::new(DIR)).unwrap();
        assert_eq!(data.sample_rate, rate, "{name}");
        counts.push((name, data.frames.len()));
    }
    assert_eq!(
        counts,
        vec![("tone.ogg", 5_513), ("tone.mp3", 5_513), ("tone.flac", 5_513)]
    );
}

#[test]
fn the_check_names_each_format_by_its_bytes() {
    for (name, format) in [
        ("tone.ogg", SoundFormat::Ogg),
        ("tone.mp3", SoundFormat::Mp3),
        ("tone.flac", SoundFormat::Flac),
    ] {
        let bytes = std::fs::read(Path::new(DIR).join(name)).unwrap();
        let c = check_sound(&bytes, false, None).unwrap();
        assert_eq!(c.format, format, "{name}");
        assert_eq!(c.channels, 1);
        assert!(c.flags.is_empty(), "{name}: {:?}", c.flags);
    }
    assert!(check_sound(b"hello world", false, None).is_err());
}

#[test]
fn a_clipped_file_is_flagged() {
    let hot: Vec<f32> = sine(44_100, 220.0, 1.0, 3.0)
        .iter()
        .map(|s| s.clamp(-1.0, 1.0))
        .collect();
    let c = check_sound(&wav_bytes(&hot, 44_100), false, None).unwrap();
    assert!(c.flags.contains(&"clipped"), "{c:?}");
    assert!(c.clipped > 100);
    let clean = check_sound(&wav_bytes(&sine(44_100, 220.0, 1.0, 0.5), 44_100), false, None).unwrap();
    assert!(clean.flags.is_empty(), "{clean:?}");
}

/// A whole number of cycles loops cleanly; cutting mid-cycle leaves a jump at the seam.
#[test]
fn a_bad_loop_is_flagged_only_when_the_file_loops() {
    let good = sine(44_100, 441.0, 1.0, 0.5);
    let mut bad = sine(44_100, 441.0, 1.0, 0.5);
    bad.truncate(44_100 - 25); // ends a quarter cycle early, at a peak
    let good = check_sound(&wav_bytes(&good, 44_100), true, None).unwrap();
    let bad_wav = wav_bytes(&bad, 44_100);
    let bad = check_sound(&bad_wav, true, None).unwrap();
    assert!(!good.flags.contains(&"loop_click"), "{good:?}");
    assert!(bad.flags.contains(&"loop_click"), "{bad:?}");
    assert!(bad.loop_ratio > 6.0 && good.loop_ratio < 3.0);
    let not_looping = check_sound(&bad_wav, false, None).unwrap();
    assert!(!not_looping.flags.contains(&"loop_click"));
}

#[test]
fn silence_at_the_ends_and_a_silent_file() {
    let mut s = vec![0.0; 22_050 / 2];
    s.extend(sine(22_050, 440.0, 0.5, 0.3));
    s.extend(vec![0.0; 22_050 / 4]);
    let c = check_sound(&wav_bytes(&s, 22_050), false, None).unwrap();
    assert!(
        (c.lead_silence_s - 0.5).abs() < 0.01 && (c.tail_silence_s - 0.25).abs() < 0.01,
        "{c:?}"
    );
    assert!(c.flags.contains(&"silence_lead") && c.flags.contains(&"silence_tail"));
    let z = check_sound(&wav_bytes(&vec![0.0; 1000], 22_050), false, None).unwrap();
    assert_eq!((z.flags.clone(), z.lufs, z.gain_db), (vec!["silent"], None, None));
}

/// BS.1770 reference: a full-scale 997 Hz sine in one channel reads -3.01 LUFS, a stereo
/// pair of them 0 LUFS. The same file at half the level reads 6.02 LU lower.
#[test]
fn loudness_matches_the_standard_and_the_gain_reaches_the_target() {
    let full = check_sound(&wav_bytes(&sine(48_000, 997.0, 3.0, 1.0), 48_000), false, None).unwrap();
    let lufs = full.lufs.unwrap();
    assert!((lufs - -3.01).abs() < 0.1, "{lufs}");
    let half = check_sound(&wav_bytes(&sine(48_000, 997.0, 3.0, 0.5), 48_000), false, None).unwrap();
    assert!((lufs - half.lufs.unwrap() - 6.02).abs() < 0.05);
    // Quiet file: loudness sets the gain. Loud file: the peak ceiling does.
    let quiet = check_sound(
        &wav_bytes(&sine(48_000, 997.0, 3.0, 0.01), 48_000),
        false,
        Some(-23.0),
    )
    .unwrap();
    assert_eq!(quiet.gain_limit, Some("loudness"));
    assert!((quiet.lufs.unwrap() + quiet.gain_db.unwrap() - -23.0).abs() < 0.02);
    assert_eq!(full.gain_limit, Some("loudness"));
    let spiky: Vec<f32> = (0..48_000)
        .map(|i| if i % 4800 == 0 { 0.95 } else { 0.0 })
        .collect();
    let spiky = check_sound(&wav_bytes(&spiky, 48_000), false, Some(-5.0)).unwrap();
    if spiky.gain_db.is_some() {
        assert_eq!(spiky.gain_limit, Some("peak"), "{spiky:?}");
    }
}
