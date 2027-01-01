//! `session-game`: every `sproutyard` command (run, xr, op, ...) with this game's module
//! and session menu added.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use std::process::ExitCode;

/// Counted heap, as in the `sproutyard` binary (decision 0032).
#[global_allocator]
static ALLOC: engine_sdk::Counting = engine_sdk::Counting;

fn main() -> ExitCode {
    match sproutyard_example_session_game::engine() {
        Ok(engine) => engine_sdk::run(engine),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
