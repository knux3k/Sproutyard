//! Decision 0342: an off entity gets no turn, hears `onDisable` / `onEnable`, keeps its
//! timers' remaining time, and `entity.active` / `entity.setActive` switch it.

use engine_core::module::{Modules, registry_with};
use engine_core::{Registry, Sim};
use engine_script::ScriptModule;
use serde_json::Value;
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

/// Entity 1 switches entity 2 off at tick 5 and on at tick 25, and records what
/// `worker.active` says.
const SWITCH: &str = r#"
export function update(self: Entity) {
  const w = engine.find("worker")!;
  if (engine.tick === 5) w.setActive(false);
  if (engine.tick === 25) w.setActive(true);
  if (engine.tick === 5 || engine.tick === 6 || engine.tick === 26) engine.emit("seen", { tick: engine.tick, active: w.active });
}
"#;

/// Counts its turns and beats every second (10 ticks).
const WORKER: &str = r#"
export function start(self: Entity) {
  self.state.n = 0;
  engine.every(1, beat);
}
export function beat(self: Entity) {
  engine.emit("beat");
}
export function onDisable(self: Entity) {
  engine.emit("off", { n: self.state.n });
}
export function onEnable(self: Entity) {
  engine.emit("on", { n: self.state.n });
}
export function update(self: Entity) {
  self.state.n += 1;
}
"#;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-inactive-script-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("switch.ts"), SWITCH).unwrap();
    std::fs::write(d.join("worker.ts"), WORKER).unwrap();
    d
}

fn load(d: &Path) -> Sim {
    let text = r#"{"format":"marionette.scene","version":1,"resources":{"FixedStep":{"dt":0.1}},"entities":[
        {"id":1,"name":"switch","components":{"Script":{"path":"switch.ts"}}},
        {"id":2,"name":"worker","components":{"Script":{"path":"worker.ts"}}}]}"#;
    Sim::with_modules(text, Some("t.scene.json"), 1, modules(), d.to_path_buf()).unwrap()
}

fn events(sim: &Sim, kind: &str) -> Vec<(u64, Value)> {
    sim.events()
        .events
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| (e.tick, e.detail.clone()))
        .collect()
}

fn ticks(sim: &Sim, kind: &str) -> Vec<u64> {
    events(sim, kind).into_iter().map(|(t, _)| t).collect()
}

fn count(sim: &mut Sim) -> u64 {
    let scene: Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    let data = scene["entities"][1]["components"]["ScriptState"]["data"]
        .as_str()
        .unwrap()
        .to_string();
    serde_json::from_str::<Value>(&data).unwrap()["n"]
        .as_u64()
        .unwrap()
}

#[test]
fn an_off_entity_skips_turns_hears_its_hooks_and_keeps_its_timers() {
    let d = dir();
    let mut sim = load(&d);
    sim.run(45); // ticks 0 to 44
    assert!(
        ticks(&sim, "script_error").is_empty(),
        "{:?}",
        events(&sim, "script_error")
    );
    // Turns at ticks 0..=5 and 26..=44.
    assert_eq!(count(&mut sim), 6 + 19);
    assert_eq!(events(&sim, "off"), [(5, serde_json::json!({ "n": 6 }))]);
    assert_eq!(events(&sim, "on"), [(25, serde_json::json!({ "n": 6 }))]);
    // Due at 10, 20, ...: the 20 ticks spent off move them to 30 and 40.
    assert_eq!(ticks(&sim, "beat"), [30, 40]);
    let seen: Vec<bool> = events(&sim, "seen")
        .iter()
        .map(|(_, d)| d["active"].as_bool().unwrap())
        .collect();
    assert_eq!(seen, [true, false, true], "active changes after the script stage");
}

#[test]
fn a_snapshot_taken_while_off_continues_the_same() {
    let d = dir();
    let mut sim = load(&d);
    sim.run(15);
    let snap = sim.save_state();
    assert!(snap.scene.contains("\"Inactive\""));
    assert!(!snap.scene.contains("\"Off\""));
    sim.run(30);
    let end = sim.state_hash();
    let mut back = load(&d);
    back.restore(&snap).unwrap();
    back.run(30);
    assert_eq!(back.state_hash(), end);
    assert_eq!(ticks(&back, "beat"), [30, 40]);
}

/// Messages to an off entity wait in its inbox (decision 0343), but no more than
/// `MAX_INBOX`: the oldest go first, and the drop is logged once. Back on, the entity hears
/// the newest ones in order.
#[test]
fn an_off_entitys_inbox_is_bounded() {
    let sender = r#"
export function update(self: Entity) {
  const w = engine.find("worker")!;
  if (engine.tick === 0) w.setActive(false);
  if (engine.tick >= 1 && engine.tick <= 400) engine.send(w, "hit", { n: engine.tick });
  if (engine.tick === 401) w.setActive(true);
}
"#;
    let worker = r#"
export function onMessage(self: Entity, m: { detail: { n: number } }) {
  self.state.heard = (self.state.heard ?? 0) + 1;
  self.state.first ??= m.detail.n;
  self.state.last = m.detail.n;
}
export function update(self: Entity) {}
"#;
    let d = engine_host::temp_dir("inactive-inbox").unwrap();
    std::fs::write(d.path().join("switch.ts"), sender).unwrap();
    std::fs::write(d.path().join("worker.ts"), worker).unwrap();
    let mut sim = load(d.path());
    sim.run(401);
    let scene: Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    let inbox = scene["entities"][1]["components"]["ScriptInbox"]["data"]
        .as_str()
        .unwrap()
        .to_string();
    let list: Vec<Value> = serde_json::from_str(&inbox).unwrap();
    assert_eq!(list.len(), 256);
    assert_eq!(list[0]["detail"]["n"], 400 - 255);
    let logs = events(&sim, "script_log");
    assert_eq!(logs.len(), 1, "{logs:?}");
    sim.run(2);
    let scene: Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    let data = scene["entities"][1]["components"]["ScriptState"]["data"]
        .as_str()
        .unwrap();
    let state: Value = serde_json::from_str(data).unwrap();
    assert_eq!(
        (state["heard"].as_u64(), state["last"].as_u64()),
        (Some(256), Some(400))
    );
    assert!(
        events(&sim, "script_error").is_empty(),
        "{:?}",
        events(&sim, "script_error")
    );
}
