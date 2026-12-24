//! Hostile input for the save reader (TLS-8, decision 0642): never a panic, a round trip for a
//! valid file, and a checksum that is made valid again so the checks behind it run too.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

use engine_save::format::{SaveFile, parse_header};
use engine_save::{MigrationsFile, SaveFormat, SaveInfo};
use sha2::{Digest, Sha256};

fn seed_file() -> SaveFile {
    let snap = engine_core::SimSnapshot {
        scene: include_str!("../../../examples/drift.scene.json").to_string(),
        tick: 40,
        rng: 9,
        modules: std::collections::BTreeMap::from([("m", vec![1u8, 2, 3, 4])]),
    };
    SaveFile::new(&snap, &SaveFormat::default(), SaveInfo::default(), 7).unwrap()
}

#[test]
fn a_valid_save_round_trips() {
    let bytes = seed_file().to_bytes().unwrap();
    let back = SaveFile::from_bytes(&bytes).unwrap();
    assert_eq!(back.to_bytes().unwrap(), bytes);
}

#[test]
fn save_bytes_never_panic() {
    let corpus = vec![seed_file().to_bytes().unwrap()];
    hostile::run("save-bytes", &corpus, 1 << 17, |b| {
        let _ = parse_header(b);
        let _ = SaveFile::from_bytes(b);
    });
}

/// The header says how long each part of the body is and the checksum covers the body: a
/// mutated body with a new checksum and a header that claims random lengths gets past the
/// first checks into the part list and module readers.
#[test]
fn resealed_saves_never_panic() {
    let f = seed_file();
    let corpus = vec![f.body.clone()];
    hostile::run("save-resealed", &corpus, 1 << 17, |body| {
        let mut g = f.clone(); // clone: the header is edited per case, the seed stays
        let n = body.len() as u64;
        g.header.sha256 = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        g.header.scene_bytes = n / 2;
        g.header.part_list_bytes = n - n / 2;
        g.header.parts = 1;
        g.header.modules.clear();
        g.body = body.to_vec();
        if let Ok(bytes) = g.to_bytes() {
            let _ = SaveFile::from_bytes(&bytes);
        }
    });
}

/// A migrations file with hostile values, applied to a real scene: every kind of change.
#[test]
fn migration_files_never_panic() {
    let seed = br#"{"steps":[{"from":1,"changes":[
        {"op":"rename_type","from":"Position","to":"P"},
        {"op":"remove_type","name":"Velocity"},
        {"op":"rename_field","on":"P","from":"x","to":"a.b"},
        {"op":"set_field","on":"Position","field":"a.b.c","value":[1,2],"overwrite":true},
        {"op":"remove_field","on":"Position","field":"x"}]}]}"#;
    assert!(
        serde_json::from_slice::<MigrationsFile>(seed).is_ok(),
        "the seed must parse"
    );
    let scene = engine_core::scene::parse(include_str!("../../../examples/drift.scene.json")).unwrap();
    hostile::run_json("save-migrations", &[seed.to_vec()], 1 << 14, |t| {
        if let Ok(f) = serde_json::from_str::<MigrationsFile>(t) {
            let mut s = scene.clone(); // clone: a step edits the scene it is given
            let _ = f.into_migrations().apply(&mut s, 1, 2);
        }
    });
}

/// Lengths in the header that add up to the body's length only by wrapping around (decision
/// 0881): the length check passed and slicing the body then panicked. With a matching
/// checksum, so only the length check stands in the way.
#[test]
fn lengths_that_wrap_around_are_refused() {
    let mut file = seed_file();
    let total = file.header.scene_bytes + file.header.modules.iter().map(|m| m.bytes).sum::<u64>();
    file.header.scene_bytes = u64::MAX;
    file.header.modules[0].bytes = total + 1; // u64::MAX + total + 1 wraps to total
    file.header.sha256 = Sha256::digest(&file.body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let bytes = file.to_bytes().unwrap();
    let read =
        std::panic::catch_unwind(|| SaveFile::from_bytes(&bytes).and_then(|f| f.into_snapshot(&["m"])));
    assert!(
        matches!(read, Ok(Err(_))),
        "a crafted save must be refused, not crash the loader"
    );
}
