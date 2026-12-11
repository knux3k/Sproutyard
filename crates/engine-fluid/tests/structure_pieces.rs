//! Freed structure pieces in fluid (package PHY-16, decision 0626, on PHY-11's bodies in
//! fluid): a house standing over a pool loses its foundation, every piece breaks loose, the
//! wooden planks float at the surface and the stone foundation sinks to the floor.

use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_physics::{StructurePiece, StructureRequest, StructureRequests};
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_fluid::FluidModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
    ])
}

const SCENE: &str = r#"{"format":"marionette.scene","version":1,
  "resources":{"PhysicsSettings":{"gravity":{"x":0.0,"y":-9.81,"z":0.0},"mode":"Dim3"}},
  "entities":[
    {"id":1,"components":{"Transform":{"translation":{"x":0.0,"y":-3.0,"z":0.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}},
      "FluidVolume":{"size":{"x":30.0,"y":6.0,"z":30.0},"density":1000.0,"drag":1.0,"flow":{"x":0.0,"y":0.0,"z":0.0}}}},
    {"id":3,"components":{"Transform":{"translation":{"x":0.0,"y":-6.5,"z":0.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}},
      "Collider":{"shape":{"Cuboid":{"half_extents":{"x":15.0,"y":0.5,"z":15.0}}},"friction":0.8,"restitution":0.0,"density":1.0,"sensor":false}}},
    {"id":2,"components":{"Transform":{"translation":{"x":0.0,"y":0.5,"z":0.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}},
      "Structure":{"pieces":"assets/house.structure.json","stage":2,"support":true}}}]}"#;

#[test]
fn a_freed_plank_floats_and_the_stone_sinks() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut s = Sim::with_modules(SCENE, None, 1, modules(), dir).unwrap();
    s.world.insert_resource(StructureRequests {
        list: vec![StructureRequest {
            structure: 2,
            free: vec!["Foundation".into()],
            ..Default::default()
        }],
    });
    s.run(1200);
    let mut q = s.world.query::<(&SceneId, &StructurePiece, &Transform)>();
    let mut heights: Vec<(u32, f32)> = q
        .iter(&s.world)
        .map(|(_, p, t)| (p.piece, t.translation.y))
        .collect();
    heights.sort_by_key(|h| h.0);
    // Stage 2: foundation, frame and walls, all freed by the support rule.
    assert_eq!(heights.len(), 19, "{heights:?}");
    let y = |piece: u32| heights.iter().find(|h| h.0 == piece).map_or(f32::NAN, |h| h.1);
    // Piece 0 is the stone foundation (2400 kg/m3); 7 to 18 are planks (450 kg/m3).
    println!(
        "foundation at {}, planks at {:?}",
        y(0),
        (7..19).map(y).collect::<Vec<_>>()
    );
    // The pool's floor is at -6; the 0.3 m slab rests on it.
    assert!(
        (y(0) + 5.85).abs() < 0.05,
        "the foundation is at {}, not on the floor",
        y(0)
    );
    for plank in 7..19 {
        let h = y(plank);
        assert!(
            h > -0.6 && h < 0.6,
            "plank {plank} at {h}: not floating at the surface (0)"
        );
    }
}
