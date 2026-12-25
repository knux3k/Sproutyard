//! Music flow (decisions 0503, 0504, roadmap AUD-7), checked without ears through offline
//! mixdowns of the player's own code. Music that the next scene names again goes on across a
//! scene change with no gap or restart; a section asked for mid-bar is heard from the next bar
//! line, a tick late at most; a stinger waits for the beat; a cross-fade waits for the bar;
//! a player started late (after a load) places the stems where the bar clock says.

use engine_audio::{AudioModule, MusicBar, Player};
use engine_core::module::{EventLog, SceneChange};
use engine_core::{Module, Sim};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const RATE: u32 = 48_000;
const DT: f32 = 1.0 / 60.0;
/// Frames per tick at 48 kHz and 60 Hz.
const TICK: usize = 800;
/// Frames per bar at 120 BPM in 4/4.
const BAR: usize = 96_000;

fn layer(sound: &str, at: f32) -> Value {
    json!({ "sound": sound, "at": at, "mix": 0.8, "level": 0.0 })
}

/// A `Music` on entity `id` with `stems` (layer `i` comes in at intensity `i`), with
/// `MusicCues` (120 BPM, 4/4, sections `calm` 0, `full` 3; stinger `hit` on the beat) when
/// `cued`.
fn piece(id: u64, stems: &[&str], intensity: f32, playing: bool, cued: bool) -> Value {
    let layers: Vec<Value> = stems
        .iter()
        .enumerate()
        .map(|(i, s)| layer(&format!("builtin:{s}"), i as f32))
        .collect();
    let mut c = json!({
        "Music": { "layers": layers, "intensity": intensity, "volume": 0.7, "fade": 0.0, "playing": playing }
    });
    if cued {
        c["MusicCues"] = json!({
            "bpm": 120.0, "beats_per_bar": 4,
            "sections": [ { "name": "calm", "intensity": 0.0 }, { "name": "full", "intensity": 3.0 } ],
            "stingers": [ { "name": "hit", "sound": "builtin:beep", "mix": 0.6, "on_bar": false } ]
        });
    }
    json!({ "id": id, "name": format!("music{id}"), "components": c })
}

fn scene(entities: Vec<Value>) -> String {
    json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": entities }).to_string()
}

fn sim_in(dir: &Path, text: &str) -> Sim {
    let modules = Arc::new(vec![Box::new(AudioModule) as Box<dyn Module>]);
    Sim::with_modules(text, None, 1, modules, dir.to_path_buf()).unwrap()
}

/// Renders `ticks` ticks, calling `before(t, sim)` ahead of each step.
fn render(sim: &mut Sim, ticks: u64, mut before: impl FnMut(u64, &mut Sim)) -> Vec<[f32; 2]> {
    let mut p = Player::offline(PathBuf::from("."), RATE).unwrap();
    let mut out = Vec::new();
    for t in 0..ticks {
        before(t, sim);
        sim.step();
        let problems = p.frame(&mut sim.world, DT);
        assert!(problems.is_empty(), "{problems:?}");
        p.render_frames(TICK, &mut out).unwrap();
    }
    out
}

/// RMS and peak of the left channel.
fn level(frames: &[[f32; 2]]) -> (f32, f32) {
    let sum: f64 = frames.iter().map(|f| f64::from(f[0]) * f64::from(f[0])).sum();
    let peak = frames.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    ((sum / frames.len().max(1) as f64).sqrt() as f32, peak)
}

/// Loudest difference between two renders over `range`, in dB below full scale.
fn diff_db(a: &[[f32; 2]], b: &[[f32; 2]], range: std::ops::Range<usize>) -> f32 {
    let worst = range
        .map(|i| (a[i][0] - b[i][0]).abs().max((a[i][1] - b[i][1]).abs()))
        .fold(0.0f32, f32::max);
    20.0 * worst.max(1e-12).log10()
}

/// First frame where two renders differ by more than `floor`.
fn first_difference(a: &[[f32; 2]], b: &[[f32; 2]], floor: f32) -> Option<usize> {
    (0..a.len().min(b.len()))
        .find(|&i| (a[i][0] - b[i][0]).abs() > floor || (a[i][1] - b[i][1]).abs() > floor)
}

fn events(sim: &Sim, kind: &str) -> Vec<(u64, Value)> {
    sim.world
        .resource::<EventLog>()
        .since(0)
        .filter(|e| e.kind == kind)
        .map(|e| (e.tick, e.detail.clone()))
        .collect()
}

const STEMS: [&str; 3] = ["music_pad", "music_bass", "music_drums"];

/// Renders 360 ticks of scene `a`; with `b`, changes to it before tick 150.
fn across(dir: &Path, a: &str, b: Option<&str>) -> (Vec<[f32; 2]>, Sim) {
    std::fs::write(dir.join("a.scene.json"), a).unwrap();
    if let Some(b) = b {
        std::fs::write(dir.join("b.scene.json"), b).unwrap();
    }
    let mut sim = sim_in(dir, a);
    let out = render(&mut sim, 360, |t, sim| {
        if t == 150 && b.is_some() {
            sim.world.insert_resource(SceneChange {
                path: "b.scene.json".into(),
            });
        }
    });
    (out, sim)
}

#[test]
fn music_named_again_goes_on_across_a_scene_change() {
    let dir = engine_host::temp_dir("music-flow").unwrap();
    for cued in [false, true] {
        let a = scene(vec![piece(1, &STEMS, 2.0, true, cued)]);
        // The next scene names the same stems on another entity id, after other entities.
        let b = scene(vec![
            json!({ "id": 3, "name": "marker", "components": {} }),
            piece(9, &STEMS, 2.0, true, cued),
        ]);
        let (stay, _) = across(dir.path(), &a, None);
        let (moved, mut sim) = across(dir.path(), &a, Some(&b));
        assert!(events(&sim, "scene_change_failed").is_empty());
        // No gap and no restart: the same bytes as music that never left its scene.
        let db = diff_db(&stay, &moved, 0..stay.len());
        assert!(db < -120.0, "cued {cued}: differs by {db:.1} dB");
        // Its level never dips round the change (10 ms windows from 0.1 s before to 0.5 s after).
        let change = 151 * TICK;
        for w in (change - 4_800..change + 24_000).step_by(480) {
            let rms = level(&moved[w..w + 480]).0;
            assert!(rms > 0.01, "cued {cued}: window at frame {w} is quiet ({rms})");
        }
        if cued {
            let bar = sim
                .world
                .query::<&MusicBar>()
                .iter(&sim.world)
                .next()
                .cloned()
                .unwrap();
            assert_eq!(bar.tick, 360, "the bar clock carried on");
        }
        // Other stems start afresh: the old music stops and the new one begins at its start.
        let other = scene(vec![piece(9, &["music_pad", "music_lead"], 2.0, true, cued)]);
        let (fresh, _) = across(dir.path(), &a, Some(&other));
        let restart = first_difference(&stay, &fresh, 1e-4).unwrap();
        assert!(
            (150 * TICK..152 * TICK).contains(&restart),
            "cued {cued}: other stems differ from frame {restart}"
        );
    }
}

#[test]
fn a_section_asked_mid_bar_is_heard_from_the_next_bar_line() {
    let dir = engine_host::temp_dir("music-flow").unwrap();
    let text = scene(vec![piece(1, &STEMS, 0.0, true, true)]);
    let ask = |t: u64, sim: &mut Sim| {
        if t == 50 {
            let mut q = sim.world.query::<&mut MusicBar>();
            q.single_mut(&mut sim.world).unwrap().next = "full".into();
        }
    };
    let mut calm = sim_in(dir.path(), &text);
    let calm_out = render(&mut calm, 300, |_, _| {});
    let mut full = sim_in(dir.path(), &text);
    let full_out = render(&mut full, 300, ask);
    let landed = events(&full, "music_section");
    assert_eq!(landed.len(), 1, "{landed:?}");
    // The bar line at 2 s is music tick 120, which is simulation tick 120 (the piece started
    // on the first tick).
    assert_eq!(
        (landed[0].0, landed[0].1["music_tick"].as_u64()),
        (120, Some(120))
    );
    // The audio: identical up to the bar line, different within one tick after it.
    let from = first_difference(&calm_out, &full_out, 1e-4).unwrap();
    assert!(
        (BAR..BAR + TICK).contains(&from),
        "the section is heard from frame {from}"
    );
    // The bass and drums are in after it: more low and more total energy.
    let after = BAR + 2 * TICK..BAR + 2 * TICK + 48_000;
    let (c, f) = (level(&calm_out[after.clone()]).0, level(&full_out[after]).0);
    assert!(f > c * 1.3, "calm {c} full {f}");
}

#[test]
fn a_stinger_waits_for_the_beat_and_a_crossfade_for_the_bar() {
    let dir = engine_host::temp_dir("music-flow").unwrap();
    let text = scene(vec![
        piece(1, &STEMS, 2.0, true, true),
        piece(2, &["music_pad", "music_lead"], 1.0, false, false),
    ]);
    let mut plain = sim_in(dir.path(), &text);
    let plain_out = render(&mut plain, 300, |_, _| {});
    let mut sim = sim_in(dir.path(), &text);
    let out = render(&mut sim, 300, |t, sim| {
        if t != 40 && t != 130 {
            return;
        }
        let mut q = sim.world.query::<&mut MusicBar>();
        let mut bar = q.single_mut(&mut sim.world).unwrap();
        if t == 40 {
            bar.stinger = "hit".into();
        }
        if t == 130 {
            bar.crossfade_to = 2;
        }
    });
    // The stinger on the beat line at 0.5 s (tick 60), heard from that tick's audio.
    let stung = events(&sim, "music_stinger");
    assert_eq!(stung.len(), 1);
    assert_eq!(stung[0].0, 60);
    let from = first_difference(&plain_out, &out, 1e-4).unwrap();
    assert!(
        (60 * TICK..61 * TICK).contains(&from),
        "the stinger is heard from frame {from}"
    );
    // The cross-fade asked at tick 130 lands on the bar line at 4 s (tick 240).
    let crossed = events(&sim, "music_crossfade");
    assert_eq!(crossed.len(), 1);
    assert_eq!((crossed[0].0, crossed[0].1["to"].as_u64()), (240, Some(2)));
    let ins: Vec<u64> = events(&sim, "music_layer")
        .into_iter()
        .filter(|(_, d)| d["state"] == "in" && d["sound"] == "builtin:music_lead")
        .map(|(t, _)| t)
        .collect();
    assert_eq!(ins, vec![240], "the second piece starts on the bar line");
    // The first piece is gone from the mix: the drums stop on the bar line.
    let outs = events(&sim, "music_layer")
        .into_iter()
        .filter(|(_, d)| d["state"] == "out" && d["sound"] == "builtin:music_drums")
        .count();
    assert_eq!(outs, 1);
}

#[test]
fn a_late_player_places_the_stems_by_the_bar_clock() {
    let dir = engine_host::temp_dir("music-flow").unwrap();
    let text = scene(vec![piece(1, &STEMS, 2.0, true, true)]);
    let mut sim = sim_in(dir.path(), &text);
    let whole = render(&mut sim, 240, |_, _| {});
    // Another run, whose player starts at tick 100 as after a load.
    let mut sim = sim_in(dir.path(), &text);
    for _ in 0..100 {
        sim.step();
    }
    let late = render(&mut sim, 140, |_, _| {});
    // After the music clock's 10 ms lead and a glide, the late player plays what the whole run
    // played (measured: the same samples; the bound leaves room for resampling between two
    // start points).
    let skip = 2_400;
    let a = &whole[100 * TICK + skip..];
    let b = &late[skip..];
    let db = diff_db(a, b, 0..a.len());
    let peak = level(a).1;
    assert!(peak > 0.1);
    assert!(db < -60.0, "the late player is {db:.1} dB off");
}

/// A stem that fails to load is read once, not again every frame: a file written in its place
/// afterwards is not picked up (a hot reload of that file would try again), and the problem is
/// still reported.
#[test]
fn a_stem_that_fails_to_load_is_not_read_every_frame() {
    let dir = engine_host::temp_dir("music-missing").unwrap();
    let mut c = piece(1, &[], 0.0, true, false);
    c["components"]["Music"]["layers"] = json!([layer("stem.wav", 0.0)]);
    let mut sim = sim_in(dir.path(), &scene(vec![c]));
    let mut p = Player::offline(dir.path().to_path_buf(), RATE).unwrap();
    sim.step();
    let first = p.frame(&mut sim.world, DT);
    assert!(first.iter().any(|m| m.contains("stem.wav")), "{first:?}");
    std::fs::write(
        dir.path().join("stem.wav"),
        engine_audio::wav_bytes(&[0.1; 4000], 44_100),
    )
    .unwrap();
    for _ in 0..3 {
        sim.step();
        assert_eq!(p.frame(&mut sim.world, DT), first);
    }
}
