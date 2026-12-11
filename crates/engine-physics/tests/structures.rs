//! Structures built in stages that break into pieces (PHY-16, decisions 0626 and 0627): the
//! example house goes up through four stages with its collider following; a blow at its base
//! frees the pieces it reaches and, by the support rule, the wall courses above them; the
//! result is the same on two runs and after a save made mid-fall; the caps remove pieces with
//! events; bad files are reported with their codes.

use engine_core::module::{EventLog, RayFilter};
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_core::wind::{Blast, BlastFalloff, Blasts};
use engine_core::{Module, Sim};
use engine_physics::{PhysicsModule, StructurePiece, StructureRequest, StructureRequests, StructureState};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn v3(x: f32, y: f32, z: f32) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

fn at(p: [f32; 3]) -> Value {
    json!({ "translation": v3(p[0], p[1], p[2]), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": v3(1.0, 1.0, 1.0) })
}

fn house(id: u64, p: [f32; 3], stage: u32) -> Value {
    json!({ "id": id, "components": { "Transform": at(p),
        "Structure": { "pieces": "assets/house.structure.json", "stage": stage, "support": true } } })
}

fn ground() -> Value {
    json!({ "id": 1, "components": { "Transform": at([0.0, -0.5, 0.0]),
        "Collider": { "shape": { "Cuboid": { "half_extents": v3(200.0, 0.5, 200.0) } },
            "friction": 0.8, "restitution": 0, "density": 1, "sensor": false } } })
}

fn sim_with(entities: Vec<Value>, resources: Value) -> Sim {
    let mut r = json!({ "PhysicsSettings": { "mode": "Dim3", "gravity": v3(0.0, -9.81, 0.0) } });
    if let (Some(r), Some(extra)) = (r.as_object_mut(), resources.as_object()) {
        for (k, v) in extra {
            r.insert(k.clone(), v.clone());
        }
    }
    let text = json!({ "format": "marionette.scene", "version": 1, "resources": r, "entities": entities })
        .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(&text, None, 1, modules, examples()).unwrap()
}

fn sim(stage: u32) -> Sim {
    sim_with(vec![ground(), house(2, [0.0, 0.0, 0.0], stage)], json!({}))
}

/// The height of the first thing a ray straight down from 20 m meets at (x, z).
fn top(s: &Sim, x: f32, z: f32) -> Option<(u64, f32)> {
    engine_physics::raycast(
        &s.world,
        [x, 20.0, z],
        [0.0, -1.0, 0.0],
        40.0,
        RayFilter::default(),
    )
    .map(|h| (h.entity, h.point[1]))
}

fn state(s: &mut Sim, id: u64) -> StructureState {
    let mut q = s.world.query::<(&SceneId, &StructureState)>();
    q.iter(&s.world).find(|(i, _)| i.0 == id).unwrap().1.clone()
}

fn set_stage(s: &mut Sim, id: u64, stage: u32) {
    let mut q = s.world.query::<(&SceneId, &mut engine_physics::Structure)>();
    for (i, mut st) in q.iter_mut(&mut s.world) {
        if i.0 == id {
            st.stage = stage;
        }
    }
}

fn ask(s: &mut Sim, r: StructureRequest) {
    s.world
        .get_resource_or_insert_with(StructureRequests::default)
        .list
        .push(r);
}

fn events(s: &Sim, kind: &str) -> Vec<Value> {
    s.world
        .resource::<EventLog>()
        .events
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| json!({ "entity": e.entity, "other": e.other, "detail": e.detail }))
        .collect()
}

/// Freed bodies: (scene id, piece name index, height).
fn freed(s: &mut Sim) -> Vec<(u64, u32, f32)> {
    let mut q = s.world.query::<(&SceneId, &StructurePiece, &Transform)>();
    let mut v: Vec<_> = q
        .iter(&s.world)
        .map(|(i, p, t)| (i.0, p.piece, t.translation.y))
        .collect();
    v.sort_by_key(|x| x.0);
    v
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn the_house_goes_up_in_four_stages_and_its_collider_follows() {
    let mut s = sim(0);
    // The foundation stands from the first tick (its body was built when the scene loaded).
    s.run(1);
    let (id, y) = top(&s, 0.0, -2.35).unwrap();
    assert_eq!(id, 2);
    assert!(close(y, 0.3, 1e-3), "foundation top {y}");
    assert_eq!(state(&mut s, 2).standing, vec![0]);
    // Frame: posts and beams; the beam over the north wall is 3 m up.
    set_stage(&mut s, 2, 1);
    s.run(1);
    assert!(close(top(&s, 0.0, -2.35).unwrap().1, 3.0, 1e-3));
    assert_eq!(state(&mut s, 2).standing.len(), 7);
    assert_eq!(events(&s, "structure_piece_added").len(), 6);
    // Walls: a ray between the posts along the east wall meets its top course at 2.7 m.
    assert!(close(top(&s, 2.85, 0.0).unwrap().1, 0.3, 1e-3));
    set_stage(&mut s, 2, 2);
    s.run(1);
    assert!(close(top(&s, 2.85, 0.0).unwrap().1, 2.7, 1e-3));
    // Roof: half a metre from the ridge the roof is above 4 m.
    set_stage(&mut s, 2, 3);
    s.run(1);
    let ridge = top(&s, 0.0, 0.5).unwrap().1;
    assert!(ridge > 4.0 && ridge < 4.5, "roof at {ridge}");
    assert_eq!(state(&mut s, 2).standing.len(), 21);
    // Back to the frame: walls and roof go, as removals, not as falling pieces.
    set_stage(&mut s, 2, 1);
    s.run(1);
    assert_eq!(state(&mut s, 2).standing.len(), 7);
    assert_eq!(events(&s, "structure_piece_removed").len(), 14);
    assert!(freed(&mut s).is_empty());
    // A standing house adds one fixed body, however many pieces stand.
    assert_eq!(engine_physics::body_count(&s.world), 2);
}

fn blow_at_the_corner(s: &mut Sim) {
    ask(
        s,
        StructureRequest {
            structure: 2,
            at: Vec3::new(-2.85, 0.5, 2.35),
            radius: 0.6,
            strength: 10.0,
            ..Default::default()
        },
    );
}

#[test]
fn a_blow_at_the_base_frees_what_it_reaches_and_what_rested_on_it() {
    let mut s = sim(3);
    blow_at_the_corner(&mut s);
    s.run(1);
    let why: Vec<(String, String)> = events(&s, "structure_piece_freed")
        .iter()
        .map(|e| {
            (
                e["detail"]["name"].as_str().unwrap().to_string(),
                e["detail"]["why"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let pairs: Vec<(&str, &str)> = why.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(
        pairs,
        vec![
            ("PostSW", "break"),
            ("WallS1", "break"),
            ("WallW1", "break"),
            ("WallS2", "support"),
            ("WallW2", "support"),
            ("WallS3", "support"),
            ("WallW3", "support"),
        ]
    );
    // The beam over the south wall still rests on the other post; the roof on the beam.
    let st = state(&mut s, 2);
    assert_eq!(st.standing.len(), 14);
    assert_eq!(st.freed, 7);
    assert!(events(&s, "structure_fallen").is_empty());
    let start = freed(&mut s);
    assert_eq!(start.len(), 7);
    // Freed pieces are bodies of their own: a blast from inside the house throws them out,
    // and they come to rest on the ground, not through it.
    s.world.insert_resource(Blasts {
        list: vec![Blast {
            at: Vec3::new(-1.5, 1.5, 1.5),
            radius: 4.0,
            impulse: 1500.0,
            falloff: BlastFalloff::Flat,
            lift: 0.0,
        }],
    });
    s.run(240);
    let end = freed(&mut s);
    let moved = start
        .iter()
        .zip(&end)
        .filter(|(a, b)| (a.2 - b.2).abs() > 0.3)
        .count();
    assert!(moved >= 3, "{start:?} -> {end:?}");
    assert!(end.iter().all(|(.., y)| *y > -0.1), "{end:?}");
}

#[test]
fn a_fall_hashes_the_same_on_two_runs_and_after_a_save_made_mid_fall() {
    let run = |save_at: Option<u64>| {
        let mut s = sim(3);
        blow_at_the_corner(&mut s);
        match save_at {
            None => s.run(120),
            Some(k) => {
                s.run(k);
                let snap = s.save_state();
                let mut b = sim(0);
                b.restore(&snap).unwrap();
                b.run(120 - k);
                return b.state_hash();
            }
        }
        s.state_hash()
    };
    let a = run(None);
    assert_eq!(a, run(None));
    assert_eq!(a, run(Some(20)));
}

#[test]
fn breaking_everything_fells_the_house() {
    let mut s = sim(3);
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            free: vec!["Foundation".into()],
            ..Default::default()
        },
    );
    s.run(1);
    assert_eq!(state(&mut s, 2).standing, Vec::<u32>::new());
    assert_eq!(events(&s, "structure_fallen").len(), 1);
    assert_eq!(freed(&mut s).len(), 21);
    // No standing piece: no structure body, 21 piece bodies and the ground.
    assert_eq!(engine_physics::body_count(&s.world), 22);
}

#[test]
fn the_caps_remove_pieces_with_events() {
    let limits = json!({ "StructureLimits": { "freed_per_tick": 2, "freed_max": 3 } });
    let mut s = sim_with(vec![ground(), house(2, [0.0, 0.0, 0.0], 3)], limits);
    let names = |n: &[&str]| n.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            free: names(&["RoofN", "RoofS", "BeamN"]),
            ..Default::default()
        },
    );
    s.run(1);
    // Two become bodies; the third (in piece order: BeamN is first) is removed.
    let f = freed(&mut s);
    assert_eq!(f.iter().map(|x| x.1).collect::<Vec<_>>(), vec![19, 20]);
    let removed = events(&s, "structure_piece_removed");
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0]["detail"]["name"], "BeamN");
    assert_eq!(removed[0]["detail"]["why"], "cap_tick");
    // Two more freed: four alive is past three, so the oldest (RoofN's body) goes.
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            free: names(&["WallN3", "WallS3"]),
            ..Default::default()
        },
    );
    s.run(1);
    let f = freed(&mut s);
    assert_eq!(f.iter().map(|x| x.1).collect::<Vec<_>>(), vec![20, 15, 16]);
    let removed = events(&s, "structure_piece_removed");
    assert_eq!(removed.last().unwrap()["detail"]["why"], "cap_all");
    assert_eq!(removed.last().unwrap()["detail"]["name"], "RoofN");
}

#[test]
fn requests_put_up_and_take_away_single_pieces() {
    let mut s = sim(1);
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            add: vec!["WallN1".into(), "WallN2".into()],
            remove: vec!["BeamS".into()],
            ..Default::default()
        },
    );
    s.run(1);
    let st = state(&mut s, 2);
    assert_eq!(st.standing, vec![0, 1, 2, 3, 4, 5, 7, 11]);
    // A name the file does not have is an event, not a crash.
    ask(
        &mut s,
        StructureRequest {
            structure: 2,
            add: vec!["Chimney".into()],
            ..Default::default()
        },
    );
    s.run(1);
    assert_eq!(events(&s, "structure_error").len(), 1);
}

#[test]
fn a_bad_structure_file_is_reported_with_its_code() {
    let text = |file: &str| {
        json!({ "format": "marionette.scene", "version": 1,
            "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": v3(0.0, -9.81, 0.0) } },
            "entities": [{ "id": 2, "components": { "Transform": at([0.0; 3]),
                "Structure": { "pieces": file, "stage": 0, "support": true } } }] })
        .to_string()
    };
    let dir = std::env::temp_dir().join(format!("structures-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(examples().join("assets/house.glb"), dir.join("house.glb")).unwrap();
    let bad = [
        ("missing.structure.json", None, "cannot read"),
        (
            "node.structure.json",
            Some(
                r#"{"model":"house.glb","stages":["a"],"pieces":[{"name":"Nope","stage":0,"material":"m","mass":1}]}"#,
            ),
            "no node `Nope`",
        ),
        (
            "rest.structure.json",
            Some(
                r#"{"model":"house.glb","stages":["a"],"pieces":[{"name":"PostNW","stage":0,"material":"m","mass":1,"rests_on":["Floor"]}]}"#,
            ),
            "not listed",
        ),
        (
            "stage.structure.json",
            Some(
                r#"{"model":"house.glb","stages":["a"],"pieces":[{"name":"PostNW","stage":3,"material":"m","mass":1}]}"#,
            ),
            "stage 3",
        ),
    ];
    for (file, body, says) in bad {
        if let Some(b) = body {
            std::fs::write(dir.join(file), b).unwrap();
        }
        let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
        // The scene still loads (a live edit could not refuse the file either); one event says why.
        let mut s = Sim::with_modules(&text(file), None, 1, modules, dir.clone()).unwrap();
        s.run(2);
        let e = events(&s, "structure_error");
        assert_eq!(e.len(), 1, "{file}: {e:?}");
        assert_eq!(e[0]["entity"], 2, "{file}");
        assert_eq!(e[0]["detail"]["code"], "structure.file", "{file}");
        let m = e[0]["detail"]["message"].as_str().unwrap();
        assert!(m.contains(says), "{file}: {m}");
        assert!(m.contains(file), "{file}: {m}");
        assert!(
            s.world.query::<&StructureState>().iter(&s.world).next().is_none(),
            "{file}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_thousand_standing_houses_stay_one_fixed_body_each() {
    let mut e = vec![ground()];
    for k in 0..1000u64 {
        let (x, z) = ((k % 40) as f32 * 10.0 - 200.0, (k / 40) as f32 * 10.0 - 125.0);
        e.push(house(10 + k, [x, 0.0, z], 3));
    }
    let mut s = sim_with(e, json!({}));
    assert_eq!(engine_physics::body_count(&s.world), 1001);
    let h = s.content_hash();
    s.run(5);
    // Nothing changes while nothing is asked: no event, no state change but the tick.
    assert!(events(&s, "structure_piece_added").is_empty());
    assert_eq!(h, s.content_hash());
    assert_eq!(state(&mut s, 999).standing.len(), 21);
}

#[test]
fn a_house_switched_off_and_on_stands_again() {
    let mut s = sim(3);
    s.run(1);
    assert_eq!(engine_physics::body_count(&s.world), 2);
    let e = {
        let mut q = s.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
        q.iter(&s.world).find(|(_, i)| i.0 == 2).unwrap().0
    };
    s.world.entity_mut(e).insert(engine_core::active::Inactive);
    s.run(2);
    assert_eq!(engine_physics::body_count(&s.world), 1);
    assert!(top(&s, 0.0, -2.35).is_some_and(|h| h.0 == 1));
    s.world.entity_mut(e).remove::<engine_core::active::Inactive>();
    s.run(2);
    assert_eq!(engine_physics::body_count(&s.world), 2);
    assert_eq!(top(&s, 0.0, -2.35).unwrap().0, 2);
}

#[test]
fn freed_pieces_in_a_saved_scene_get_their_bodies_when_it_loads() {
    let mut s = sim(3);
    blow_at_the_corner(&mut s);
    s.run(30);
    let text = s.snapshot().to_text();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    let b = Sim::with_modules(&text, None, 1, modules, examples()).unwrap();
    // The ground, the house and its seven loose pieces, before any tick.
    assert_eq!(engine_physics::body_count(&b.world), 9);
}
