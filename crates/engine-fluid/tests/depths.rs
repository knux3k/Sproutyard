//! Depth at many points at once (decision 0899): the same bits as `sample` at each point, in
//! dry and wet cells, under two layers, in fine tiles and off the field.

use engine_core::Sim;
use engine_core::module::FluidAccess;
use engine_fluid::{Region, add, sample};
use std::path::PathBuf;
use std::sync::Arc;

/// A 64 x 64 m field of 1 m cells, two layers, with fine tiles round (20, 20), after a while
/// of flow: "water" poured at the focus, "oil" beside it.
fn sea() -> Sim {
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ]);
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"components":{"FluidField":{"types":"layers.fluids.json","cells":{"x":64,"z":64},"cell_mm":1000,"layers":2,
        "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":4,"chunks":[]},
        "FluidFine":{"ratio":4,"tile_cells":32,"radius":4.0,"keep_ticks":60,"tiles":[]}}},
        {"id":10,"components":{"FluidFocus":{"field":1,"radius":4.0},"Transform":{"translation":{"x":20.0,"y":0.0,"z":20.0},
        "rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}}]}"#;
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"));
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules, dir).unwrap();
    s.step();
    let pool = |x: f32, z: f32, r: f32| Region::Circle { x, z, r };
    add(&mut s.world, None, "water", pool(20.0, 20.0, 5.0), 60_000_000).unwrap();
    add(&mut s.world, None, "oil", pool(26.0, 22.0, 6.0), 60_000_000).unwrap();
    s.run(40);
    s
}

/// `n` points spread over the field and a little past its edges.
fn points(n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|i| {
            [
                (i * 37 % 681) as f32 * 0.1 - 2.0,
                (i * 53 % 677) as f32 * 0.1 - 2.0,
            ]
        })
        .collect()
}

#[test]
fn depths_at_many_points_have_the_bits_of_a_sample_at_each() {
    let mut s = sea();
    let pts = points(5_000);
    let access = *s.world.resource::<FluidAccess>();
    let before = s.state_hash();
    let mut out = vec![Some(-1.0f32); pts.len()];
    let inside = (access.depths)(&s.world, &pts, &mut out);
    let mut tops = vec![Some(-1.0f32); pts.len()];
    assert_eq!((access.surfaces)(&s.world, &pts, &mut tops), inside);
    let (mut wet, mut two) = (0, 0);
    for ((p, d), top) in pts.iter().zip(&out).zip(&tops) {
        let one = sample(&s.world, None, p[0], p[1]);
        assert_eq!(
            d.map(f32::to_bits),
            one.as_ref().map(|o| o.depth.to_bits()),
            "at {p:?}"
        );
        assert_eq!(
            top.map(f32::to_bits),
            one.as_ref().map(|o| o.surface.to_bits()),
            "surface at {p:?}"
        );
        wet += usize::from(d.is_some_and(|d| d > 0.0));
        two += usize::from(one.is_some_and(|o| o.layers.len() == 2));
    }
    assert_eq!(inside, out.iter().filter(|d| d.is_some()).count());
    assert!(inside < pts.len(), "some points lie off the field");
    assert!(wet > 100 && two > 10, "{wet} wet, {two} with two layers");
    assert!(!engine_fluid::summary(&s.world, None).unwrap().tiles.is_empty());
    assert_eq!(s.state_hash(), before, "a read changes nothing");
    // As many as the shorter slice holds; the rest is left alone.
    let mut few = [Some(-1.0f32); 3];
    assert_eq!((access.depths)(&s.world, &[[20.0, 20.0]], &mut few), 1);
    assert_eq!(few[1..], [Some(-1.0); 2]);
}

/// Release only (`cargo test --release -p engine-fluid --test depths -- --ignored --nocapture`):
/// 1,100 points in one call against `FluidAccess::sample` for each.
#[test]
#[ignore]
fn depths_at_1100_points_cost() {
    let s = sea();
    let access = *s.world.resource::<FluidAccess>();
    let pts = points(1_100);
    let mut out = vec![None; pts.len()];
    for round in 0..3 {
        let t = std::time::Instant::now();
        for _ in 0..1_000 {
            for (p, o) in pts.iter().zip(&mut out) {
                *o = (access.sample)(std::hint::black_box(&s.world), p[0], p[1]).map(|v| v[0]);
            }
            std::hint::black_box(&out);
        }
        let each = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        for _ in 0..1_000 {
            (access.depths)(std::hint::black_box(&s.world), &pts, &mut out);
            std::hint::black_box(&out);
        }
        let once = t.elapsed().as_secs_f64() * 1000.0;
        println!("round {round}: sample each {each:.1} us, depths {once:.1} us");
    }
}
