//! Structures from a STEP file alone (AST-19, decision 0794): a structure file names a STEP
//! model's stages as its pieces, the standing collider is one hull per solid, the roof stage
//! comes off as a piece, the state hash with those colliders is pinned (the Linux and Windows
//! test jobs both check it), and a STEP model with no collider changes no hash.

use engine_core::module::RayFilter;
use engine_core::scene::SceneId;
use engine_core::{Module, Sim};
use engine_physics::{PhysicsModule, StructurePiece, StructureRequest, StructureRequests, StructureState};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine-step/tests/fixtures")
}

/// A game folder holding the fixture building and a structure file of its two stages.
fn game(tag: &str) -> engine_host::TempDir {
    let d = engine_host::temp_dir(&format!("structures-step-{tag}")).unwrap();
    std::fs::copy(fixtures().join("stages.step"), d.path().join("stages.step")).unwrap();
    let plan = json!({ "model": "stages.step", "stages": ["base", "roof"], "pieces": [
        { "name": "1_base", "stage": 0, "material": "stone", "mass": 60.0 },
        { "name": "2_roof", "stage": 1, "material": "felt", "mass": 8.0, "rests_on": ["1_base"] } ] });
    std::fs::write(d.path().join("stages.structure.json"), plan.to_string()).unwrap();
    d
}

fn at(x: f32, y: f32, z: f32) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": z }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn sim(dir: &Path, entities: Vec<Value>) -> Sim {
    let text = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": entities })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(&text, None, 1, modules, dir.to_path_buf()).unwrap()
}

fn building(dir: &Path, stage: u32) -> Sim {
    let ground = json!({ "id": 1, "components": { "Transform": at(0.0, -0.5, 0.0),
        "Collider": { "shape": { "Cuboid": { "half_extents": { "x": 5, "y": 0.5, "z": 5 } } },
            "friction": 0.8, "restitution": 0, "density": 1, "sensor": false } } });
    let house = json!({ "id": 2, "components": { "Transform": at(0.0, 0.0, 0.0),
        "Structure": { "pieces": "stages.structure.json", "stage": stage, "support": true } } });
    sim(dir, vec![ground, house])
}

/// The height and entity of the first thing a ray straight down meets at (x, z).
fn top(s: &Sim, x: f32, z: f32) -> Option<(u64, f32)> {
    engine_physics::raycast(&s.world, [x, 1.0, z], [0.0, -1.0, 0.0], 2.0, RayFilter::default())
        .map(|h| (h.entity, h.point[1]))
}

fn standing(s: &mut Sim) -> Vec<u32> {
    let mut q = s.world.query::<(&SceneId, &StructureState)>();
    q.iter(&s.world)
        .find(|(i, _)| i.0 == 2)
        .unwrap()
        .1
        .standing
        .clone()
}

fn ask(s: &mut Sim, r: StructureRequest) {
    s.world
        .get_resource_or_insert_with(StructureRequests::default)
        .list
        .push(r);
}

#[test]
fn the_roof_stage_of_a_step_file_comes_off_as_a_piece() {
    let d = game("roof");
    let mut s = building(d.path(), 0);
    s.run(1);
    // 10 mm of stone with a 4 mm plank along its middle. One hull per solid: 10 mm from the
    // plank, the stone's own top (one hull of both would slope up to the plank).
    let (id, y) = top(&s, 0.02, 0.012).unwrap();
    assert_eq!(id, 2);
    assert!((y - 0.010).abs() < 1e-4, "stone top {y}");
    let (_, y) = top(&s, 0.02, 0.0).unwrap();
    assert!((y - 0.014).abs() < 1e-4, "plank top {y}");
    // The roof stage: felt 3 mm thick above the plank.
    let mut s = building(d.path(), 1);
    s.run(1);
    assert_eq!(standing(&mut s), vec![0, 1]);
    let (_, y) = top(&s, 0.02, 0.012).unwrap();
    assert!((y - 0.017).abs() < 1e-4, "felt top {y}");
    // Taken away, the roof leaves the stone and plank as they stood.
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            remove: vec!["2_roof".into()],
            ..Default::default()
        },
    );
    s.run(1);
    assert_eq!(standing(&mut s), vec![0]);
    let (_, y) = top(&s, 0.02, 0.012).unwrap();
    assert!((y - 0.010).abs() < 1e-4, "stone top again {y}");
    // Broken loose, it is a body of its own.
    let mut s = building(d.path(), 1);
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            free: vec!["2_roof".into()],
            ..Default::default()
        },
    );
    s.run(2);
    assert_eq!(standing(&mut s), vec![0]);
    let mut q = s.world.query::<&StructurePiece>();
    let freed: Vec<u32> = q.iter(&s.world).map(|p| p.piece).collect();
    assert_eq!(freed, vec![1]);
}

#[test]
fn a_step_structure_hashes_the_same_on_every_machine() {
    let d = game("hash");
    let mut s = building(d.path(), 1);
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            free: vec!["2_roof".into()],
            ..Default::default()
        },
    );
    s.run(60);
    assert_eq!(
        s.state_hash(),
        "6179ec2adbf3f686c2e5d4110fffc2a4a16b1b4d85e3e7ea6ed1d58a83d26fc5"
    );
}

#[test]
fn a_step_model_without_a_collider_changes_no_hash() {
    let run = |file: &str| {
        let d = engine_host::temp_dir("structures-step-plain").unwrap();
        std::fs::copy(fixtures().join(file), d.path().join("model.step")).unwrap();
        let model = json!({ "id": 3, "components": { "Transform": at(0.0, 0.0, 0.0),
            "Model": { "asset": "model.step" } } });
        let mut s = sim(d.path(), vec![model]);
        s.run(10);
        s.state_hash()
    };
    assert_eq!(run("stages.step"), run("shed.step"));
}
