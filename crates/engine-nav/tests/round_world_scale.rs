//! Package NAV-7 (decision 0359) on real round terrain: `examples/round-world-scale/crowd`, a
//! round world of 1.3 km radius with streamed noise tiles up to 40 m above the sphere and
//! 2,000 crowd rows on a `NavSurface` that reads the ground seam. Rows and route corners stand
//! on the tiles' ground (not the sphere) wherever tiles are loaded; a stroke that raises a hill
//! is followed; runs give the same hash on 1 and 4 threads. Far from the anchor, where no tile
//! is loaded, the surface stands on the terrain's coarse ground (WLD-19, decision 0652).

use bevy_ecs::prelude::World;
use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode, GroundFaces, GroundRead, NO_GROUND};
use engine_core::module::NavAccess;
use engine_core::round::Sphere;
use engine_jobs::Jobs;
use engine_nav::crowd::CrowdWorld;
use std::path::{Path, PathBuf};

const SCENE: &str = "round-world-scale/crowd.scene.json";
const CROWD: u64 = 10;
const PLANET: u64 = 1;
/// Radius of the scene's planet (a face of 16 cells of 128 m is a quarter great circle).
const R: f64 = 2048.0 * 2.0 / std::f64::consts::PI;
/// Half a navigation cell (resolution 128: about 16 m) is the package's promise.
const HALF_CELL: f64 = 8.0;

fn modules() -> engine_core::Modules {
    std::sync::Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_cells::CellsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_nav::NavModule),
        Box::new(engine_nav::crowd::CrowdModule),
    ])
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn load(threads: usize) -> Sim {
    let text = std::fs::read_to_string(examples().join(SCENE)).unwrap();
    let mut sim = Sim::with_modules(&text, Some(SCENE), 1, modules(), examples()).unwrap();
    sim.world.insert_resource(Jobs::with_threads(threads));
    sim
}

/// The seam's ground under a world point as distance from the planet's centre, or `None`
/// where no tile is loaded.
fn ground_r(world: &World, p: [f32; 3]) -> Option<f64> {
    ground_r_cells(world, p, 1)
}

/// [`ground_r`] read as one cell of `cell_mm` centred on the point: cells as coarse as a
/// tile's coarse step are answered over tiles not loaded too.
fn ground_r_cells(world: &World, p: [f32; 3], cell_mm: i64) -> Option<f64> {
    let face_mm = GroundFaces::face_mm(world)?;
    let sphere = Sphere::new(R, face_mm as f64 / 1000.0);
    let (f, s, t) = sphere.locate(p.map(f64::from));
    let mm = |m: f64| ((m * 1000.0).round() as i64).clamp(0, face_mm - 1);
    let read = GroundRead {
        x_mm: f as i64 * face_mm + mm(s) - cell_mm / 2,
        z_mm: mm(t) - cell_mm / 2,
        cell_mm,
        columns: 1,
        rows: 1,
    };
    let mut h = [NO_GROUND];
    GroundAccess::read_heights(world, &read, &mut h)?;
    (h[0] != NO_GROUND).then(|| R + h[0] as f64 / 1000.0)
}

fn norm(p: [f32; 3]) -> f64 {
    p.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt()
}

/// Rows over loaded ground, and the largest gap between a row and the ground under it.
fn rows_on_ground(sim: &Sim) -> (usize, f64) {
    let rows = sim.world.resource::<CrowdWorld>().rows(CROWD).unwrap_or_default();
    let mut on = 0;
    let mut worst = 0.0f64;
    for r in rows {
        if let Some(g) = ground_r(&sim.world, r.pos) {
            on += 1;
            worst = worst.max((norm(r.pos) - g).abs());
        }
    }
    (on, worst)
}

#[test]
fn rows_and_route_corners_stand_on_the_tiles_and_follow_a_raised_hill() {
    let mut sim = load(1);
    for _ in 0..300 {
        sim.step();
    }
    let (on, worst) = rows_on_ground(&sim);
    assert!(on > 1000, "only {on} rows over loaded ground");
    assert!(worst < HALF_CELL, "a row is {worst} m off the ground");
    // The bare sphere would leave them up to 40 m under it: the ground is really high here.
    let rows = sim.world.resource::<CrowdWorld>().rows(CROWD).unwrap_or_default();
    let high = rows.iter().filter(|r| norm(r.pos) > R + 10.0).count();
    assert!(high > 100, "{high} rows stand over 10 m above the sphere");

    // A route's corners lie on the ground too.
    let top = (R + 45.0) as f32;
    let (from, to) = ([0.0, top, 0.0], [150.0, top, -150.0]);
    let path = sim.world.resource::<NavAccess>().path;
    let route = (0..5)
        .find_map(|_| path(&mut sim.world, PLANET, from, to, 0.0).unwrap())
        .expect("a route");
    assert!(route.corners.len() >= 2);
    for c in &route.corners {
        let g = ground_r(&sim.world, *c).expect("corners over loaded tiles");
        assert!(
            (norm(*c) - g).abs() < HALF_CELL,
            "corner {c:?}: {} vs ground {g}",
            norm(*c)
        );
    }

    // Raise a hill 12 m under the spawn; the surface follows within its cap a tick.
    let edit = sim.world.resource::<GroundAccess>().edit;
    let face_mm = GroundFaces::face_mm(&sim.world).unwrap();
    let mid = 2.5 * face_mm as f64 / 1000.0;
    let before = ground_r(&sim.world, [0.0, top, 0.0]).unwrap();
    edit(
        &mut sim.world,
        &GroundEdit {
            mode: GroundEditMode::Raise,
            x: mid,
            z: 0.5 * face_mm as f64 / 1000.0,
            radius: 40.0,
            amount: 2400,
            layer: 0,
            height: 0,
        },
    )
    .unwrap();
    let after = ground_r(&sim.world, [0.0, top, 0.0]).unwrap();
    assert!(
        after > before + 5.0,
        "the stroke raised the ground: {before} -> {after}"
    );
    for _ in 0..30 {
        sim.step();
    }
    let nav = sim.world.resource::<engine_nav::NavWorld>();
    assert_eq!(nav.ground_waiting(PLANET), Some(0));
    let g = nav.grid(PLANET).unwrap();
    let c = g.cell_of([0.0, 1.0, 0.0]);
    let d = g.centre[c as usize].map(|v| v * R as f32);
    // A cell stands on the ground read as one cell of its own size (TLS-17): the tiles' coarse
    // samples, the same whether a tile is loaded, which are the live heights at the samples.
    let cell_mm =
        (f64::from(g.radius) * std::f64::consts::FRAC_PI_2 / f64::from(g.n) * 1000.0).round() as i64;
    let h = f64::from(g.height[c as usize]);
    let (want, point) = (
        ground_r_cells(&sim.world, d, cell_mm).unwrap(),
        ground_r(&sim.world, d).unwrap(),
    );
    assert!(want > before + 3.0, "the hill reaches the cell's centre: {want}");
    assert!(
        (h - want).abs() < 2e-3,
        "the surface's cell under the hill: {h} vs ground {want}"
    );
    assert!(
        (h - point).abs() < 1.0,
        "the cell is {h}, the ground at its centre {point}"
    );
}

#[test]
fn far_cells_stand_on_the_coarse_ground_of_tiles_not_loaded() {
    let mut sim = load(1);
    for _ in 0..60 {
        sim.step();
    }
    let nav = sim.world.resource::<engine_nav::NavWorld>();
    let g = nav.grid(PLANET).unwrap();
    // The anchor stands over the top of the world (+Y); cells more than 0.5 rad (650 m) from
    // it are over tiles that never load.
    let (mut far, mut high, mut worst) = (0, 0, 0.0f64);
    for (c, d) in g.centre.iter().enumerate() {
        if d[1] > 0.5f32.cos() {
            continue;
        }
        let p = d.map(|v| v * R as f32);
        assert!(ground_r(&sim.world, p).is_none(), "no tile loaded at {p:?}");
        let Some(want) = ground_r_cells(&sim.world, p, 16_000) else {
            continue;
        };
        far += 1;
        let h = f64::from(g.height[c]);
        worst = worst.max((h - want).abs());
        if h > R + 5.0 {
            high += 1;
        }
    }
    assert!(far > 50_000, "{far} far cells read");
    assert!(worst < HALF_CELL, "a far cell is {worst} m off the coarse ground");
    // The bare sphere would hold them all at R.
    assert!(
        high > far / 2,
        "{high} of {far} far cells stand over 5 m above the sphere"
    );
}

#[test]
fn runs_repeat_on_four_threads() {
    let mut one = load(1);
    let mut four = load(4);
    for _ in 0..240 {
        one.step();
        four.step();
    }
    assert_eq!(one.state_hash(), four.state_hash());
}

/// Package ANI-11 (decision 0763): the same world and crowd drawn, 40 degrees from the pole
/// (`examples/round-world-scale/crowd-cards`). Every drawn copy stands on the way out from the
/// planet's centre, and a walking copy faces along its own velocity in that tangent plane.
#[test]
fn drawn_copies_stand_on_the_way_out_and_face_where_they_walk() {
    use engine_core::spatial::{BulkDrawContext, CrowdDrawHooks, up_frame};
    const CARDS: &str = "round-world-scale/crowd-cards.scene.json";
    let text = std::fs::read_to_string(examples().join(CARDS)).unwrap();
    // The drawn scene also needs the module that owns `CrowdDraw`.
    let mut list = vec![Box::new(engine_anim::AnimModule) as Box<dyn engine_core::Module>];
    list.extend([
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_cells::CellsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_nav::NavModule),
        Box::new(engine_nav::crowd::CrowdModule),
    ]);
    let mut sim = Sim::with_modules(&text, Some(CARDS), 1, std::sync::Arc::new(list), examples()).unwrap();
    sim.world.insert_resource(Jobs::with_threads(1));
    for _ in 0..240 {
        sim.step();
    }
    let hooks = sim.world.resource::<CrowdDrawHooks>().0.clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: None,
        forward: None,
    };
    let mut out = Vec::new();
    for hook in hooks {
        hook(&sim.world, &ctx, &mut out);
    }
    let copies: Vec<_> = out.iter().flat_map(|c| c.copies.iter()).collect();
    assert_eq!(copies.len(), 2000);
    let rows = sim.world.resource::<CrowdWorld>().rows(CROWD).unwrap_or_default();
    let mut walking = 0;
    for c in &copies {
        let p = [c.position.x, c.position.y, c.position.z];
        let n = norm(p) as f32;
        let up = [c.up.x, c.up.y, c.up.z];
        let un = norm(up) as f32;
        let tilt = (p[0] * up[0] + p[1] * up[1] + p[2] * up[2]) / (n * un);
        assert!(tilt > 0.99999, "copy at {p:?} stands on {up:?}");
        // 40 degrees from the pole: far from world +Y.
        assert!(up[1] / un < 0.85, "{up:?}");
        // Its yaw turns the model's +Z onto the row's velocity in the tangent plane.
        let Some(row) = rows.iter().find(|r| {
            (r.pos[0] - p[0]).abs() < 1e-3 && (r.pos[1] - p[1]).abs() < 1e-3 && (r.pos[2] - p[2]).abs() < 1e-3
        }) else {
            continue;
        };
        let v = row.vel;
        let along = |a: [f32; 3]| v[0] * a[0] + v[1] * a[1] + v[2] * a[2];
        let [fx, fz] = up_frame(c.up);
        let (sx, sz) = (along(fx), along(fz));
        if (sx * sx + sz * sz).sqrt() > 0.1 {
            walking += 1;
            let yaw = c.yaw_degrees.to_radians();
            let facing = [
                fx[0] * yaw.sin() + fz[0] * yaw.cos(),
                fx[1] * yaw.sin() + fz[1] * yaw.cos(),
                fx[2] * yaw.sin() + fz[2] * yaw.cos(),
            ];
            let cos = along(facing) / (sx * sx + sz * sz).sqrt();
            assert!(cos > 0.999, "copy at {p:?} faces {facing:?}, walks {v:?}");
        }
    }
    assert!(walking > 1000, "{walking} copies walking");
}

/// Puts the stream anchor at tick `t` of a tour round a great circle tilted off every axis
/// (package TLS-17), at 120 m/s so tiles stream in ahead and out behind every few ticks.
fn tour(sim: &mut Sim, t: u64) {
    let a = t as f64 / 60.0 * 120.0 / 1348.8;
    let (s, c) = a.sin_cos();
    let p = [1348.8 * s * 0.48, 1348.8 * c, 1348.8 * s * 0.877].map(|v| v as f32);
    let mut q = sim
        .world
        .query::<(&engine_core::scene::SceneId, &mut engine_core::builtin::Position)>();
    for (id, mut pos) in q.iter_mut(&mut sim.world) {
        if id.0 == 2 {
            pos.x = p[0];
            pos.y = p[1];
            pos.z = p[2];
        }
    }
}

/// A world restored from a snapshot while tiles stream round a moving anchor runs on as the
/// world it was copied from (TLS-17): the tiles a restore loads back are not news to the
/// ground's readers, and a restored navigation surface follows the ground changes after it.
#[test]
fn a_restore_while_tiles_stream_runs_on_like_the_original() {
    let mut a = load(1);
    for t in 0..240 {
        tour(&mut a, t);
        a.step();
    }
    let snap = a.save_state();
    let mut b = load(1);
    b.restore(&snap).unwrap();
    for t in 240..360 {
        tour(&mut a, t);
        a.step();
        tour(&mut b, t);
        b.step();
    }
    let (sa, sb) = (a.save_state(), b.save_state());
    assert!(
        sa.modules["nav"] == sb.modules["nav"],
        "navigation parted after the restore"
    );
    assert!(
        sa.modules["crowd"] == sb.modules["crowd"],
        "the crowd's fields parted after the restore"
    );
    assert_eq!(a.state_hash(), b.state_hash());
}
