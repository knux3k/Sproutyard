//! A game module's data table read through engine-sdk's file layer (package DOC-8): loose in
//! the game folder, from a mounted `game.pack`, and replaced by a mod laid over the game,
//! with the same call each time.

use engine_sdk::{SceneDir, file_exists, file_origin, read_file_to_string};
use std::path::PathBuf;

/// The table as a game's module reads it: next to the scene, through the file layer.
fn table(dir: &SceneDir) -> String {
    read_file_to_string(&dir.0.join("tables/prices.txt")).unwrap()
}

fn fresh(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sdk-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_table_is_read_loose_packed_and_from_a_mod() {
    // Loose.
    let loose = fresh("loose");
    std::fs::create_dir_all(loose.join("tables")).unwrap();
    std::fs::write(loose.join("tables/prices.txt"), "ore 3").unwrap();
    assert_eq!(table(&SceneDir(loose.clone())), "ore 3");

    // Packed: the game folder holds no loose file, the pack does.
    let packed = fresh("packed");
    let mut w = engine_host::pack::Writer::new();
    w.file("tables/prices.txt", b"ore 4".to_vec()).unwrap();
    engine_host::files::mount_memory(&packed, "game", w.to_bytes(true)).unwrap();
    let dir = SceneDir(packed.clone());
    assert!(file_exists(&dir.0.join("tables/prices.txt")));
    assert_eq!(table(&dir), "ore 4");
    assert_eq!(
        file_origin(&dir.0.join("tables/prices.txt")).root,
        1,
        "from the pack"
    );

    // A mod laid over the packed game replaces the table.
    let m = fresh("mod");
    std::fs::create_dir_all(m.join("tables")).unwrap();
    std::fs::write(m.join("tables/prices.txt"), "ore 9").unwrap();
    engine_host::files::lay_mods(&packed, std::slice::from_ref(&m)).unwrap();
    assert_eq!(table(&dir), "ore 9");
    assert_eq!(
        file_origin(&dir.0.join("tables/prices.txt")).root,
        2,
        "from the mod"
    );

    engine_host::files::lay_mods(&packed, &[]).unwrap();
    engine_host::files::unmount(&packed);
    for d in [loose, packed, m] {
        let _ = std::fs::remove_dir_all(d);
    }
}
