//! NET-11 (decision 0583): every component and resource type that the example, kit and
//! starter scenes use goes through the replication field codec and comes back the same:
//! whole, against itself (one byte) and against another value of its type.
//!
//! Values come straight from the scene files through the standard registry, so no scene has
//! to be built and every type a game author can write today is covered.
#![cfg(feature = "netplay")]

use bevy_reflect::Reflect;
use engine_core::Kind;
use engine_core::spatial::Transform;
use engine_net::fields::{FieldCodec, ReplicatedType, ReplicationList};
use engine_net::wire::{Reader, Writer};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn scenes(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            scenes(&p, out);
        } else if p.to_string_lossy().ends_with(".scene.json") {
            out.push(p);
        }
    }
}

/// Every value by type name, as the scene files hold them.
fn values(registry: &engine_core::Registry) -> (BTreeMap<String, Vec<Box<dyn Reflect>>>, usize) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    scenes(&root.join("examples"), &mut files);
    scenes(&root.join("kits"), &mut files);
    assert!(files.len() > 100, "found only {} scene files", files.len());
    let mut by_type: BTreeMap<String, Vec<Box<dyn Reflect>>> = BTreeMap::new();
    let mut unknown = 0;
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        let (scene, _) = engine_core::scene::parse_migrated(&text, registry).unwrap();
        let comps = scene.entities.iter().flat_map(|e| e.components.iter());
        for (name, json) in comps.chain(scene.resources.iter()) {
            let Some(entry) = registry.get(name) else {
                // A game's own data types (decision 0365) are declared by its project.
                unknown += 1;
                continue;
            };
            let v = registry
                .from_json(entry, json)
                .unwrap_or_else(|e| panic!("{}: {name}: {e}", f.display()));
            by_type.entry(name.clone()).or_default().push(v);
        }
    }
    (by_type, unknown)
}

fn close_transform(a: &Transform, b: &Transform) -> bool {
    let t = (a.translation.x - b.translation.x).abs() <= 1.0 / 2048.0 + a.translation.x.abs() * 1e-7
        && (a.translation.y - b.translation.y).abs() <= 1.0 / 2048.0 + a.translation.y.abs() * 1e-7
        && (a.translation.z - b.translation.z).abs() <= 1.0 / 2048.0 + a.translation.z.abs() * 1e-7;
    let (p, q) = (a.rotation, b.rotation);
    let dot = p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w;
    let n = (p.x * p.x + p.y * p.y + p.z * p.z + p.w * p.w).sqrt();
    let r = n < 1e-6 || (dot.abs() / n) > 1.0 - 1e-6;
    t && r && a.scale == b.scale
}

fn equal(registry: &engine_core::Registry, name: &str, a: &dyn Reflect, b: &dyn Reflect) -> bool {
    if name == "Transform" {
        let (Some(a), Some(b)) = (a.downcast_ref::<Transform>(), b.downcast_ref::<Transform>()) else {
            return false;
        };
        return close_transform(a, b);
    }
    // The registry's JSON is the scene's view of a value: equal there is equal for a game.
    registry.to_json(a.as_partial_reflect()) == registry.to_json(b.as_partial_reflect())
}

fn round(
    codec: &FieldCodec,
    registry: &engine_core::Registry,
    i: usize,
    v: &dyn Reflect,
    base: Option<&dyn Reflect>,
) -> (Box<dyn Reflect>, usize) {
    let mut w = Writer::new();
    let b = base.map(|b| b.as_partial_reflect());
    codec
        .encode(i, v.as_partial_reflect(), b, &mut w)
        .unwrap_or_else(|e| panic!("encode {:?}: {e}", codec.name(i)));
    let mut r = Reader::new(&w.buf);
    let out = codec
        .decode(registry, i, b, &mut r)
        .unwrap_or_else(|e| panic!("decode {:?}: {e}", codec.name(i)));
    assert!(r.is_done(), "{:?}: bytes left over", codec.name(i));
    (out, w.len())
}

#[test]
fn every_scene_type_round_trips() {
    let registry = engine_agent::engine::registry();
    let (by_type, unknown) = values(&registry);
    let list = ReplicationList {
        types: by_type
            .keys()
            .map(|n| ReplicatedType {
                name: n.clone(),
                ..ReplicatedType::default()
            })
            .collect(),
    };
    // More types than one session may list: compile in groups of the limit.
    let mut checked = 0;
    let mut components = 0;
    for chunk in list.types.chunks(engine_net::fields::MAX_TYPES) {
        let part = ReplicationList {
            types: chunk.to_vec(),
        };
        let codec = part.compile(&registry).unwrap_or_else(|p| panic!("{p:?}"));
        for (i, t) in chunk.iter().enumerate() {
            let vals = &by_type[&t.name];
            if codec.kind(i) == Some(Kind::Component) {
                components += 1;
            }
            let mut prev: Option<&dyn Reflect> = None;
            for v in vals {
                let v = v.as_ref();
                let (whole, _) = round(&codec, &registry, i, v, None);
                assert!(equal(&registry, &t.name, v, whole.as_ref()), "{}: whole", t.name);
                // Against the value the receiver holds after a whole send: unchanged is one byte.
                let (again, n) = round(&codec, &registry, i, v, Some(whole.as_ref()));
                assert_eq!(n, 1, "{}: an unchanged value took {n} bytes", t.name);
                assert!(
                    equal(&registry, &t.name, v, again.as_ref()),
                    "{}: unchanged",
                    t.name
                );
                if let Some(p) = prev {
                    let (held, _) = round(&codec, &registry, i, p, None);
                    let (delta, _) = round(&codec, &registry, i, v, Some(held.as_ref()));
                    assert!(
                        equal(&registry, &t.name, v, delta.as_ref()),
                        "{}: against another",
                        t.name
                    );
                    // And back: the other value against this one.
                    let (back, _) = round(&codec, &registry, i, p, Some(whole.as_ref()));
                    assert!(equal(&registry, &t.name, p, back.as_ref()), "{}: back", t.name);
                }
                prev = Some(v);
                checked += 1;
            }
        }
    }
    eprintln!(
        "{} types ({components} components), {checked} values round-trip; {unknown} values of game-declared types skipped",
        list.types.len()
    );
    assert!(components > 50, "only {components} component types found");
}

/// Components a game declares as data (decision 0365) live in the world as one built-in
/// `GameData` per entity: listing `GameData` replicates them all.
#[test]
fn declared_game_components_round_trip_as_game_data() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/game-data/scenes");
    let path = root.join("pickups.scene.json");
    let mut sim = engine_agent::engine::load_file(&path, "pickups.scene.json", 1).unwrap();
    sim.run(30);
    // Owned copies, so the registry can be borrowed from the sim below.
    let mut q = sim.world.query::<&engine_core::game_data::GameData>();
    let all: Vec<engine_core::game_data::GameData> = q.iter(&sim.world).cloned().collect();
    let registry = sim.registry();
    let codec = ReplicationList {
        types: vec![ReplicatedType {
            name: "GameData".into(),
            ..ReplicatedType::default()
        }],
    }
    .compile(registry)
    .unwrap();
    assert!(
        all.len() >= 3,
        "only {} entities carry declared components",
        all.len()
    );
    let mut prev: Option<&engine_core::game_data::GameData> = None;
    for g in &all {
        let (whole, _) = round(&codec, registry, 0, g, None);
        assert_eq!(whole.downcast_ref(), Some(g));
        let (same, n) = round(&codec, registry, 0, g, Some(g));
        assert_eq!((n, same.downcast_ref()), (1, Some(g)));
        if let Some(p) = prev {
            let (delta, _) = round(&codec, registry, 0, g, Some(p));
            assert_eq!(delta.downcast_ref(), Some(g));
        }
        prev = Some(g);
    }
}
