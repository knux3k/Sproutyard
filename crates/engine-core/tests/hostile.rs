//! Hostile input for the scene reader and a check of the harness itself (TLS-8, decision 0642).
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

fn scenes() -> Vec<Vec<u8>> {
    vec![
        include_bytes!("../../../examples/drift.scene.json").to_vec(),
        include_bytes!("../../../examples/animation.scene.json").to_vec(),
    ]
}

#[test]
fn scene_reader_survives_mutations() {
    hostile::run_text("scene", &scenes(), 1 << 16, |t| {
        let _ = engine_core::scene::parse(t);
    });
}

/// Past the parser: node changes keep the JSON valid, and the whole load runs with every
/// component of the engine registered.
#[test]
fn scene_load_survives_hostile_values() {
    hostile::run_json("scene-load", &scenes(), 1 << 17, |t| {
        let _ = engine_core::Sim::from_text(t, None, engine_core::default_registry(), 1);
    });
}

#[test]
fn scene_seeds_parse() {
    for s in scenes() {
        assert!(engine_core::scene::parse(&String::from_utf8_lossy(&s)).is_ok());
    }
}

/// A decoder with a planted off-by-one: the length byte may equal the bytes that follow, one
/// too many, so `data[len]` is read past the end. The harness has to find it.
fn planted_decoder(bytes: &[u8]) -> u8 {
    let Some((&len, data)) = bytes.split_first() else {
        return 0;
    };
    let len = len as usize;
    if len <= data.len() { data[len] } else { 0 }
}

#[test]
fn harness_finds_a_planted_off_by_one() {
    let corpus = vec![vec![3u8, 1, 2, 3, 4], vec![0u8, 9]];
    let found = std::panic::catch_unwind(|| {
        hostile::run("planted", &corpus, 64, |b| {
            planted_decoder(b);
        })
    });
    let msg = match found {
        Ok(_) => panic!("the planted off-by-one was not found in 10,000 cases"),
        Err(e) => e.downcast_ref::<String>().cloned().unwrap_or_default(),
    };
    assert!(msg.contains("HOSTILE_ONLY="), "{msg}");
}

#[test]
fn same_seed_same_cases() {
    let c = scenes();
    for case in 0..50 {
        assert_eq!(
            hostile::case_input(7, case, &c, 4096),
            hostile::case_input(7, case, &c, 4096)
        );
    }
}
