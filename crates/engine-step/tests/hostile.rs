//! Hostile input for the STEP reader (decision 0790): a damaged or planted file is an error or
//! a part reported as not read, never a panic, a hang or a huge allocation.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

use engine_step::{Settings, read};

#[test]
fn step_files_never_panic() {
    let corpus = vec![include_bytes!("fixtures/small.step").to_vec()];
    // A coarse mesh keeps each case short; the reader's checks are the same at any tolerance.
    let settings = Settings {
        chord_mm: 1.0,
        ..Settings::default()
    };
    let mut internal = Vec::new();
    hostile::run("step", &corpus, 1 << 20, |b| {
        if let Ok(m) = read(b, &settings) {
            // A part that panicked inside is caught and reported as `step.internal`: still a
            // bug to fix, so it fails the run as a panic would.
            internal.extend(
                m.failed
                    .into_iter()
                    .filter(|f| f.code == "step.internal")
                    .map(|f| f.reason),
            );
        }
    });
    assert!(
        internal.is_empty(),
        "{} parts panicked inside, first: {}",
        internal.len(),
        internal[0]
    );
}
