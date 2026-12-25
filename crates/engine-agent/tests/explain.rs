//! `observe_explain` (decision 0636) on planted faults: each scene plants one reason why an
//! entity is not visible, moving, colliding, audible, clickable or animating, and the answer
//! must name it as `cause`. Healthy twins answer yes. Every answer stays under 2 KB.

use engine_agent::Agent;
use serde_json::{Value, json};

fn t(x: f32, y: f32, z: f32) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": z }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn body(kind: &str) -> Value {
    json!({ "kind": kind, "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false })
}

fn collider(shape: Value) -> Value {
    json!({ "shape": shape, "friction": 0.5, "restitution": 0, "density": 1, "sensor": false })
}

fn cube(he: f32) -> Value {
    json!({ "Cuboid": { "half_extents": { "x": he, "y": he, "z": he } } })
}

fn node(x: f32, y: f32, w: f32, h: f32, layer: i32) -> Value {
    json!({ "anchor": "TopLeft", "offset": { "x": x, "y": y }, "size": { "x": w, "y": h }, "layer": layer })
}

/// Camera at (0, 2, 8) looking at the origin, a sun, a ground box, physics on; plus `extra`
/// entities (ids from 10) and `resources` merged over the defaults.
fn scene(extra: Value, resources: Value) -> String {
    let mut res = json!({
        "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } },
        "InputConfig": { "action_map": "game.actions.json" }
    });
    for (k, v) in resources.as_object().into_iter().flatten() {
        res[k] = v.clone();
    }
    let mut entities = vec![
        json!({ "id": 1, "name": "camera", "components": {
            "Transform": t(0.0, 2.0, 8.0),
            "LookAt": { "target": { "x": 0, "y": 0, "z": 0 }, "up": { "x": 0, "y": 1, "z": 0 } },
            "AudioListener": { "volume": 1 },
            "Camera": { "projection": { "Perspective": { "fov_y_degrees": 50, "near": 0.1, "far": 100 } },
                        "clear_color": { "r": 0.3, "g": 0.4, "b": 0.6, "a": 1 } } } }),
        json!({ "id": 2, "name": "sun", "components": {
            "DirectionalLight": { "color": { "r": 1, "g": 1, "b": 1, "a": 1 },
                                  "direction": { "x": -0.4, "y": -1, "z": -0.3 }, "illuminance": 1 } } }),
        json!({ "id": 3, "name": "ground", "components": {
            "Transform": t(0.0, -0.5, 0.0), "Collider": collider(json!({ "Cuboid": {
                "half_extents": { "x": 10, "y": 0.5, "z": 10 } } })) } }),
    ];
    entities.extend(extra.as_array().cloned().unwrap_or_default());
    json!({ "format": "marionette.scene", "version": 1, "resources": res, "entities": entities }).to_string()
}

struct Project {
    agent: Agent,
    n: usize,
    _dir: engine_host::TempDir,
}

impl Project {
    fn new() -> Self {
        let dir = engine_host::temp_dir("explain").unwrap();
        let root = dir.path().to_path_buf();
        std::fs::write(
            root.join("game.actions.json"),
            json!({ "format": "marionette.input-map", "version": 1, "actions": {
                "click": { "bindings": [{ "input": "key:Space", "scale": 1 }] } } })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            root.join("reads.ts"),
            "export function update(self: Entity): void {\n  if (engine.justPressed(\"go\")) engine.log(\"go\");\n}\n",
        )
        .unwrap();
        let knight =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/knight.glb");
        std::fs::copy(knight, root.join("knight.glb")).unwrap();
        Self {
            agent: Agent::new(root, false),
            n: 0,
            _dir: dir,
        }
    }

    /// Writes the scene, asks the question about entity 10 after `ticks`, returns the answer.
    fn ask(&mut self, text: String, question: &str, ticks: u64) -> Value {
        self.n += 1;
        let name = format!("s{}.scene.json", self.n);
        std::fs::write(self.agent.root().join(&name), text).unwrap();
        let out = self
            .agent
            .call(
                "observe_explain",
                json!({ "scene": name, "ticks": ticks, "id": 10, "question": question }),
            )
            .unwrap();
        let bytes = out.to_string().len();
        assert!(bytes < 2048, "{question}: answer is {bytes} bytes: {out}");
        out
    }
}

fn shown(extra: Value) -> Value {
    let mut c = json!({ "Transform": t(0.0, 0.5, 0.0), "Model": { "asset": "primitive:cube" },
        "Material": { "base_color": { "r": 0.8, "g": 0.8, "b": 0.8, "a": 1 }, "metallic": 0, "roughness": 0.8 } });
    for (k, v) in extra.as_object().into_iter().flatten() {
        c[k] = v.clone();
    }
    c
}

fn one(id: u64, components: Value) -> Value {
    json!([{ "id": id, "name": format!("e{id}"), "components": components }])
}

#[track_caller]
fn cause(out: &Value, want: &str) {
    assert_eq!(out["answer"], false, "{out}");
    assert_eq!(out["cause"], want, "{out}");
    assert!(out["fix"].as_str().is_some_and(|f| !f.is_empty()), "{out}");
}

#[track_caller]
fn yes(out: &Value) {
    assert_eq!(out["answer"], true, "{out}");
    assert!(out.get("cause").is_none(), "{out}");
}

#[test]
fn explain_names_the_planted_cause() {
    let mut p = Project::new();
    let none = json!({});

    // Visible: healthy, then hidden, switched off by a parent, behind the camera, a missing file.
    yes(&p.ask(scene(one(10, shown(none.clone())), none.clone()), "visible", 0));
    cause(
        &p.ask(
            scene(one(10, shown(json!({ "Hidden": {} }))), none.clone()),
            "visible",
            0,
        ),
        "not_hidden",
    );
    let parent = json!([
        { "id": 9, "name": "group", "components": { "Inactive": {}, "Transform": t(0.0, 0.0, 0.0) } },
        { "id": 10, "name": "box", "components": shown(json!({ "ChildOf": { "parent": 9,
            "translation": { "x": 0, "y": 0.5, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } } })) }
    ]);
    let out = p.ask(scene(parent, none.clone()), "visible", 0);
    cause(&out, "active");
    assert_eq!(out["facts"][0]["value"]["inactive_on"], 9, "{out}");
    cause(
        &p.ask(
            scene(
                one(10, shown(json!({ "Transform": t(0.0, 0.5, 30.0) }))),
                none.clone(),
            ),
            "visible",
            0,
        ),
        "in_view",
    );
    cause(
        &p.ask(
            scene(
                one(10, shown(json!({ "Model": { "asset": "rock.glb" } }))),
                none.clone(),
            ),
            "visible",
            0,
        ),
        "file_exists",
    );

    // Moving: a falling ball moves; a Fixed body and paused time do not.
    let ball = |kind: &str| {
        shown(json!({ "Transform": t(0.0, 4.0, 0.0), "RigidBody": body(kind),
                      "Collider": collider(json!({ "Ball": { "radius": 0.3 } })) }))
    };
    yes(&p.ask(scene(one(10, ball("Dynamic")), none.clone()), "moving", 10));
    cause(
        &p.ask(scene(one(10, ball("Fixed")), none.clone()), "moving", 10),
        "body_kind",
    );
    let paused = json!({ "TimeControl": { "paused": true, "scale": 1, "paused_ticks": 0 } });
    cause(
        &p.ask(scene(one(10, ball("Dynamic")), paused), "moving", 10),
        "time_runs",
    );

    // Colliding: the ball lands on the ground; on layers the ground never meets it falls through.
    yes(&p.ask(scene(one(10, ball("Dynamic")), none.clone()), "colliding", 90));
    let mut ghost = ball("Dynamic");
    ghost["CollisionLayers"] = json!({ "member": 2, "collides_with": 2 });
    cause(
        &p.ask(scene(one(10, ghost), none.clone()), "colliding", 90),
        "layers_meet",
    );
    let bare = shown(json!({ "Velocity": { "x": 0, "y": -1, "z": 0 } }));
    cause(
        &p.ask(scene(one(10, bare), none.clone()), "colliding", 30),
        "collider",
    );

    // Audible: volume 0; and no listener anywhere.
    let beep = |volume: f32| {
        json!({ "Transform": t(0.0, 0.5, 0.0), "AudioSource": { "sound": "missing-on-purpose.wav",
            "looping": false, "volume": volume, "trigger": "OnStart" } })
    };
    cause(
        &p.ask(scene(one(10, beep(1.0)), none.clone()), "audible", 2),
        "file_exists",
    );
    std::fs::write(p.agent.root().join("missing-on-purpose.wav"), b"").unwrap();
    cause(
        &p.ask(scene(one(10, beep(0.0)), none.clone()), "audible", 2),
        "volume",
    );
    let mut quiet = scene(one(10, beep(1.0)), none.clone());
    quiet = quiet.replace("\"AudioListener\":{\"volume\":1},", "");
    cause(&p.ask(quiet, "audible", 2), "listener");

    // Clickable: a button read by a script; covered by a higher button; of zero size.
    let button = |n: Value, action: &str| {
        json!({ "UiNode": n, "UiRect": { "color": { "r": 1, "g": 1, "b": 1, "a": 1 } },
        "UiButton": { "action": action } })
    };
    let reader = json!({ "id": 20, "name": "brain", "components": { "Script": { "path": "reads.ts" } } });
    let ok = json!([{ "id": 10, "name": "go", "components": button(node(10.0, 10.0, 200.0, 60.0, 0), "go") }, reader]);
    yes(&p.ask(scene(ok, none.clone()), "clickable", 0));
    let covered = json!([
        { "id": 10, "name": "go", "components": button(node(10.0, 10.0, 200.0, 60.0, 0), "go") },
        { "id": 11, "name": "lid", "components": button(node(0.0, 0.0, 400.0, 200.0, 5), "lid") },
        reader
    ]);
    let out = p.ask(scene(covered, none.clone()), "clickable", 0);
    cause(&out, "not_covered");
    assert_eq!(
        out["facts"].as_array().unwrap().last().unwrap()["value"]["by"],
        11,
        "{out}"
    );
    let flat = json!([{ "id": 10, "name": "go", "components": button(node(10.0, 10.0, 0.0, 60.0, 0), "go") }, reader]);
    cause(&p.ask(scene(flat, none.clone()), "clickable", 0), "node_size");

    // Animating: a walking knight animates; at speed 0 it does not, nor at weight 0 (the engine
    // drops a faded-out layer, so the cause is an empty layer list).
    let knight = |weight: f32, speed: f32| {
        json!({ "Transform": t(0.0, 0.0, 0.0), "Model": { "asset": "knight.glb" },
            "Animator": { "layers": [{ "clip": "Walking_A", "fade": 0, "looping": true, "speed": speed,
                                       "target_weight": weight, "time": 0, "weight": weight }] } })
    };
    yes(&p.ask(scene(one(10, knight(1.0, 1.0)), none.clone()), "animating", 10));
    cause(
        &p.ask(scene(one(10, knight(1.0, 0.0)), none.clone()), "animating", 10),
        "speed",
    );
    cause(
        &p.ask(scene(one(10, knight(0.0, 1.0)), none.clone()), "animating", 10),
        "layers",
    );
}

#[test]
fn explain_does_not_change_a_session() {
    let mut p = Project::new();
    std::fs::write(
        p.agent.root().join("s.scene.json"),
        scene(
            one(
                10,
                shown(
                    json!({ "Transform": t(0.0, 4.0, 0.0), "RigidBody": body("Dynamic"),
                "Collider": collider(cube(0.3)) }),
                ),
            ),
            json!({}),
        ),
    )
    .unwrap();
    let started = p
        .agent
        .call("session_start", json!({ "scene": "s.scene.json", "seed": 1 }))
        .unwrap();
    let id = started["session"].as_str().unwrap().to_string();
    p.agent
        .call("session_step", json!({ "session": id, "ticks": 20 }))
        .unwrap();
    let before = p
        .agent
        .call("session_step", json!({ "session": id, "ticks": 0 }))
        .unwrap();
    for q in [
        "visible",
        "moving",
        "colliding",
        "audible",
        "clickable",
        "animating",
    ] {
        p.agent
            .call(
                "observe_explain",
                json!({ "session": id, "id": 10, "question": q }),
            )
            .unwrap();
    }
    let after = p
        .agent
        .call("session_step", json!({ "session": id, "ticks": 0 }))
        .unwrap();
    assert_eq!(before["state_hash"], after["state_hash"]);
    assert_eq!(before["tick"], 20);
}

/// What the tool cannot read is not given as the cause: a button whose action is read only in
/// a file a script imports is "unknown", not "no script reads its action".
#[test]
fn a_fact_it_cannot_read_is_unknown_not_the_cause() {
    let mut p = Project::new();
    std::fs::write(
        p.agent.root().join("fire.ts"),
        "export function fired(): boolean {\n  return engine.justPressed(\"fire\");\n}\n",
    )
    .unwrap();
    std::fs::write(
        p.agent.root().join("split.ts"),
        "import { fired } from \"./fire\";\nexport function update(self: Entity): void {\n  if (fired()) engine.log(\"fire\");\n}\n",
    )
    .unwrap();
    let button = json!({ "UiNode": node(10.0, 10.0, 200.0, 60.0, 0),
        "UiRect": { "color": { "r": 1, "g": 1, "b": 1, "a": 1 } }, "UiButton": { "action": "fire" } });
    let split = json!({ "id": 20, "name": "brain", "components": { "Script": { "path": "split.ts" } } });
    let out = p.ask(
        scene(
            json!([{ "id": 10, "name": "fire", "components": button }, split]),
            json!({}),
        ),
        "clickable",
        0,
    );
    assert_eq!(out["answer"], false, "{out}");
    assert!(out.get("cause").is_none(), "{out}");
    let last = out["facts"].as_array().unwrap().last().unwrap();
    assert_eq!(last["fact"], "action_read", "{out}");
    assert!(last["value"]["unknown"].is_string(), "{out}");
}
