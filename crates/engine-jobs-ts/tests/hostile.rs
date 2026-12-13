//! Hostile input for the job compiler's front end (TLS-8, decision 0642): any text is
//! compiled or refused with diagnostics, within the time of one case.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

fn jobs() -> Vec<Vec<u8>> {
    ["particles.job.ts", "swarm.job.ts"]
        .iter()
        .map(|n| std::fs::read(format!("{}/../../examples/jobs/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap())
        .chain([std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/jobs/noise.job.ts")).unwrap()])
        .collect()
}

#[test]
fn job_compiler_never_panics() {
    let corpus = jobs();
    for j in &corpus {
        assert!(
            engine_jobs_ts::compile::compile(&String::from_utf8_lossy(j), "seed.job.ts").is_ok(),
            "seeds compile"
        );
    }
    hostile::run_text("job-compile", &corpus, 1 << 15, |t| {
        let _ = engine_jobs_ts::compile::compile(t, "x.job.ts");
    });
}
