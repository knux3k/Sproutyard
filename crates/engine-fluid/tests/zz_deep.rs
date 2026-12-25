//! Scratch: deep sea, fine tiles at 0.25 m, 240 litres poured. Not committed.
use engine_core::Sim;
use engine_fluid::Region;
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_fluid::FluidModule) as Box<dyn engine_core::Module>
    ])
}

fn scene(depth: f32, ratio: u32, dt: f32) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[
        {{"id":1,"components":{{"FluidField":{{"types":"","cells":{{"x":64,"z":64}},"cell_mm":4000,"layers":1,
          "ground":{{"Flat":{{"height":-{depth}}}}},"edges":"Closed","every":4,"chunks":[]}},
          "FluidFine":{{"ratio":{ratio},"tile_cells":{tc},"radius":3.0,"keep_ticks":60,"tiles":[]}}}}}},
        {{"id":10,"components":{{"FluidFocus":{{"field":1,"radius":3.0}},"Transform":{{"translation":{{"x":128.0,"y":0.0,"z":128.0}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}}}}}],
        "resources":{{"FixedStep":{{"dt":{dt}}}}}}}"#,
        tc = ratio * 2
    )
}

fn top(s: &Sim) -> f32 {
    let mut t = f32::MIN;
    for i in 0..41 {
        for j in 0..41 {
            let (x, z) = (118.0 + i as f32 * 0.5, 118.0 + j as f32 * 0.5);
            if let Some(p) = engine_fluid::sample(&s.world, None, x, z) {
                t = t.max(p.surface);
            }
        }
    }
    t
}

#[test]
#[ignore]
fn deep() {
    for depth in [2.5f32, 4.0, 6.0, 8.0, 14.0] {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"));
        let mut s = Sim::with_modules(
            &scene(depth, 16, 1.0 / 60.0),
            Some("t.scene.json"),
            1,
            modules(),
            dir,
        )
        .unwrap();
        s.step();
        engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.0).unwrap();
        for _ in 0..60 {
            s.step();
        }
        let before = top(&s);
        engine_fluid::add(
            &mut s.world,
            None,
            "water",
            Region::Circle {
                x: 128.0,
                z: 128.0,
                r: 0.3,
            },
            240_000,
        )
        .unwrap();
        let mut worst = before;
        for _ in 0..600 {
            s.step();
            worst = worst.max(top(&s));
        }
        println!(
            "depth {depth}: level before {before:.3}, highest {worst:.3}, end {:.3}",
            top(&s)
        );
    }
}
