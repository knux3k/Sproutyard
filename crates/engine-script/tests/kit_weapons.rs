//! The weapons kit lets go of its shot pool with its holder (decision 0886): the pool's
//! entities are separate, so without `weapon.dispose` they outlived every destroyed holder.

use engine_core::Sim;
use engine_core::module::{Modules, registry_with};
use engine_core::{Registry, scene::SceneName};
use engine_script::ScriptModule;
use std::path::Path;
use std::sync::{Arc, OnceLock};

fn modules() -> Modules {
    static M: OnceLock<Modules> = OnceLock::new();
    M.get_or_init(|| Arc::new(vec![Box::new(ScriptModule::new(registry))]))
        .clone()
}

fn registry() -> Registry {
    registry_with(&modules())
}

const HOLDER: &str = r#"
import * as weapon from "./weapon";
export function start(self: Entity): void { weapon.init(self); }
export function update(self: Entity): void {
  if (engine.tick === 3) engine.destroy(self);
}
export function onDestroy(self: Entity): void { weapon.dispose(self); }
"#;

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
  {"id":1,"name":"turret","components":{"Transform":{"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}},
    "Script":{"path":"holder.ts"},"ScriptInit":{"data":"{\"weapon\":{\"kind\":\"projectile\",\"pool\":4}}"}}}]}"#;

fn shots(sim: &mut Sim) -> usize {
    let mut q = sim.world.query::<&SceneName>();
    q.iter(&sim.world).filter(|n| n.0 == "shot").count()
}

#[test]
fn a_destroyed_holder_takes_its_shot_pool_with_it() {
    let kit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kits/weapons/scenes/kits/weapons/weapon.ts");
    let d = engine_host::temp_dir("kit-weapons-pool").unwrap();
    std::fs::copy(kit, d.path().join("weapon.ts")).unwrap();
    std::fs::write(d.path().join("holder.ts"), HOLDER).unwrap();
    let mut sim =
        Sim::with_modules(SCENE, Some("s.scene.json"), 1, modules(), d.path().to_path_buf()).unwrap();
    sim.run(2);
    assert_eq!(shots(&mut sim), 4, "the pool is made at start");
    sim.run(4);
    let errors: Vec<_> = sim
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "script_error")
        .map(|e| e.detail.clone())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(shots(&mut sim), 0, "and goes with the holder");
}
