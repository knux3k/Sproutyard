//! Package TWO-2 (decisions 0442, 0443): the walking-character example ends its clips on the
//! pinned ticks with the pinned images, and the sprite operations pack an atlas and read a
//! sprite-sheet export into a scene file.

use marionette_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn the_walkers_end_their_clips_on_time_and_repeat() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for path in [
        "examples/sprite-walk-early.test.json",
        "examples/sprite-walk.test.json",
    ] {
        let mut hashes = Vec::new();
        for _ in 0..2 {
            let mut agent = Agent::new(&root, false);
            let out = agent.call("test_run", json!({ "path": path })).unwrap();
            assert_eq!(out["failed"], 0, "{path}: {out}");
            hashes.push(out["results"][0]["state_hash"].clone());
        }
        assert_eq!(hashes[0], hashes[1], "{path}");
    }
}

fn png(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
    marionette_render::assets::encode_png(w, h, &c.repeat((w * h) as usize))
}

#[test]
fn atlas_pack_and_sheet_import_write_files_and_scenes() {
    let dir = std::env::temp_dir().join(format!("marionette-sprite-ops-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("art")).unwrap();
    std::fs::write(dir.join("art/a.png"), png(8, 8, [255, 0, 0, 255])).unwrap();
    std::fs::write(dir.join("art/b.png"), png(4, 12, [0, 255, 0, 255])).unwrap();
    let mut agent = Agent::new(&dir, false);
    let out = agent
        .call(
            "atlas_pack",
            json!({ "images": ["art/a.png", "art/b.png"], "out": "art/sheet.png" }),
        )
        .unwrap();
    assert_eq!(out["count"], 2, "{out}");
    assert_eq!(out["regions_file"], "art/sheet.atlas.json");
    let file: marionette_core::sprite::AtlasFile =
        serde_json::from_str(&std::fs::read_to_string(dir.join("art/sheet.atlas.json")).unwrap()).unwrap();
    // Tallest first: b at the origin, a one pixel of padding to its right.
    assert_eq!((file.regions["b"].x, file.regions["b"].y), (0, 0));
    assert_eq!((file.regions["a"].x, file.regions["a"].y), (5, 0));
    let atlas =
        marionette_render::assets::decode_png(&std::fs::read(dir.join("art/sheet.png")).unwrap()).unwrap();
    let at = |x: u32, y: u32| ((y * atlas.width + x) * 4) as usize;
    assert_eq!(atlas.rgba[at(5, 0)..at(5, 0) + 4], [255, 0, 0, 255]);
    assert_eq!(atlas.rgba[at(4, 0) + 3], 0, "padding stays clear");
    // Same files, same bytes.
    let first = std::fs::read(dir.join("art/sheet.png")).unwrap();
    agent
        .call(
            "atlas_pack",
            json!({ "images": ["art/a.png", "art/b.png"], "out": "art/sheet.png" }),
        )
        .unwrap();
    assert_eq!(first, std::fs::read(dir.join("art/sheet.png")).unwrap());
    // Two files with one stem are refused.
    std::fs::create_dir_all(dir.join("more")).unwrap();
    std::fs::write(dir.join("more/a.png"), png(1, 1, [0, 0, 0, 255])).unwrap();
    assert!(
        agent
            .call(
                "atlas_pack",
                json!({ "images": ["art/a.png", "more/a.png"], "out": "x.png" })
            )
            .is_err()
    );

    // A sheet with the two regions as a looping clip, set on an entity of a scene file.
    let sheet = json!({
        "frames": [
            { "filename": "b", "frame": { "x": 0, "y": 0, "w": 4, "h": 12 }, "duration": 100 },
            { "filename": "a", "frame": { "x": 5, "y": 0, "w": 8, "h": 8 }, "duration": 200 }
        ],
        "meta": { "image": "sheet.png", "frameTags": [{ "name": "blink", "from": 0, "to": 1, "direction": "forward" }] }
    });
    std::fs::write(dir.join("art/sheet.json"), sheet.to_string()).unwrap();
    agent
        .call("scene_create", json!({ "scene": "s.scene.json" }))
        .unwrap();
    agent
        .call(
            "entity_create",
            json!({ "scene": "s.scene.json", "name": "thing", "components": {} }),
        )
        .unwrap();
    let out = agent
        .call(
            "sprite_sheet_import",
            json!({ "file": "art/sheet.json", "scene": "s.scene.json", "id": 1 }),
        )
        .unwrap();
    assert_eq!(out["set"], true, "{out}");
    assert_eq!(out["image"], "sheet.png");
    let scene = std::fs::read_to_string(dir.join("s.scene.json")).unwrap();
    assert!(scene.contains("\"blink\""), "{scene}");
    // Without an entity the value comes back.
    let out = agent
        .call("sprite_sheet_import", json!({ "file": "art/sheet.json" }))
        .unwrap();
    assert_eq!(out["anim"]["frames"][1]["ticks"], 12, "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
