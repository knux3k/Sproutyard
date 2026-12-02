//! Decision 0344: `engine.tagged`, `entity.hasTag`, `entity.parent`, `entity.children`, and
//! `engine.destroy` taking an entity's children with it (each with its own `onDestroy`, in id
//! order, in the same tick).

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

/// Entity 1 looks at the tree on tick 1, writes tags on tick 2 and destroys the root on tick 3.
const BOSS: &str = r#"
export function update(self: Entity) {
  if (engine.tick === 1) {
    const root = engine.entity(2)!;
    const leaf = engine.entity(4)!;
    engine.emit("seen", {
      enemies: engine.tagged("enemy").map((e) => e.id),
      flying: engine.tagged("flying").map((e) => e.id),
      none: engine.tagged("nothing").length,
      has: [root.hasTag("enemy"), root.hasTag("flying"), self.hasTag("enemy")],
      children: root.children.map((e) => e.id),
      leafParent: leaf.parent ? leaf.parent.id : null,
      rootParent: root.parent,
      leafChildren: leaf.children.length,
    });
  }
  if (engine.tick === 2) {
    const loose = engine.entity(6)!;
    loose.set("Tags", { tags: ["z", "a", "z"] });
    let refused = "";
    try {
      loose.set("Tags", { tags: ["a", ""] });
    } catch (e) {
      refused = String(e);
    }
    engine.emit("written", { tags: loose.get("Tags"), refused: refused.includes("empty string") });
  }
  if (engine.tick === 3) engine.destroy(engine.entity(2)!);
}
"#;

/// A part: says when it goes.
const PART: &str = r#"
export function update(self: Entity) {}
export function onDestroy(self: Entity) {
  engine.emit("gone", { id: self.id, tick: engine.tick });
}
"#;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-tags-script-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("boss.ts"), BOSS).unwrap();
    std::fs::write(d.join("part.ts"), PART).unwrap();
    d
}

const fn child(parent: u64) -> &'static str {
    match parent {
        2 => {
            r#"{"parent":2,"translation":{"x":1,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}}"#
        }
        _ => {
            r#"{"parent":3,"translation":{"x":1,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}}"#
        }
    }
}

fn load(d: &Path) -> Sim {
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{"FixedStep":{{"dt":0.1}}}},"entities":[
        {{"id":1,"name":"boss","components":{{"Script":{{"path":"boss.ts"}}}}}},
        {{"id":2,"components":{{"Script":{{"path":"part.ts"}},"Tags":{{"tags":["enemy"]}}}}}},
        {{"id":3,"components":{{"Script":{{"path":"part.ts"}},"Tags":{{"tags":["flying","enemy"]}},"ChildOf":{c2}}}}},
        {{"id":4,"components":{{"Script":{{"path":"part.ts"}},"ChildOf":{c3}}}}},
        {{"id":5,"components":{{"ChildOf":{c2}}}}},
        {{"id":6,"components":{{"Tags":{{"tags":["pickup"]}}}}}}]}}"#,
        c2 = child(2),
        c3 = child(3),
    );
    Sim::with_modules(&text, Some("t.scene.json"), 1, modules(), d.to_path_buf()).unwrap()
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
fn tags_children_and_recursive_destroy() {
    let d = dir();
    let mut sim = load(&d);
    for _ in 0..5 {
        sim.step();
    }
    assert_eq!(
        events(&sim, "seen"),
        [json!({
            "enemies": [2, 3], "flying": [3], "none": 0, "has": [true, false, false],
            "children": [3, 5], "leafParent": 3, "rootParent": null, "leafChildren": 0
        })]
    );
    assert_eq!(
        events(&sim, "written"),
        [json!({ "tags": { "tags": ["a", "z"] }, "refused": true })]
    );
    // The root and every part go in the tick it was destroyed, in id order, each after its
    // own `onDestroy`; entity 5 (no script) goes too; entity 6 stays.
    assert_eq!(
        events(&sim, "gone"),
        [
            json!({ "id": 2, "tick": 3 }),
            json!({ "id": 3, "tick": 3 }),
            json!({ "id": 4, "tick": 3 }),
        ]
    );
    let left: Vec<u64> = sim.snapshot().entities.iter().map(|e| e.id).collect();
    assert_eq!(left, [1, 6]);
    let destroyed: Vec<u64> = sim
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "destroyed")
        .filter_map(|e| e.entity)
        .collect();
    assert_eq!(destroyed, [2, 3, 4, 5]);

    // The same run twice gives the same state.
    let mut again = load(&d);
    for _ in 0..5 {
        again.step();
    }
    assert_eq!(sim.state_hash(), again.state_hash());
    let _ = std::fs::remove_dir_all(&d);
}
