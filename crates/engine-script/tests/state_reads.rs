//! How a turn reads state: its own `self.state` is parsed on first use, so a turn that never
//! touches it keeps the text as it was; another entity's state is parsed once per text and
//! shared by every reader, and is still the text of that entity's last finished turn.

use engine_core::module::{Modules, registry_with};
use engine_core::{Errors, Registry, Sim};
use engine_script::ScriptModule;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

fn modules() -> Modules {
    static M: OnceLock<Modules> = OnceLock::new();
    M.get_or_init(|| Arc::new(vec![Box::new(ScriptModule::new(registry))]))
        .clone()
}

fn registry() -> Registry {
    registry_with(&modules())
}

// Writes its state on even ticks only; the odd turns never touch it.
const WRITER: &str = r#"export function update(self: Entity): void {
  if (engine.tick % 2 === 0) self.state.n = engine.tick;
}
"#;
// Reads entity 1's state twice through two handles (one shared parse) and says what it saw.
const READER: &str = r#"export function update(self: Entity): void {
  const a = engine.entity(1)!.state.n ?? null;
  const b = engine.entity(1)!.state.n ?? null;
  engine.emit("saw", { a, b });
}
"#;
// Sets its state without reading it first, on every third tick.
const SETTER: &str = r#"export function update(self: Entity): void {
  if (engine.tick % 3 === 0) self.state = { at: engine.tick };
}
"#;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-state-reads-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for (name, text) in [("w.ts", WRITER), ("r.ts", READER), ("s.ts", SETTER)] {
        std::fs::write(d.join(name), text).unwrap();
    }
    d
}

fn load(d: &std::path::Path) -> Result<Sim, Errors> {
    let entities: Vec<String> = ["w.ts", "r.ts", "s.ts"]
        .iter()
        .enumerate()
        .map(|(i, s)| format!(r#"{{"id":{},"components":{{"Script":{{"path":"{s}"}}}}}}"#, i + 1))
        .collect();
    let scene = format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{}},"entities":[{}]}}"#,
        entities.join(",")
    );
    Sim::with_modules(&scene, Some("test.scene.json"), 1, modules(), d.to_path_buf())
}

fn state(sim: &mut Sim, id: usize) -> String {
    let v: serde_json::Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    v["entities"][id - 1]["components"]["ScriptState"]["data"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn readers_see_the_last_finished_turn_and_untouched_turns_keep_the_text() {
    let d = dir("reads");
    let mut sim = load(&d).unwrap();
    sim.run(6);
    let errors: Vec<_> = sim
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "script_error")
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let seen: Vec<serde_json::Value> = sim
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "saw")
        .map(|e| e.detail["a"].clone())
        .collect();
    // Tick 0: no state yet. Then the writer's state as of the tick before, changing only after
    // its even turns: the shared parse follows each new text.
    let n = serde_json::Value::from;
    assert_eq!(seen, [serde_json::Value::Null, n(0), n(0), n(2), n(2), n(4)]);
    assert!(
        sim.events()
            .events
            .iter()
            .filter(|e| e.kind == "saw")
            .all(|e| e.detail["a"] == e.detail["b"])
    );
    assert_eq!(state(&mut sim, 1), r#"{"n":4}"#);
    // The reader never touched its state: the first turn's text stays.
    assert_eq!(state(&mut sim, 2), "{}");
    assert_eq!(state(&mut sim, 3), r#"{"at":3}"#);
}

#[test]
fn a_restored_snapshot_continues_the_same() {
    let d = dir("restore");
    let mut sim = load(&d).unwrap();
    sim.run(5);
    let snap = sim.save_state();
    sim.run(20);
    let end = sim.state_hash();
    let mut back = load(&d).unwrap();
    back.restore(&snap).unwrap();
    back.run(20);
    assert_eq!(back.state_hash(), end);
}
