//! Drawing fluid fields (decision 0439, package WLD-10): only fields with `FluidSurface`
//! build meshes and drawing never changes the state; a dry field draws nothing; a changed
//! chunk is rebuilt with easing once and then settles; the hook picks levels by distance;
//! the example's vertex upload stays under 1 MB a tick.

use engine_core::Sim;
use engine_core::mesh::GameMeshes;
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks};
use engine_fluid::{Region, add, surface_stats};
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ])
}

fn examples() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
}

/// The surfaces example without its terrain (this crate has no terrain module), and without
/// `FluidSurface` unless `surface`.
fn example(surface: bool) -> Sim {
    let text = std::fs::read_to_string(examples().join("fluid-surfaces.scene.json")).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let ents = v["entities"].as_array_mut().unwrap();
    ents.retain(|e| e["components"].get("Terrain").is_none());
    if !surface {
        for e in ents.iter_mut() {
            e["components"].as_object_mut().unwrap().remove("FluidSurface");
        }
    }
    Sim::with_modules(
        &v.to_string(),
        Some("fluid-surfaces.scene.json"),
        1,
        modules(),
        examples(),
    )
    .unwrap()
}

/// A flat 64 x 64 field of 0.5 m cells with a surface, and `fill` metres of water.
fn pool(fill: f32) -> Sim {
    let text = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
        {"id":1,"components":{"FluidField":{"types":"","cells":{"x":64,"z":64},"cell_mm":500,"layers":1,
        "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":1,"chunks":[]},
        "FluidSurface":{"roughness":0.1,"waves":0.3,"fade_m":1.0,"min_depth_mm":2,"chunks_per_tick":32}}}]}"#;
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules(), examples()).unwrap();
    if fill > 0.0 {
        let m3 = f64::from(fill) * 32.0 * 32.0;
        add(&mut s.world, None, "water", Region::All, (m3 * 1e6) as u64).unwrap();
    }
    s
}

fn fluid_meshes(s: &Sim) -> Vec<String> {
    s.world
        .get_resource::<GameMeshes>()
        .map(|m| {
            m.names()
                .filter(|n| n.starts_with("fluid/"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn draws(s: &Sim, eye: Option<[f32; 3]>) -> Vec<BulkDraw> {
    let hooks = s.world.resource::<BulkDrawHooks>().clone();
    let ctx = BulkDrawContext {
        alpha: 0.25,
        eye,
        forward: None,
    };
    let mut out = Vec::new();
    for h in &hooks.0 {
        h(&s.world, &ctx, &mut out);
    }
    out
}

#[test]
fn only_a_surface_builds_meshes_and_drawing_never_changes_the_state() {
    let (mut a, mut b) = (example(true), example(false));
    for _ in 0..300 {
        a.step();
        b.step();
    }
    assert!(!fluid_meshes(&a).is_empty());
    assert!(fluid_meshes(&b).is_empty());
    assert!(draws(&b, None).is_empty());
    assert_eq!(surface_stats(&b.world), (0, 0));
    // The component itself is scene data; the meshes are not: the fields hash alike.
    let strip = |s: &mut Sim| {
        let mut v: serde_json::Value = serde_json::from_str(&s.snapshot().to_text()).unwrap();
        for e in v["entities"].as_array_mut().unwrap() {
            e["components"].as_object_mut().unwrap().remove("FluidSurface");
        }
        v.to_string()
    };
    assert_eq!(strip(&mut a), strip(&mut b));
}

#[test]
fn a_dry_field_draws_nothing() {
    let mut s = pool(0.0);
    for _ in 0..10 {
        s.step();
    }
    assert!(fluid_meshes(&s).is_empty());
    assert!(draws(&s, Some([0.0, 10.0, 0.0])).is_empty());
}

#[test]
fn a_changed_chunk_is_eased_once_then_settles_and_still_water_builds_nothing() {
    // Water added evenly over a flat pool stays level: no flow, only the change itself.
    let mut s = pool(1.0);
    s.step();
    s.step();
    assert_eq!(surface_stats(&s.world).0, 0, "still water rebuilt meshes");
    add(&mut s.world, None, "water", Region::All, 32 * 32 * 100_000).unwrap();
    s.step();
    let name = "fluid/1/c0/0";
    let mesh = |s: &Sim| s.world.resource::<GameMeshes>().get(name).unwrap().clone();
    let eased = mesh(&s);
    // The normal's Y holds how far the vertex rose (negative: it was lower before).
    assert!(
        eased.normals.iter().all(|n| (n[1] + 0.1).abs() < 0.002),
        "{:?}",
        eased.normals[0]
    );
    assert!(
        (eased.positions[0][1] - 1.1).abs() < 0.002,
        "{:?}",
        eased.positions[0]
    );
    // The hook eases it by the frame's place between ticks on the tick it was built ...
    let value = |s: &Sim| {
        draws(s, Some([8.0, 2.0, 8.0]))
            .into_iter()
            .find(|d| d.asset == format!("mesh:{name}"))
            .map(|d| d.values[0][0])
    };
    assert_eq!(value(&s), Some(0.25));
    // ... and from the tick after shows it where it ended, with no second build.
    s.step();
    assert_eq!(surface_stats(&s.world).0, 0, "a settled mesh was built again");
    assert_eq!(value(&s), Some(1.0));
    s.step();
    assert_eq!(surface_stats(&s.world).0, 0);
    assert_eq!(value(&s), Some(1.0));
    // The vertex colour's alpha grows with depth: 1.1 m of water is mostly opaque.
    assert!(mesh(&s).colors.iter().all(|c| c[3] > 0.5));
}

#[test]
fn a_chunk_that_changes_again_before_it_settles_eases_on_from_its_last_mesh() {
    let mut s = pool(1.0);
    s.step();
    s.step();
    let name = "fluid/1/c0/0";
    let mesh = |s: &Sim| s.world.resource::<GameMeshes>().get(name).unwrap().clone();
    let value = |s: &Sim| {
        draws(s, Some([8.0, 2.0, 8.0]))
            .into_iter()
            .find(|d| d.asset == format!("mesh:{name}"))
            .map(|d| d.values[0][0])
    };
    // Raised 0.1 m on three ticks running: each mesh starts where the one before ended
    // (it eases by the whole 0.1 m from the last mesh's heights) and is eased on its tick.
    for (k, top) in [1.1f32, 1.2, 1.3].into_iter().enumerate() {
        add(&mut s.world, None, "water", Region::All, 32 * 32 * 100_000).unwrap();
        s.step();
        let m = mesh(&s);
        assert!(
            (m.positions[0][1] - top).abs() < 0.002,
            "rise {k}: {:?}",
            m.positions[0]
        );
        assert!(
            m.normals.iter().all(|n| (n[1] + 0.1).abs() < 0.002),
            "rise {k}: {:?}",
            m.normals[0]
        );
        assert_eq!(value(&s), Some(0.25), "rise {k}");
    }
    // Where a frame starts on each tick is where the frame before it ended up.
    s.step();
    assert_eq!(value(&s), Some(1.0));
    assert_eq!(surface_stats(&s.world).0, 0);
}

#[test]
fn the_hook_draws_far_chunks_coarser_and_passes_the_frame_place() {
    let mut s = pool(1.0);
    s.step();
    let near = draws(&s, Some([8.0, 2.0, 8.0]));
    let far = draws(&s, Some([500.0, 2.0, 500.0]));
    assert_eq!(near.len(), 4, "four chunks of 32 cells");
    assert!(
        near.iter().all(|d| d.asset.ends_with("/0")),
        "{:?}",
        near[0].asset
    );
    assert!(far.iter().all(|d| d.asset.ends_with("/2")), "{:?}", far[0].asset);
    // Built on this tick but with nothing to ease from (the first mesh): shown where it is.
    assert!(near.iter().all(|d| d.values == vec![[1.0, 0.0, 0.0, 0.0]]));
    assert!(near.iter().all(|d| {
        d.shader
            .as_ref()
            .is_some_and(|m| m.shader == engine_fluid::draw::SHADER)
    }));
}

#[test]
fn the_example_uploads_under_a_megabyte_a_tick() {
    let mut s = example(true);
    let (mut most, mut sum, mut n) = (0usize, 0usize, 0usize);
    let ticks = if cfg!(debug_assertions) { 600 } else { 3000 };
    for _ in 0..ticks {
        s.step();
        let v = surface_stats(&s.world).1;
        most = most.max(v);
        sum += v;
        n += 1;
    }
    // 48 bytes a vertex (position, normal, uv as floats; colour as bytes, padded).
    let (peak, mean) = (most * 48, sum * 48 / n);
    println!("surface upload: peak {peak} bytes, mean {mean} bytes a tick over {ticks} ticks");
    assert!(peak < 1 << 20, "peak upload {peak} bytes");
}
