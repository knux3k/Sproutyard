//! The weather field (decisions 0423 and 0424, package WLD-14) through scripts and the
//! operations: `engine.weatherSet` paints a front, `engine.weatherSample` and
//! `engine.weatherRead` see it, and `weather_read` and `weather_set` answer the same.
#![cfg(all(feature = "script", feature = "weather"))]

use engine_agent::Agent;
use engine_agent::engine;
use serde_json::{Value, json};

const SCRIPT: &str = r#"
export function start(self: Entity): void {
  self.state.painted = engine.weatherSet({ line: [4000, 0, 4000, 32000], width: 4000 }, { cloud: 0.95, humidity: 1 });
  self.state.bad = "";
  try {
    engine.weatherSet(null, { cloud: 2 });
  } catch (e) {
    self.state.bad = String(e);
  }
}

export function update(self: Entity): void {
  const s = engine.weatherSample(4500, 16500);
  self.state.cloud = s ? s.cloud : -1;
  self.state.rain = s ? s.rain : -1;
  self.state.outside = engine.weatherSample(-1, 0) === null;
  const out: number[] = [];
  engine.weatherRead("rain", 0, 0, 2000, 16, 16, out);
  let sum = 0;
  for (const v of out) sum += v;
  self.state.cells = out.length;
  self.state.sum = sum;
  const fine = engine.weatherRead("rain", 0, 0, 500, 64, 64);
  let fineSum = 0;
  for (const v of fine) fineSum += v;
  self.state.fineSum = fineSum;
}
"#;

fn scene() -> String {
    json!({
        "format": "marionette.scene", "version": 1,
        "entities": [{ "id": 1, "name": "sky", "components": { "Script": { "path": "w.ts" } } }],
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "Weather": { "cell_m": 1000, "size": { "x": 32, "z": 32 }, "origin": { "x": 0, "z": 0 },
                "recipe": "", "seed": 5, "period": 4 }
        }
    })
    .to_string()
}

fn script_state(sim: &mut engine_core::Sim) -> Value {
    let scene: Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    serde_json::from_str(
        scene["entities"][0]["components"]["ScriptState"]["data"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn scripts_paint_sample_and_read_the_weather() {
    let dir = std::env::temp_dir().join(format!("sproutyard-weather-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("w.ts"), SCRIPT).unwrap();
    std::fs::write(dir.join("w.scene.json"), scene()).unwrap();
    let mut sim = engine::load_file(&dir.join("w.scene.json"), "w.scene.json", 1).unwrap();
    for _ in 0..9 {
        sim.step();
    }
    let s = script_state(&mut sim);
    assert_eq!(s["painted"], json!(4 * 32), "{s}");
    assert!(s["bad"].as_str().unwrap().contains("script.bad_value"), "{s}");
    assert!(s["cloud"].as_f64().unwrap() > 0.5, "{s}");
    assert!(s["rain"].as_f64().unwrap() > 0.0, "{s}");
    assert_eq!(s["outside"], json!(true));
    assert_eq!(s["cells"], json!(256));
    assert!(s["sum"].as_f64().unwrap() > 0.0);
    assert_eq!(s["sum"], s["fineSum"], "two cell sizes, the same rain");

    // The operations see the same field.
    let mut agent = Agent::new(&dir, false);
    let r = agent
        .call(
            "weather_read",
            json!({ "scene": "w.scene.json", "ticks": 9, "points": [[4500, 16500]],
                    "rect": [0, 0, 32000, 1, 1] }),
        )
        .unwrap();
    assert_eq!(r["size"], json!([32, 32, 1000]));
    assert_eq!(r["values"][0].as_f64(), s["sum"].as_f64(), "{r}");
    assert_eq!(r["points"][0][2].as_f64(), s["cloud"].as_f64(), "{r}");
    let set = agent
        .call(
            "weather_set",
            json!({ "scene": "w.scene.json", "at": [500, 500], "radius": 0, "humidity": 0.2 }),
        )
        .unwrap();
    assert_eq!(set["cells"], json!(1));
    let bad = agent.call(
        "weather_set",
        json!({ "scene": "w.scene.json", "cloud": 0.5, "at": [0, 0], "rect": [0, 0, 1, 1] }),
    );
    assert!(bad.is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
