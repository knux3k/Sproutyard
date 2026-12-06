//! `spring-game`: every `sproutyard` command (run, op, ops, mcp, ...) with this game's module
//! and operation added.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use std::process::ExitCode;

/// Counted heap, as in the `sproutyard` binary (decision 0032).
#[global_allocator]
static ALLOC: engine_host::alloc::Counting = engine_host::alloc::Counting;

fn main() -> ExitCode {
    match sproutyard_example_rust_module::engine() {
        Ok(engine) => engine_cli::main_with(engine),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
