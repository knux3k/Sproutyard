//! `spring-game`: every `sproutyard` command (run, op, ops, mcp, ...) with this game's module
//! and operation added.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use std::process::ExitCode;

/// Counted heap, as in the `sproutyard` binary (decision 0032).
#[global_allocator]
static ALLOC: engine_sdk::Counting = engine_sdk::Counting;

fn main() -> ExitCode {
    match sproutyard_example_rust_module::engine() {
        Ok(engine) => engine_sdk::run(engine),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
