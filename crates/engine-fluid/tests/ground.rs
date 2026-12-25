//! Fluid over ground that changes (decision 0482, package PHY-10): a hole dug in a lake bed
//! fills and the lake drops by its volume; raised ground lifts the lake with the volume
//! exact; water floods around `FluidBlock` houses and takes their place back when one moves;
//! a pond smaller than a coarse cell holds its level; tiles read the ground too.
//!
//! The ground comes from a small test module that fills the core ground seam from boxes, so
//! these tests do not depend on the terrain crate.

use bevy_ecs::prelude::*;
use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundRead, GroundRect};
use engine_fluid::{Region, summary};
use std::path::PathBuf;
use std::sync::Arc;

/// Ground heights: `base_mm`, then each box `(x0, x1, z0, z1, height)` (mm) in order sets the
/// height of the samples inside it. `pending` is what `changed` reports.
#[derive(Resource, Default)]
struct Boxes {
    base_mm: i64,
    boxes: Vec<[i64; 5]>,
    pending: Vec<GroundRect>,
}

fn heights(world: &World, r: &GroundRead, out: &mut [i64]) -> usize {
    let Some(b) = world.get_resource::<Boxes>() else {
        return 0;
    };
    for j in 0..r.rows {
        for i in 0..r.columns {
            let x = r.x_mm + i as i64 * r.cell_mm + r.cell_mm / 2;
            let z = r.z_mm + j as i64 * r.cell_mm + r.cell_mm / 2;
            out[j * r.columns + i] = b
                .boxes
                .iter()
                .rev()
                .find(|q| x >= q[0] && x < q[1] && z >= q[2] && z < q[3])
                .map_or(b.base_mm, |q| q[4]);
        }
    }
    r.len()
}

fn changed(world: &World, out: &mut Vec<GroundRect>) {
    if let Some(b) = world.get_resource::<Boxes>() {
        out.extend_from_slice(&b.pending);
    }
}

struct TestGround;

impl engine_core::Module for TestGround {
    fn name(&self) -> &'static str {
        "test_ground"
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(Boxes::default());
        world.insert_resource(GroundAccess {
            heights,
            weights: |_, _, _| 0,
            version: |_, _, _| 0,
            changed,
            numbers: |_, _, _, _, _| {},
            height_at: |_, _, _| None,
            edit: |_, _| Err("test ground".into()),
            coarse_heights: |w, r, _, out| heights(w, r, out),
        });
        Ok(())
    }
}

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(TestGround),
        Box::new(engine_fluid::FluidModule),
    ])
}

fn dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"))
}

fn at(x: f32, y: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":{y},"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

/// A field of `n` x `n` cells of `cell_mm` stepped every tick, with `ground` (JSON), fine
/// tiles of `ratio` when above 0 with a focus at (`fx`, `fz`), and `extra` entities.
fn scene(n: u32, cell_mm: u32, ground: &str, ratio: u32, focus: (f32, f32), extra: &[String]) -> String {
    let fine = if ratio > 0 {
        format!(
            r#","FluidFine":{{"ratio":{ratio},"tile_cells":{},"radius":2.0,"keep_ticks":60,"tiles":[]}}"#,
            2 * ratio
        )
    } else {
        String::new()
    };
    let mut ents = vec![format!(
        r#"{{"id":1,"components":{{"FluidField":{{"types":"","cells":{{"x":{n},"z":{n}}},"cell_mm":{cell_mm},"layers":1,
        "ground":{ground},"edges":"Closed","every":1,"chunks":[]}}{fine}}}}}"#
    )];
    if ratio > 0 {
        ents.push(format!(
            r#"{{"id":10,"components":{{"FluidFocus":{{"field":1,"radius":2.0}},{}}}}}"#,
            at(focus.0, 0.0, focus.1)
        ));
    }
    ents.extend_from_slice(extra);
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{}]}}"#,
        ents.join(",")
    )
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap()
}

fn surface(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(f32::NAN, |p| p.surface)
}

fn depth(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(f32::NAN, |p| p.depth)
}

fn stored(s: &Sim) -> u64 {
    summary(&s.world, None).unwrap().types[0].stored
}

/// Changes the ground: box `q` (mm) goes on top, and its rectangle is reported changed for
/// one tick.
fn edit(s: &mut Sim, q: [i64; 5]) {
    {
        let mut b = s.world.resource_mut::<Boxes>();
        b.boxes.push(q);
        b.pending.push(GroundRect {
            x_mm: q[0],
            z_mm: q[2],
            width_mm: q[1] - q[0],
            depth_mm: q[3] - q[2],
        });
    }
    s.step();
    s.world.resource_mut::<Boxes>().pending.clear();
}

fn run(s: &mut Sim, ticks: u32) {
    for _ in 0..ticks {
        s.step();
    }
}

/// A 32 x 32 m lake 1 m deep on flat ground, 2 m cells, four samples a side per cell.
fn lake(ratio: u32, focus: (f32, f32)) -> Sim {
    let mut s = sim(&scene(16, 2000, r#"{"Ground":{"detail":4}}"#, ratio, focus, &[]));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
    run(&mut s, 10);
    s
}

#[test]
fn a_dug_hole_fills_and_the_lake_drops_by_its_volume() {
    let mut s = lake(0, (0.0, 0.0));
    let before = stored(&s);
    // 3 x 3 m, 2 m deep, across four cells (each partly dug: volume-to-level tables).
    edit(&mut s, [15_000, 18_000, 15_000, 18_000, -2_000]);
    run(&mut s, 3_000);
    let want = 1.0 - 18.0 / 1024.0;
    let got = surface(&s, 4.0, 28.0);
    println!(
        "lake {got:.4} m, want {want:.4} m; in the hole {:.4}",
        surface(&s, 16.5, 16.5)
    );
    assert!((got - want).abs() < 0.001, "{got} vs {want}");
    assert!((surface(&s, 16.5, 16.5) - want).abs() < 0.001);
    assert_eq!(stored(&s), before, "no fluid made or lost");
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn raised_ground_lifts_the_lake_with_the_volume_exact() {
    let mut s = lake(0, (0.0, 0.0));
    let before = stored(&s);
    // 8 x 8 m raised 0.5 m, still under water: 32 m3 pushed up over the lake.
    edit(&mut s, [8_000, 16_000, 8_000, 16_000, 500]);
    run(&mut s, 3_000);
    let want = 1.0 + 32.0 / 1024.0;
    let got = surface(&s, 28.0, 28.0);
    println!("lake {got:.4} m, want {want:.4} m");
    assert!((got - want).abs() < 0.001, "{got} vs {want}");
    assert_eq!(stored(&s), before);
    // Raised out of the water: an island, dry on top.
    edit(&mut s, [20_000, 26_000, 4_000, 10_000, 3_000]);
    run(&mut s, 3_000);
    assert!(
        depth(&s, 23.0, 7.0) < 0.001,
        "island top {}",
        depth(&s, 23.0, 7.0)
    );
    let want = want + 1.0 * 36.0 / (1024.0 - 36.0) + 32.0 / 1024.0 * 36.0 / (1024.0 - 36.0);
    let got = surface(&s, 4.0, 28.0);
    println!("lake around the island {got:.4} m, want {want:.4} m");
    assert!((got - want).abs() < 0.002, "{got} vs {want}");
    assert_eq!(stored(&s), before);
}

#[test]
fn a_hole_dug_under_a_fine_tile_fills_from_the_tile() {
    // Fine cells of 0.5 m (ratio 4) in tiles of 2 x 2 coarse cells, a focus over the hole.
    let mut s = lake(4, (16.5, 16.5));
    assert!(!summary(&s.world, None).unwrap().tiles.is_empty());
    let before = stored(&s);
    edit(&mut s, [15_000, 18_000, 15_000, 18_000, -2_000]);
    run(&mut s, 3_000);
    let want = 1.0 - 18.0 / 1024.0;
    let (far, near) = (surface(&s, 4.0, 28.0), surface(&s, 16.5, 16.5));
    println!("lake {far:.4} m, over the hole (fine) {near:.4} m, want {want:.4} m");
    assert!((far - want).abs() < 0.002, "{far} vs {want}");
    assert!((near - want).abs() < 0.002, "{near} vs {want}");
    assert_eq!(stored(&s), before);
    assert!(summary(&s.world, None).unwrap().conserved);
}

fn block(id: u64, x: f32, z: f32, side: f32, height: f32) -> String {
    format!(
        r#"{{"id":{id},"components":{{"FluidBlock":{{"size":{{"x":{side},"y":{height},"z":{side}}}}},{}}}}}"#,
        at(x, height / 2.0, z)
    )
}

#[test]
fn water_floods_around_blocks_and_takes_their_place_when_they_move() {
    // Flat ground (blocks work over any ground): a 6 m house over 3 x 3 cells and a 3 m shed
    // over parts of four.
    let houses = [block(20, 16.0, 16.0, 6.0, 3.0), block(21, 5.5, 5.5, 3.0, 3.0)];
    let mut s = sim(&scene(
        16,
        2000,
        r#"{"Flat":{"height":0.0}}"#,
        0,
        (0.0, 0.0),
        &houses,
    ));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.5).unwrap();
    run(&mut s, 2_000);
    let before = stored(&s);
    let free = 1024.0f32 - 36.0 - 9.0;
    assert!(
        (before as f32 / 1e6 - 0.5 * free).abs() < 0.01,
        "filled around the houses: {} m3",
        before as f64 / 1e6
    );
    assert!(
        depth(&s, 16.0, 16.0) < 0.001,
        "inside the house {}",
        depth(&s, 16.0, 16.0)
    );
    assert!((surface(&s, 28.0, 28.0) - 0.5).abs() < 0.001);
    assert!(
        (surface(&s, 3.0, 3.0) - 0.5).abs() < 0.002,
        "beside the shed {}",
        surface(&s, 3.0, 3.0)
    );
    // The cell the shed half covers holds water in its open part at the lake's level.
    assert!(
        (surface(&s, 7.0, 7.0) - 0.5).abs() < 0.002,
        "by the shed {}",
        surface(&s, 7.0, 7.0)
    );
    // The house moves out of the water: its place fills, the lake drops.
    let mut q = s
        .world
        .query::<(&engine_core::scene::SceneId, &mut engine_core::spatial::Transform)>();
    for (id, mut t) in q.iter_mut(&mut s.world) {
        if id.0 == 20 {
            t.translation.y = 10.0;
        }
    }
    run(&mut s, 3_000);
    let want = 0.5 * free / (free + 36.0);
    let got = surface(&s, 28.0, 28.0);
    println!("lake after the house left {got:.4} m, want {want:.4} m");
    assert!((got - want).abs() < 0.001, "{got} vs {want}");
    assert!((surface(&s, 16.0, 16.0) - want).abs() < 0.001);
    assert_eq!(stored(&s), before);
}

#[test]
fn a_pond_smaller_than_a_cell_holds_its_level() {
    // 8 m cells on ground 1 m high, a pit 4 x 4 m and 1 m deep inside one cell; eight
    // samples a side. Half a metre of water in the pit: 8 m3.
    let mut s = sim(&scene(4, 8000, r#"{"Ground":{"detail":8}}"#, 0, (0.0, 0.0), &[]));
    {
        let mut b = s.world.resource_mut::<Boxes>();
        b.base_mm = 1_000;
        b.boxes.push([9_000, 13_000, 9_000, 13_000, 0]);
        b.pending.push(GroundRect {
            x_mm: 0,
            z_mm: 0,
            width_mm: 32_000,
            depth_mm: 32_000,
        });
    }
    s.step();
    s.world.resource_mut::<Boxes>().pending.clear();
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::Circle {
            x: 11.0,
            z: 11.0,
            r: 0.0,
        },
        8_000_000,
    )
    .unwrap();
    run(&mut s, 1_200);
    let level = surface(&s, 11.0, 11.0);
    println!("pond level {level:.4} m (fine level 0.5)");
    assert!((level - 0.5).abs() < 0.02, "{level}");
    assert!(depth(&s, 20.0, 11.0) < 0.001, "the cell beside it stays dry");
    assert_eq!(stored(&s), 8_000_000);
}
