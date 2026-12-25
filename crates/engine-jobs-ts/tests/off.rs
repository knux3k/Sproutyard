//! A switched-off entity's `JobSchedule` does not run (decisions 0342 and 0886): its arrays
//! keep their values until it comes back on.

use engine_core::Sim;
use engine_core::module::Modules;
use engine_jobs_ts::JobsModule;
use std::sync::Arc;

const JOB: &str = r#"
export function step(a: Float32Array): void {
  for (let i = 0; i < a.length; i++) {
    a[i] = a[i] + 1.0;
  }
}
"#;

fn scene(inactive: &str) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{}},"entities":[
  {{"id":1,"name":"counter","components":{{{inactive}
    "JobData":{{"arrays":[{{"name":"a","values":{{"F32":[0.0,0.0]}}}}]}},
    "JobSchedule":{{"steps":[{{"args":["a"],"chunk":1024,"function":"step","path":"count.job.ts"}}]}}}}}}]}}"#
    )
}

fn first(sim: &mut Sim) -> f64 {
    let scene: serde_json::Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    scene["entities"][0]["components"]["JobData"]["arrays"][0]["values"]["F32"][0]
        .as_f64()
        .unwrap()
}

#[test]
fn a_switched_off_schedule_does_not_run() {
    let d = engine_host::temp_dir("jobs-off").unwrap();
    std::fs::write(d.path().join("count.job.ts"), JOB).unwrap();
    let modules: Modules = Arc::new(vec![Box::new(JobsModule)]);
    let load = |text: &str| {
        Sim::with_modules(
            text,
            Some("s.scene.json"),
            1,
            Arc::clone(&modules),
            d.path().to_path_buf(),
        )
        .unwrap()
    };
    let mut on = load(&scene(""));
    on.run(3);
    assert_eq!(first(&mut on), 3.0, "a switched-on schedule runs each tick");
    let mut off = load(&scene(r#""Inactive":{},"#));
    off.run(3);
    assert_eq!(first(&mut off), 0.0, "a switched-off one does not");
}
