//! Makes the sounds and music the pool was short of (roadmap package AST-13, decision 0561)
//! with the engine's own synth, and adds them to a pool as assets made for the project.
//!
//!     cargo run -p engine-pool --example make_fill -- <pool folder> [--dry-run]
//!
//! Sounds are the 14 `engine_synth::sfx` recipes the pool did not hold yet; music is six
//! short pieces written below as note lists and rendered offline by `engine_synth::score`.
//! Everything is computed (no samples, no provider), so the output is CC0 by the project.
//! The synth renders the same samples for the same score on one build of the engine; other
//! targets may differ in the last bits of a float, so the pool keeps the bytes, not this
//! program's promise to repeat them.

use engine_pool::admit::{Candidate, add};
use engine_pool::{Origin, Pool, PoolFrom, PoolKind, Provenance};
use engine_synth::score::ScoreNote;
use engine_synth::{Score, render_score, sfx, wav_stereo_bytes};
use std::path::Path;

const GENERATOR: &str = "crates/engine-pool/examples/make_fill.rs";
/// Music is rendered at half the CD rate: these pieces have nothing above 10 kHz worth the
/// doubled size in the assets repository.
const MUSIC_RATE: u32 = 22_050;

fn made(
    kind: PoolKind,
    id: &str,
    name: &str,
    tags: &[&str],
    method: String,
    file: &str,
    bytes: Vec<u8>,
) -> Candidate {
    Candidate {
        kind,
        name: name.into(),
        id: Some(id.into()),
        tags: tags.iter().map(|t| (*t).to_string()).collect(),
        source: Provenance {
            origin: Origin::Made,
            library: None,
            page: None,
            source_id: None,
            author: Some("Marionette Contributors".into()),
            retrieved: None,
            downloads: Vec::new(),
            method: Some(method),
            generator: Some(GENERATOR.into()),
        },
        proof: Vec::new(),
        files: vec![(file.into(), bytes)],
        main: Some(file.into()),
        notes: Vec::new(),
        origin_path: None,
        generated_dirs: Vec::new(),
    }
}

/// Mono samples to stereo WAV bytes.
fn mono_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let frames: Vec<[f32; 2]> = samples.iter().map(|s| [*s, *s]).collect();
    wav_stereo_bytes(&frames, rate)
}

/// Tags per recipe: what a game looks the sound up by.
fn sfx_tags(recipe: &str) -> &'static [&'static str] {
    match recipe {
        "coin" => &["coin", "pickup", "collect", "reward"],
        "jump" => &["jump", "player", "platformer"],
        "land" => &["land", "footfall", "player"],
        "hit" => &["hit", "impact", "combat"],
        "hurt" => &["hurt", "damage", "player"],
        "explosion" => &["explosion", "blast", "boom"],
        "laser" => &["laser", "shoot", "sci-fi"],
        "click" => &["click", "ui", "button"],
        "hover" => &["hover", "ui", "focus"],
        "power-up" => &["power-up", "upgrade", "pickup"],
        "door" => &["door", "open", "interact"],
        "footstep" => &["footstep", "step", "walk"],
        "error" => &["error", "ui", "deny", "buzz"],
        "win" => &["win", "success", "jingle"],
        "lose" => &["lose", "fail", "jingle"],
        _ => &[],
    }
}

fn sounds() -> Vec<Candidate> {
    let mut out = Vec::new();
    for recipe in sfx::RECIPES {
        let params = sfx::SfxParams::default();
        let Some(samples) = sfx::render(recipe, &params) else {
            continue;
        };
        let mut tags = vec!["sfx", "synth"];
        tags.extend_from_slice(sfx_tags(recipe));
        out.push(made(
            PoolKind::Sound,
            &format!("sfx-{recipe}"),
            &format!("Sound: {recipe}"),
            &tags,
            format!(
                "rendered by engine-synth sfx recipe `{recipe}` (seed 1, pitch 1, length 1, level 0.8), 16-bit stereo 44.1 kHz WAV"
            ),
            "sound.wav",
            mono_wav(&samples, sfx::RATE),
        ));
    }
    out
}

/// A note list builder: times in beats at `bpm`.
struct Piece {
    bpm: f64,
    notes: Vec<ScoreNote>,
}

impl Piece {
    fn new(bpm: f64) -> Self {
        Self {
            bpm,
            notes: Vec::new(),
        }
    }

    fn note(&mut self, patch: &str, beat: f64, beats: f64, midi: i32, velocity: f32) {
        let spb = 60.0 / self.bpm;
        self.notes.push(ScoreNote {
            at: beat * spb,
            dur: beats * spb,
            note: Some(midi as f32),
            hz: None,
            velocity,
            patch: Some(patch.into()),
            custom: None,
        });
    }

    fn chord(&mut self, patch: &str, beat: f64, beats: f64, root: i32, intervals: &[i32], velocity: f32) {
        for i in intervals {
            self.note(patch, beat, beats, root + i, velocity);
        }
    }

    /// Renders `beats` beats exactly (a loop: the tail of the last notes is cut where the
    /// piece starts again), peak-normalised to 0.8.
    fn render(self, beats: f64) -> Result<Vec<u8>, String> {
        let score = Score {
            rate: MUSIC_RATE,
            voices: 48,
            seconds: beats * 60.0 / self.bpm,
            block: 512,
            notes: self.notes,
            streams: Vec::new(),
            master: Vec::new(),
        };
        let r = render_score(&score, Path::new("."))?;
        let peak = r
            .frames
            .iter()
            .flat_map(|f| f.iter())
            .fold(0.0f32, |m, s| m.max(s.abs()));
        let gain = if peak > 0.0 { 0.8 / peak } else { 1.0 };
        let frames: Vec<[f32; 2]> = r.frames.iter().map(|f| [f[0] * gain, f[1] * gain]).collect();
        Ok(wav_stereo_bytes(&frames, r.rate))
    }
}

const MAJ: &[i32] = &[0, 4, 7];
const MIN: &[i32] = &[0, 3, 7];

/// Calm: slow pad chords under a plucked arpeggio, C major, I-vi-IV-V, 8 bars.
fn calm() -> Result<Vec<u8>, String> {
    let mut p = Piece::new(80.0);
    let prog = [(60, MAJ), (57, MIN), (53, MAJ), (55, MAJ)];
    for bar in 0..8 {
        let (root, q) = prog[bar % 4];
        let b = bar as f64 * 4.0;
        p.chord("pad", b, 4.0, root - 12, q, 0.5);
        for (k, step) in [0, 2, 1, 2, 0, 2, 1, 2].iter().enumerate() {
            p.note("pluck", b + k as f64 * 0.5, 0.4, root + q[*step] + 12, 0.45);
        }
    }
    p.render(32.0)
}

/// Adventure: driving bass and a lead tune, D dorian, 120 bpm, 8 bars.
fn adventure() -> Result<Vec<u8>, String> {
    let mut p = Piece::new(120.0);
    let prog = [(50, MIN), (48, MAJ), (55, MAJ), (50, MIN)];
    let tune = [62, 64, 65, 69, 67, 65, 64, 62, 60, 62, 64, 67, 69, 67, 65, 64];
    for bar in 0..8 {
        let (root, q) = prog[bar % 4];
        let b = bar as f64 * 4.0;
        for e in 0..8 {
            p.note(
                "bass",
                b + e as f64 * 0.5,
                0.4,
                root - 12 + if e % 4 == 3 { 7 } else { 0 },
                0.7,
            );
        }
        p.chord("pad", b, 4.0, root, q, 0.3);
        for k in 0..4 {
            let n = tune[(bar % 4) * 4 + k];
            p.note("lead", b + k as f64, 0.9, n, 0.5);
        }
        p.note("thump", b, 0.2, 36, 0.8);
        p.note("thump", b + 2.0, 0.2, 36, 0.8);
    }
    p.render(32.0)
}

/// Tension: a low ostinato and sparse bells, A minor, 90 bpm, 8 bars.
fn tension() -> Result<Vec<u8>, String> {
    let mut p = Piece::new(90.0);
    for bar in 0..8 {
        let b = bar as f64 * 4.0;
        for e in 0..8 {
            let n = [45, 45, 48, 45, 46, 45, 48, 44][e];
            p.note("bass", b + e as f64 * 0.5, 0.35, n - 12, 0.65);
        }
        if bar % 2 == 1 {
            p.note("bell", b + 1.5, 2.0, if bar % 4 == 1 { 76 } else { 75 }, 0.4);
        }
        p.note("wind", b, 4.0, 57, 0.25);
    }
    p.render(32.0)
}

/// Menu: gentle bells over a pad, F major, 72 bpm, 4 bars.
fn menu() -> Result<Vec<u8>, String> {
    let mut p = Piece::new(72.0);
    let prog = [(53, MAJ), (50, MIN), (46, MAJ), (48, MAJ)];
    for (bar, &(root, q)) in prog.iter().enumerate() {
        let b = bar as f64 * 4.0;
        p.chord("pad", b, 4.0, root, q, 0.45);
        p.note("bell", b, 2.0, root + 24 + q[2], 0.35);
        p.note("bell", b + 2.0, 2.0, root + 24 + q[1], 0.3);
    }
    p.render(16.0)
}

/// Victory: a rising fanfare, C major, about 3 s.
fn victory() -> Result<Vec<u8>, String> {
    let mut p = Piece::new(140.0);
    for (k, n) in [60, 64, 67, 72].iter().enumerate() {
        p.note("lead", k as f64 * 0.5, 0.45, *n, 0.6);
    }
    p.chord("lead", 2.0, 3.0, 72, MAJ, 0.55);
    p.chord("pad", 2.0, 3.0, 48, MAJ, 0.5);
    p.note("thump", 2.0, 0.2, 36, 0.9);
    p.render(7.0)
}

/// Defeat: a falling minor line, about 3 s.
fn defeat() -> Result<Vec<u8>, String> {
    let mut p = Piece::new(100.0);
    for (k, n) in [67, 66, 65, 64].iter().enumerate() {
        p.note("lead", k as f64 * 0.75, 0.7, *n, 0.5);
    }
    p.chord("pad", 3.0, 2.5, 48, MIN, 0.5);
    p.render(5.5)
}

type MusicFn = fn() -> Result<Vec<u8>, String>;

fn music() -> Result<Vec<Candidate>, String> {
    let pieces: [(&str, &str, &[&str], &str, MusicFn); 6] = [
        (
            "music-calm-loop",
            "Music: calm loop",
            &["music", "loop", "calm", "ambient", "synth"],
            "C major, 80 bpm, 8 bars (24 s), pad and pluck",
            calm,
        ),
        (
            "music-adventure-loop",
            "Music: adventure loop",
            &["music", "loop", "adventure", "upbeat", "synth"],
            "D dorian, 120 bpm, 8 bars (16 s), bass, pad, lead, kick",
            adventure,
        ),
        (
            "music-tension-loop",
            "Music: tension loop",
            &["music", "loop", "tension", "dark", "synth"],
            "A minor, 90 bpm, 8 bars (21 s), bass ostinato, bells, wind",
            tension,
        ),
        (
            "music-menu-loop",
            "Music: menu loop",
            &["music", "loop", "menu", "gentle", "synth"],
            "F major, 72 bpm, 4 bars (13 s), pad and bells",
            menu,
        ),
        (
            "music-victory-jingle",
            "Music: victory jingle",
            &["music", "jingle", "victory", "win", "synth"],
            "C major fanfare, 140 bpm, 3 s",
            victory,
        ),
        (
            "music-defeat-jingle",
            "Music: defeat jingle",
            &["music", "jingle", "defeat", "lose", "synth"],
            "falling minor line, 100 bpm, 3.3 s",
            defeat,
        ),
    ];
    let mut out = Vec::new();
    for (id, name, tags, what, f) in pieces {
        out.push(made(
            PoolKind::Sound,
            id,
            name,
            tags,
            format!("written as a note list in the generator and rendered offline by engine-synth score ({what}), peak 0.8, 16-bit stereo 22.05 kHz WAV"),
            "music.wav",
            f()?,
        ));
    }
    Ok(out)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.iter().find(|a| !a.starts_with("--")) else {
        return Err("usage: make_fill <pool folder> [--dry-run]".into());
    };
    let dry = args.iter().any(|a| a == "--dry-run");
    let pool = Pool::at(Path::new(dir), PoolFrom::Input).map_err(|e| format!("{e:?}"))?;
    let mut all = sounds();
    all.extend(music()?);
    for c in all {
        let r = add(&pool, c, None, dry).map_err(|e| format!("{e:?}"))?;
        println!("{} {} {:?}", r.status, r.id, r.files);
    }
    Ok(())
}
