//! The scene whose instructions `scripts/fluid-step-cost.sh` counts (decision 0963): a small
//! pond of 4 m cells with fine tiles round two foci and water poured in at both, every tick.

use engine_core::Sim;
use engine_fluid::{Region, summary};
use std::path::PathBuf;
use std::sync::Arc;

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"entities":[
{"id":1,"components":{"FluidField":{"types":"","cells":{"x":32,"z":32},"cell_mm":4000,"layers":1,
 "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":4,"chunks":[]},
 "FluidFine":{"ratio":8,"tile_cells":32,"radius":4.0,"keep_ticks":60,"tiles":[]}}},
{"id":10,"components":{"FluidFocus":{"field":1,"radius":4.0},"Transform":{"translation":{"x":60.0,"y":0.0,"z":60.0},
 "rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}},
{"id":11,"components":{"FluidFocus":{"field":1,"radius":4.0},"Transform":{"translation":{"x":76.0,"y":0.0,"z":64.0},
 "rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}}]}"#;

fn rect(x0: f32, z0: f32, x1: f32, z1: f32) -> Region {
    Region::Rect { x0, z0, x1, z1 }
}

#[test]
#[ignore = "run by scripts/fluid-step-cost.sh under valgrind"]
fn pouring_into_a_pond_with_fine_tiles() {
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ]);
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"));
    let mut s = Sim::with_modules(SCENE, Some("test.scene.json"), 1, modules, dir).unwrap();
    engine_fluid::fill_level(&mut s.world, None, "water", rect(40.0, 40.0, 88.0, 88.0), 2.0).unwrap();
    for _ in 0..100 {
        for at in [rect(56.0, 56.0, 60.0, 60.0), rect(72.0, 64.0, 76.0, 68.0)] {
            engine_fluid::add(&mut s.world, None, "water", at, 20_000).unwrap();
        }
        s.step();
    }
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved && sum.tiles.len() == 6, "{:?}", sum.tiles);
}
