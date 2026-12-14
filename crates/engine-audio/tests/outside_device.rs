//! PLT-5 (decision 0595): the audio device is a seam a port can replace from outside the
//! workspace. `fixtures/outside-device` is a separate cargo project (its own `[workspace]`)
//! that implements a kira `Backend` of its own and runs the engine's `Player` on it. This
//! test builds and runs it. It needs the cargo registry like the workspace build does.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn a_project_outside_the_workspace_supplies_its_own_audio_output() {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixture = here.join("tests/fixtures/outside-device");
    // The fixture's lock file starts as the workspace's, so versions are the ones CI built.
    // Its copy lives in the build folder, not in the tree.
    let work = engine_host::temp_dir("outside-device").unwrap();
    let manifest = work.path().join("Cargo.toml");
    std::fs::copy(fixture.join("Cargo.toml"), &manifest).unwrap();
    let text = std::fs::read_to_string(&manifest).unwrap();
    // Paths in the copy point back into the tree.
    let root = here.parent().unwrap();
    // TOML basic strings treat a backslash as an escape: write Windows paths with slashes.
    let slashed = |p: &std::path::Path| p.display().to_string().replace('\\', "/");
    let text = text
        .replace("../../..\"", &format!("{}\"", slashed(&here)))
        .replace("../../../../engine-core", &slashed(&root.join("engine-core")));
    std::fs::write(&manifest, text).unwrap();
    std::fs::create_dir_all(work.path().join("src")).unwrap();
    std::fs::copy(fixture.join("src/main.rs"), work.path().join("src/main.rs")).unwrap();
    std::fs::copy(
        root.parent().unwrap().join("Cargo.lock"),
        work.path().join("Cargo.lock"),
    )
    .unwrap();
    // One target folder for every run keeps the dependencies built once.
    let target = root.parent().unwrap().join("target/outside-device");
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.args(["run", "--quiet", "--manifest-path"])
        .arg(&manifest)
        .env("CARGO_TARGET_DIR", target);
    let out = engine_host::output(cmd).unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "fixture failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("outside-device ok"),
        "unexpected output: {stdout}"
    );
}
