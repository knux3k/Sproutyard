//! Contact and hand events of the last tick survive a snapshot restored into a fresh
//! simulation (decision 0886): scripts hear them on the first tick after, as they would
//! have when continuing.

use engine_core::Registry;
use engine_core::Sim;
use engine_core::module::{EventLog, Modules, registry_with};
use engine_script::ScriptModule;
use std::sync::{Arc, OnceLock};

fn modules() -> Modules {
    static M: OnceLock<Modules> = OnceLock::new();
    M.get_or_init(|| Arc::new(vec![Box::new(ScriptModule::new(registry))]))
        .clone()
}

fn registry() -> Registry {
    registry_with(&modules())
}

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
  {"id":1,"name":"a","components":{"Position":{"x":0,"y":0,"z":0},"Script":{"path":"s.ts"}}},
  {"id":2,"name":"b","components":{"Position":{"x":1,"y":0,"z":0},"Script":{"path":"s.ts"}}}]}"#;

const SCRIPT: &str = r#"
export function onCollisionEnter(self: Entity, other: Entity): void {
  self.state.hits = (self.state.hits ?? 0) + 1;
}
export function onMessage(self: Entity, m: { kind: string }): void {
  self.state.mail = (self.state.mail ?? 0) + 1;
}
export function update(self: Entity): void {}
"#;

#[test]
fn contact_and_hand_events_survive_a_fresh_restore() {
    let d = engine_host::temp_dir("script-carry").unwrap();
    std::fs::write(d.path().join("s.ts"), SCRIPT).unwrap();
    let load =
        || Sim::with_modules(SCENE, Some("t.scene.json"), 1, modules(), d.path().to_path_buf()).unwrap();
    let mut a = load();
    a.run(3);
    // What physics and the hands module log during a tick, for the next script stage.
    let t = a.tick() - 1;
    let mut log = a.world.resource_mut::<EventLog>();
    log.push(t, "collision_started", Some(1), Some(2), serde_json::Value::Null);
    log.push(t, "hand_grab", Some(1), Some(2), serde_json::Value::Null);
    let snap = a.save_state();
    let mut b = load();
    b.restore(&snap).unwrap();
    a.run(2);
    b.run(2);
    let state = |sim: &mut Sim| sim.snapshot().to_text();
    assert!(state(&mut a).contains("hits"), "continuing hears the contact");
    let (sa, sb) = (state(&mut a), state(&mut b));
    assert_eq!(sb, sa, "a fresh restore hears it too");
    assert_eq!(b.state_hash(), a.state_hash());
}
