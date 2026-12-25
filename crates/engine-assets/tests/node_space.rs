//! Decision 0778: import settings turn and scale a whole file, its node placements too, the
//! same in every way the file is read; and a node graph that is not a tree is refused.

use engine_assets::file_scene::FileScene;
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use std::path::Path;

/// A triangle with a corner at (0, 0, 1), as a data URI, under the given nodes.
fn gltf(nodes: Value) -> String {
    json!({
        "asset": { "version": "2.0" },
        "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": nodes,
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
            "min": [0, 0, 0], "max": [1, 0, 1] }],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
        "buffers": [{ "byteLength": 36,
            "uri": "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAAAAAAIA/" }]
    })
    .to_string()
}

fn corners(dir: &Path, asset: &str) -> Vec<Vec3> {
    let m = engine_assets::load_model(asset, dir).unwrap();
    m.parts
        .iter()
        .flat_map(|p| {
            p.mesh
                .positions
                .iter()
                .map(|v| p.transform.transform_point3(Vec3::from(*v)))
        })
        .collect()
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-4
}

#[test]
fn scale_and_up_axis_reach_the_placement_of_nodes() {
    let dir = engine_host::temp_dir("node-space").unwrap();
    let d = dir.path();
    // A turned and scaled child below a moved node, both with the triangle.
    let nodes = json!([
        { "name": "base", "mesh": 0, "translation": [3, 0, 200], "children": [1] },
        { "name": "arm", "mesh": 0, "translation": [0, 10, 0],
          "rotation": [0, 0, 0.70710677, 0.70710677], "scale": [1, 2, 4] }
    ]);
    std::fs::write(d.join("raw.gltf"), gltf(nodes.clone())).unwrap();
    std::fs::write(d.join("set.gltf"), gltf(nodes)).unwrap();
    std::fs::write(d.join("set.gltf.import.json"), r#"{"scale":0.01,"up_axis":"z"}"#).unwrap();
    let c = |v: Vec3| Vec3::new(v.x, v.z, -v.y) * 0.01;
    let (raw, set) = (corners(d, "raw.gltf"), corners(d, "set.gltf"));
    assert_eq!((raw.len(), set.len()), (6, 6));
    for (r, s) in raw.iter().zip(&set) {
        assert!(near(c(*r), *s), "{r} became {s}");
    }
    let (lo, hi) = engine_assets::load_bounds("set.gltf", d).unwrap();
    let min = set.iter().copied().fold(Vec3::MAX, Vec3::min);
    let max = set.iter().copied().fold(Vec3::MIN, Vec3::max);
    assert!(near(lo, min) && near(hi, max), "{lo} {hi} for {min} {max}");
    // The rig's rest pose places the vertices the same.
    let rig = engine_assets::rig::load_rig("set.gltf", d).unwrap();
    let rest = rig.rest_pose();
    let m = engine_assets::load_model("set.gltf", d).unwrap();
    for p in &m.parts {
        let posed = Mat4::from_cols_array(&rest[p.node.unwrap()]);
        assert!(posed.abs_diff_eq(p.transform, 1e-4), "{posed} {}", p.transform);
    }
    // A piece put where the file's node tree says lands where the whole file has it.
    let scene = FileScene::load(&d.join("set.gltf")).unwrap();
    let mut at = Mat4::IDENTITY;
    let mut pieces = Vec::new();
    for n in &scene.nodes {
        at *= Mat4::from_scale_rotation_translation(
            Vec3::from(n.scale),
            glam::Quat::from_array(n.rotation),
            Vec3::from(n.translation),
        );
        let name = &n.name;
        pieces.extend(
            corners(d, &format!("set.gltf#{name}#only"))
                .iter()
                .map(|v| at.transform_point3(*v)),
        );
    }
    for p in &pieces {
        assert!(set.iter().any(|s| near(*s, *p)), "{p} is not in {set:?}");
    }
    // A piece with what hangs under it, and its box.
    let whole = corners(d, "set.gltf#base");
    let (lo, hi) = engine_assets::load_bounds("set.gltf#base", d).unwrap();
    assert!(near(lo, whole.iter().copied().fold(Vec3::MAX, Vec3::min)));
    assert!(near(hi, whole.iter().copied().fold(Vec3::MIN, Vec3::max)));
    let base = c(Vec3::new(3.0, 0.0, 200.0));
    for (w, s) in whole.iter().zip(&set) {
        assert!(near(*w + base, *s), "{w} {s}");
    }
}

#[test]
fn a_node_graph_that_is_no_tree_is_refused() {
    let dir = engine_host::temp_dir("node-loop").unwrap();
    let d = dir.path();
    let graphs = [
        ("self", json!([{ "mesh": 0, "children": [0] }]), "below itself"),
        (
            "loop",
            json!([{ "children": [1] }, { "children": [2] }, { "mesh": 0, "children": [1] }]),
            "child twice",
        ),
        (
            "apart",
            json!([{ "mesh": 0 }, { "children": [2] }, { "children": [1] }]),
            "below itself",
        ),
        (
            "twice",
            json!([{ "children": [1, 1] }, { "mesh": 0 }]),
            "child twice",
        ),
    ];
    for (name, nodes, says) in graphs {
        let file = format!("{name}.gltf");
        std::fs::write(d.join(&file), gltf(nodes)).unwrap();
        let e = engine_assets::load_model(&file, d).unwrap_err();
        assert!(e.contains(says), "{name}: {e}");
        assert!(engine_assets::load_bounds(&file, d).is_err());
        assert!(engine_assets::rig::load_rig(&file, d).is_err());
    }
    // A long chain is a tree.
    let n = 3000;
    let chain: Vec<Value> = (0..n)
        .map(|i| {
            if i + 1 < n {
                json!({ "children": [i + 1] })
            } else {
                json!({ "mesh": 0 })
            }
        })
        .collect();
    std::fs::write(d.join("chain.gltf"), gltf(chain.into())).unwrap();
    assert!(engine_assets::load_model("chain.gltf", d).is_ok());
}
