//! The command line parses and runs on a small main-thread stack (decision 0705). Clap's derived
//! parser has a very large debug-build frame; Windows gives the main thread 1 MB. A new flag
//! must not push the process back over that line, so this runs the real binary under a 256 KB
//! stack limit (Unix; Windows runs the same binary in its own CI tests).
#![cfg(unix)]

use std::process::Command;

#[test]
fn cli_runs_under_a_small_main_stack() {
    let bin = env!("CARGO_BIN_EXE_marionette");
    let out = Command::new("sh")
        .arg("-c")
        .arg("ulimit -s 256 && exec \"$0\" --json package --list")
        .arg(bin)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "status {:?}, stderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}
