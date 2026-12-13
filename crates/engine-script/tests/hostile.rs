//! Hostile input for the script type stripper (TLS-8, decision 0642): any text is either
//! stripped or refused with an error, and what is stripped can be stripped again.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

fn scripts() -> Vec<Vec<u8>> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/scripts");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ts"))
        .collect();
    files.sort();
    files.iter().take(12).map(|p| std::fs::read(p).unwrap()).collect()
}

#[test]
fn script_stripper_never_panics() {
    let corpus = scripts();
    for s in &corpus {
        assert!(
            engine_script::strip::strip(&String::from_utf8_lossy(s), "seed.ts").is_ok(),
            "seeds strip"
        );
    }
    hostile::run_text("script-strip", &corpus, 1 << 15, |t| {
        if let Ok(out) = engine_script::strip::strip(t, "x.ts") {
            // What comes out is plain JavaScript, which is also valid TypeScript.
            assert!(
                engine_script::strip::strip(&out, "again.ts").is_ok(),
                "the output reads again"
            );
        }
        let _ = engine_script::strip::strip_module(t, "x.ts");
    });
}
