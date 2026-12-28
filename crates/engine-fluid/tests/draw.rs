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
    pool_with(fill, "")
}

/// [`pool`] with more components on the field (`extra` starts with a comma).
fn pool_with(fill: f32, extra: &str) -> Sim {
    let text = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
        {"id":1,"components":{"FluidField":{"types":"","cells":{"x":64,"z":64},"cell_mm":500,"layers":1,
        "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":1,"chunks":[]},
        "FluidSurface":{"roughness":0.1,"waves":0.3,"fade_m":1.0,"min_depth_mm":2,"chunks_per_tick":32}EXTRA}}]}"#
        .replace("EXTRA", extra);
    let mut s = Sim::with_modules(&text, Some("test.scene.json"), 1, modules(), examples()).unwrap();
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

/// Cubic centimetres that raise the pool's 32 x 32 m by `mm` millimetres.
fn pool_mm(mm: f64) -> u64 {
    (mm * 32.0 * 32.0 * 1000.0) as u64
}

#[test]
fn a_held_surface_waits_until_its_water_moves_past_the_hold_then_draws_it_where_it_is() {
    let hold = r#","FluidSurfaceHold":{"mm":2.0}"#;
    let mut s = pool_with(1.0, hold);
    s.step();
    s.step();
    let name = "fluid/1/c0/0";
    let top = |s: &Sim| s.world.resource::<GameMeshes>().get(name).unwrap().positions[0][1];
    let drawn = top(&s);
    // Half a millimetre a tick: held until the water stands more than 2 mm from where it
    // was drawn. Compared with the drawn height, not the last step, so drift adds up.
    let mut built_at = Vec::new();
    for tick in 1..=6 {
        add(&mut s.world, None, "water", Region::All, pool_mm(0.5)).unwrap();
        s.step();
        if surface_stats(&s.world).0 > 0 {
            built_at.push(tick);
        }
    }
    assert_eq!(built_at.first(), Some(&5), "rebuilt on ticks {built_at:?}");
    assert!(
        (top(&s) - drawn - 0.0025).abs() < 0.0003,
        "{} then {}",
        drawn,
        top(&s)
    );
    // Without the hold every change is rebuilt.
    let mut s = pool(1.0);
    s.step();
    s.step();
    for _ in 0..3 {
        add(&mut s.world, None, "water", Region::All, pool_mm(0.5)).unwrap();
        s.step();
        assert!(surface_stats(&s.world).0 > 0);
    }
}

#[test]
fn a_held_surface_rebuilds_when_a_cell_turns_wet_and_its_seams_stay_within_the_hold() {
    let hold = r#","FluidSurfaceHold":{"mm":2.0}"#;
    let mut s = pool_with(0.0, hold);
    // A small puddle in one chunk: its first water is drawn at once.
    add(
        &mut s.world,
        None,
        "water",
        Region::Circle {
            x: 4.0,
            z: 4.0,
            r: 2.0,
        },
        200_000,
    )
    .unwrap();
    s.step();
    assert!(surface_stats(&s.world).0 > 0);
    let shape = |s: &Sim| {
        s.world
            .resource::<GameMeshes>()
            .get("fluid/1/c0/0")
            .map(|m| m.indices.len())
    };
    // As it spreads the drawn cells change, so it is rebuilt even while heights move little.
    let first = shape(&s);
    for _ in 0..40 {
        s.step();
    }
    assert_ne!(shape(&s), first, "the spreading puddle was never redrawn");
    // Water flowing across all four chunks: where two chunks meet, their shared corners
    // are never more than the hold apart, built or held.
    let mut s = pool_with(0.3, hold);
    for tick in 0..200 {
        if tick % 10 == 0 {
            add(
                &mut s.world,
                None,
                "water",
                Region::Circle {
                    x: 14.0,
                    z: 6.0,
                    r: 1.5,
                },
                pool_mm(3.0),
            )
            .unwrap();
        }
        s.step();
        let meshes = s.world.resource::<GameMeshes>();
        let mut at: std::collections::BTreeMap<(i64, i64), Vec<f32>> = Default::default();
        for c in 0..4 {
            let Some(m) = meshes.get(&format!("fluid/1/c{c}/0")) else {
                continue;
            };
            let mut mine: std::collections::BTreeMap<(i64, i64), f32> = Default::default();
            // Positions are the chunk's own: chunks are 16 m, two a side.
            let (ox, oz) = ((c % 2) as f32 * 16.0, (c / 2) as f32 * 16.0);
            for p in &m.positions {
                let k = (
                    ((p[0] + ox) * 100.0).round() as i64,
                    ((p[2] + oz) * 100.0).round() as i64,
                );
                let y = mine.entry(k).or_insert(p[1]);
                *y = y.max(p[1]);
            }
            for (k, y) in mine {
                at.entry(k).or_default().push(y);
            }
        }
        for (k, ys) in at.iter().filter(|(_, ys)| ys.len() > 1) {
            let (lo, hi) = ys
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), &y| (a.min(y), b.max(y)));
            assert!(hi - lo <= 0.0021, "tick {tick}: corner {k:?} drawn at {ys:?}");
        }
    }
}

/// Decision 0871: an edge fade draws the surface with the fading shader and its length, and
/// stores that shader only once a field fades; a surface without it keeps the plain one.
#[test]
fn an_edge_fade_draws_with_the_fading_shader_and_stores_it_only_when_used() {
    let stored = |s: &Sim| {
        s.world
            .get_resource::<engine_core::shader::GameShaders>()
            .and_then(|g| g.get(engine_fluid::draw::SHADER_EDGE).cloned())
    };
    let mut plain = pool(1.0);
    plain.step();
    assert!(stored(&plain).is_none(), "no field fades: not stored");
    let mut s = pool_with(1.0, r#","FluidSurfaceEdge":{"fade_m":0.75,"depth_tint":false}"#);
    s.step();
    let near = draws(&s, Some([8.0, 2.0, 8.0]));
    assert_eq!(near.len(), 4);
    assert!(near.iter().all(|d| {
        d.shader
            .as_ref()
            .is_some_and(|m| m.shader == engine_fluid::draw::SHADER_EDGE && m.params.get(2) == Some(&0.75))
    }));
    // The per-pixel tint is off by default; on, the shader gets its flag and the depth fade.
    let mut t = pool_with(1.0, r#","FluidSurfaceEdge":{"fade_m":0.75,"depth_tint":true}"#);
    t.step();
    let tinted = draws(&t, Some([8.0, 2.0, 8.0]));
    assert!(tinted.iter().all(|d| {
        d.shader
            .as_ref()
            .is_some_and(|m| m.params[2..] == [0.75, 1.0, 1.0])
    }));
    assert!(
        near.iter()
            .all(|d| d.shader.as_ref().is_some_and(|m| m.params[3] == 0.0))
    );
    let src = stored(&s).expect("stored once a field fades");
    assert!(src.starts_with("// @scene_depth") && src.contains("scene_gap(i.world_pos)"));
    assert!(engine_core::shader::ShaderOptions::parse(&src).is_ok_and(|o| o.scene_depth));
}

/// Decision 0985: a glowing type gives the shader its light and marks its corners in the upper
/// half of the alpha; water beside it keeps to the lower half; a field without one draws as
/// before, down to its parameters.
#[test]
fn a_glowing_type_marks_its_corners_and_tells_the_shader_its_light() {
    let dir = std::env::temp_dir().join(format!("fluid-glow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let types = r#"{"format":1,"types":[{"name":"water","density":1000,"color":[0,0,1,1]},
        {"name":"lava","density":2600,"color":[1,0.1,0,1],"glow":3}]}"#;
    std::fs::write(dir.join("hot.fluids.json"), types).unwrap();
    let scene = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
        {"id":1,"components":{"FluidField":{"types":"hot.fluids.json","cells":{"x":64,"z":64},"cell_mm":500,"layers":2,
        "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":1,"chunks":[]},
        "FluidSurface":{"roughness":0.1,"waves":0.3,"fade_m":1.0,"min_depth_mm":2,"chunks_per_tick":32}}}]}"#;
    let mut s = Sim::with_modules(scene, Some("test.scene.json"), 1, modules(), dir.clone()).unwrap();
    // The last is a film of about a millimetre: it does not hide the lava it lies on.
    for (kind, x, cm3) in [
        ("water", 6.0, 20_000_000),
        ("lava", 26.0, 20_000_000),
        ("water", 26.0, 30_000),
    ] {
        let at = Region::Circle { x, z: 6.0, r: 3.0 };
        add(&mut s.world, Some(1), kind, at, cm3).unwrap();
    }
    s.step();
    std::fs::remove_dir_all(&dir).unwrap();
    let near = draws(&s, Some([16.0, 9.0, 8.0]));
    assert!(!near.is_empty());
    assert!(near.iter().all(|d| {
        d.shader
            .as_ref()
            .is_some_and(|m| m.params.len() == 6 && m.params[5] == 3.0)
    }));
    let meshes = s.world.resource::<GameMeshes>();
    let top = |c: usize| {
        let m = meshes.get(&format!("fluid/1/c{c}/0")).expect("a drawn chunk");
        m.colors.iter().fold(0.0f32, |a, c| a.max(c[3]))
    };
    assert!(top(0) <= 0.5, "water stays below the glowing half: {}", top(0));
    assert_eq!(top(1), 1.0, "lava carries its whole share");
    let mut plain = pool(1.0);
    plain.step();
    let d = draws(&plain, Some([8.0, 2.0, 8.0]));
    assert!(
        d.iter()
            .all(|d| d.shader.as_ref().is_some_and(|m| m.params.len() == 2))
    );
}

/// Decision 0894: a resting field is still drawn, and an edit while it rests is drawn.
#[test]
fn a_resting_field_is_still_drawn_and_an_edit_redraws_it() {
    let mut s = pool_with(0.2, r#","FluidRest":{}"#);
    for _ in 0..5 {
        s.step();
    }
    assert!(!fluid_meshes(&s).is_empty());
    assert!(!draws(&s, None).is_empty());
    for _ in 0..30 {
        s.step();
    }
    add(
        &mut s.world,
        None,
        "water",
        Region::Circle {
            x: 8.0,
            z: 8.0,
            r: 2.0,
        },
        2_000_000,
    )
    .unwrap();
    s.step();
    assert!(surface_stats(&s.world).0 > 0, "the edited chunk was built again");
}
