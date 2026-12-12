//! Mods laid with `files::lay_mods` confine reads to the game folder (decision 0619, roadmap
//! package SHP-7). Its own test binary: the confinement is process-wide while mods are laid.

use engine_host::files;
use std::path::Path;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_mod_cannot_read_outside_the_game() {
    let dir = engine_host::temp_dir("mods-confined").unwrap();
    let game = dir.path().join("game");
    let modded = dir.path().join("mods/one");
    let secret = dir.path().join("secret.txt");
    write(&game.join("scenes/a.txt"), "game a");
    write(&modded.join("scenes/b.txt"), "mod b");
    write(&secret, "not the game's");
    // Before any mod: a path outside the game is read as any file is.
    let escape = game.join("scenes/../../secret.txt");
    assert_eq!(files::read_to_string(&escape).unwrap(), "not the game's");

    files::lay_mods(&game, std::slice::from_ref(&modded)).unwrap();
    assert!(files::confined());
    assert_eq!(
        files::read_to_string(&game.join("scenes/a.txt")).unwrap(),
        "game a"
    );
    assert_eq!(
        files::read_to_string(&game.join("scenes/b.txt")).unwrap(),
        "mod b"
    );
    // `..` past the game's top, and an absolute path, are refused.
    for outside in [escape.clone(), secret.clone()] {
        let e = files::read(&outside).unwrap_err();
        assert_eq!(
            e.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{}",
            outside.display()
        );
        assert!(e.to_string().starts_with("mods.outside"), "{e}");
        assert!(!files::exists(&outside));
        assert!(files::size(&outside).is_err());
        assert!(files::open(&outside).is_err());
        assert!(files::read_later(outside).wait().is_err());
    }
    // A link in a mod folder is not followed.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, modded.join("scenes/linked.txt")).unwrap();
        assert!(!files::exists(&game.join("scenes/linked.txt")));
        assert!(files::read(&game.join("scenes/linked.txt")).is_err());
    }

    files::lay_mods(&game, &[]).unwrap();
    assert!(!files::confined());
    assert_eq!(files::read_to_string(&escape).unwrap(), "not the game's");
}
