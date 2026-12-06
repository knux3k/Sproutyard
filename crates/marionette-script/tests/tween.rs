//! Decision 0352: `engine.tween`, `engine.ease` and `engine.curve` in scripts, and that a
//! script's tween is the `Tweens` component the engine writes from.

use marionette_core::module::{Modules, registry_with};
use marionette_core::{Registry, Sim};
use marionette_script::ScriptModule;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

fn modules() -> Modules {
    static M: OnceLock<Modules> = OnceLock::new();
    M.get_or_init(|| Arc::new(vec![Box::new(ScriptModule::new(registry))]))
        .clone()
}

fn registry() -> Registry {
    registry_with(&modules())
}

/// Tick 1: starts a one second tween (10 ticks) of its own x, samples ease and curve, and
/// tries bad calls. Later ticks report the position.
const MOVER: &str = r#"
export function update(self: Entity) {
  if (engine.tick === 1) {
    self.set("Position", { x: 2, y: 0, z: 0 });
    engine.tween(self, "Position.x", 12, 1, { ease: "QuadIn" });
    const refused: string[] = [];
    for (const call of [
      () => engine.tween(self, "Position", 1, 1),
      () => engine.tween(self, "Nothing.x", 1, 1),
      () => engine.tween(self, "Position.x", 1, 1, { ease: "Bouncy" as any }),
      () => engine.ease("Bouncy" as any, 0.5),
      () => engine.curve([{ t: 1, v: 0 }, { t: 1, v: 1 }]),
    ]) {
      try { call(); } catch (e) { refused.push((String(e).match(/script\.\w+/) ?? [String(e)])[0]); }
    }
    const c = engine.curve([{ t: 0, v: 0, mode: "step" }, { t: 1, v: 4 }, { t: 2, v: 8, mode: "cubic" }]);
    engine.emit("sampled", {
      ease: [engine.ease("Linear", 0.3), engine.ease("QuadIn", 0.5), engine.ease("ElasticOut", 1), engine.ease("BackOut", 2)],
      curve: [c.at(0.5), c.at(1.5), c.at(9)],
      refused,
    });
  }
  engine.emit("x", self.get("Position")!.x);
}
"#;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-tween-script-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("mover.ts"), MOVER).unwrap();
    d
}

fn load(d: &Path) -> Sim {
    let text = r#"{"format":"marionette.scene","version":1,"resources":{"FixedStep":{"dt":0.1}},"entities":[
        {"id":1,"name":"mover","components":{"Script":{"path":"mover.ts"},"Position":{"x":0,"y":0,"z":0}}}]}"#;
    Sim::with_modules(text, Some("t.scene.json"), 1, modules(), d.to_path_buf()).unwrap()
}

fn events(sim: &Sim, kind: &str) -> Vec<Value> {
    sim.events()
        .events
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.detail.clone())
        .collect()
}

#[test]
fn a_script_tweens_a_field_and_samples_the_same_functions() {
    let d = dir();
    let mut sim = load(&d);
    sim.run(16);
    let sampled = &events(&sim, "sampled")[0];
    assert_eq!(sampled["ease"], json!([0.30000001192092896, 0.25, 1, 1]));
    assert_eq!(sampled["curve"], json!([0, 6, 8]));
    assert_eq!(
        sampled["refused"],
        json!([
            "script.bad_value",
            "script.unknown_component",
            "script.bad_value",
            "script.bad_value",
            "script.bad_value"
        ])
    );
    let xs: Vec<f64> = events(&sim, "x").iter().map(|v| v.as_f64().unwrap()).collect();
    // Tick 1 starts a 10 tick tween from 2 to 12 (QuadIn). The script reads before the system
    // writes in a tick, so it sees the value written the tick before.
    assert_eq!((xs[0], xs[1], xs[2]), (0.0, 2.0, 2.0));
    assert!((xs[3] - 2.1).abs() < 1e-5, "{xs:?}"); // 1/10 -> 0.01 of 10
    assert!((xs[7] - 4.5).abs() < 1e-5, "{xs:?}"); // 5/10 -> 0.25 of 10
    assert_eq!(xs[12], 12.0, "{xs:?}");
    assert_eq!(*xs.last().unwrap(), 12.0);
    let done = events(&sim, "tween_done");
    assert_eq!(done, [json!({ "path": "Position.x" })]);
    let left = sim.snapshot().to_text();
    assert!(left.contains("\"list\": []"));
}
