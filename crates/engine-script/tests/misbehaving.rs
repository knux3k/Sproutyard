//! Misbehaving scripts fail as data and never take the engine down (decision 0032).

use engine_core::module::{Modules, registry_with};
use engine_core::{Errors, Registry, Sim};
use engine_script::{ScriptModule, codes};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

fn modules() -> Modules {
    static M: OnceLock<Modules> = OnceLock::new();
    M.get_or_init(|| Arc::new(vec![Box::new(ScriptModule::new(registry))]))
        .clone()
}

fn registry() -> Registry {
    registry_with(&modules())
}

/// A fresh directory with `files` (name, text) in it.
fn dir(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-script-bad-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for (name, text) in files {
        std::fs::write(d.join(name), text).unwrap();
    }
    d
}

/// One scripted entity (id 1) with Position and Velocity, plus entity 2 named "target".
fn scene(script: &str) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{}},"entities":[
        {{"id":1,"name":"mover","components":{{"Position":{{"x":0,"y":0,"z":0}},"Velocity":{{"x":0,"y":0,"z":0}},"Script":{{"path":"{script}"}}}}}},
        {{"id":2,"name":"target","components":{{"Position":{{"x":10,"y":0,"z":0}}}}}}]}}"#
    )
}

fn load(d: &std::path::Path, script: &str, seed: u64) -> Result<Sim, Errors> {
    Sim::with_modules(
        &scene(script),
        Some("test.scene.json"),
        seed,
        modules(),
        d.to_path_buf(),
    )
}

fn events(sim: &Sim, kind: &str) -> Vec<serde_json::Value> {
    sim.events()
        .events
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.detail.clone())
        .collect()
}

fn first_error(sim: &Sim) -> String {
    let errs = events(sim, "script_error");
    assert!(!errs.is_empty(), "expected a script_error event");
    errs[0]["message"].as_str().unwrap().to_string()
}

#[test]
fn an_endless_loop_is_stopped_and_the_next_tick_runs() {
    let src = r#"
export function update(self: Entity): void {
  if (engine.tick === 1) { while (true) {} }
  self.state.t = engine.tick;
}
"#;
    let d = dir("loop", &[("l.ts", src)]);
    let mut s = load(&d, "l.ts", 1).unwrap();
    let t = std::time::Instant::now();
    s.run(3);
    assert!(t.elapsed().as_secs() < 30, "the loop was stopped by the budget");
    assert!(first_error(&s).contains("script.budget"), "{}", first_error(&s));
    assert_eq!(events(&s, "script_error").len(), 1);
    assert_eq!(s.tick(), 3);
}

#[test]
fn an_endless_loop_at_load_is_a_load_error() {
    let d = dir(
        "loadloop",
        &[(
            "l.ts",
            "for (;;) {}\nexport function update(self: Entity): void {}",
        )],
    );
    let e = load(&d, "l.ts", 1).err().expect("load fails");
    let text = serde_json::to_string(&e).unwrap();
    assert!(
        text.contains(codes::LOAD) && text.contains("script.budget"),
        "{text}"
    );
}

#[test]
fn running_out_of_script_memory_is_an_event_and_memory_comes_back() {
    let src = r#"
export function update(self: Entity): void {
  if (engine.tick === 1) {
    const hog: number[][] = [];
    for (;;) hog.push(new Array(100000).fill(1));
  }
  self.state.t = engine.tick;
}
"#;
    let d = dir("oom", &[("o.ts", src)]);
    let mut s = load(&d, "o.ts", 1).unwrap();
    s.run(4);
    let msg = first_error(&s);
    assert!(msg.contains("memory") || msg.contains("budget"), "{msg}");
    assert_eq!(s.tick(), 4);
    let used = engine_script::heap_bytes(&s.world).unwrap();
    assert!(used < 16 << 20, "the hog was collected: {used} bytes in use");
}

#[test]
fn deep_recursion_is_an_event() {
    let src = r#"
function down(n: number): number { return down(n + 1) + 1; }
export function update(self: Entity): void {
  if (engine.tick === 1) down(0);
  self.state.t = engine.tick;
}
"#;
    let d = dir("deep", &[("r.ts", src)]);
    let mut s = load(&d, "r.ts", 1).unwrap();
    s.run(3);
    assert!(
        first_error(&s).to_lowercase().contains("stack"),
        "{}",
        first_error(&s)
    );
    assert_eq!(s.tick(), 3);
}

#[test]
fn engine_calls_outside_a_tick_are_errors_not_crashes() {
    let src = "const t = engine.tick;\nexport function update(self: Entity): void {}";
    let d = dir("toplevel", &[("t.ts", src)]);
    let e = load(&d, "t.ts", 1).err().expect("load fails");
    let text = serde_json::to_string(&e).unwrap();
    assert!(text.contains(codes::LOAD), "{text}");
    // The engine still loads and runs other scripts afterwards.
    let d2 = dir(
        "toplevel2",
        &[(
            "ok.ts",
            "export function update(self: Entity): void { self.state.ok = true; }",
        )],
    );
    let mut s = load(&d2, "ok.ts", 1).unwrap();
    s.run(2);
    assert!(events(&s, "script_error").is_empty());
}

#[test]
fn engine_calls_at_load_name_the_missing_world() {
    // Module top-level code runs when no world is lent: a read and a spawn both fail the load
    // with `script.no_world` (once a panic caught by the guard; now a plain thrown error).
    for (tag, src) in [
        (
            "read",
            "const t = engine.find(\"target\");\nexport function update(self: Entity): void {}",
        ),
        (
            "spawn",
            "engine.spawn({ Position: { x: 1, y: 0, z: 0 } });\nexport function update(self: Entity): void {}",
        ),
    ] {
        let d = dir(&format!("toplevel-{tag}"), &[("w.ts", src)]);
        let e = load(&d, "w.ts", 1).err().expect("load fails");
        let text = serde_json::to_string(&e).unwrap();
        assert!(
            text.contains(codes::LOAD) && text.contains("script.no_world"),
            "{text}"
        );
    }
}

/// Every engine call is one step to the interpreter, so before engine work was counted this
/// loop filled the machine's memory (decision 0773).
#[test]
fn an_endless_spawn_loop_is_stopped() {
    let src = r#"
export function update(self: Entity): void {
  if (engine.tick === 0) {
    while (true) {
      try { engine.spawn({ Position: { x: 0, y: 0, z: 0 } }); } catch (e) {}
    }
  }
}
"#;
    let d = dir("spawnloop", &[("s.ts", src)]);
    let mut s = load(&d, "s.ts", 1).unwrap();
    s.step();
    assert!(first_error(&s).contains("script.budget"), "{}", first_error(&s));
    let made = s
        .world
        .query::<&engine_core::scene::SceneId>()
        .iter(&s.world)
        .count();
    assert!((1_000..=200_002).contains(&made), "{made} entities");
}

/// A job after an `await` is too short to reach an interrupt check: such a loop ran for over
/// a minute.
#[test]
fn an_endless_await_loop_is_stopped() {
    let src = r#"
export function update(self: Entity): void {
  if (engine.tick === 0) { (async () => { while (true) await 0; })(); }
  self.state.t = engine.tick;
}
"#;
    let d = dir("awaitloop", &[("a.ts", src)]);
    let mut s = load(&d, "a.ts", 1).unwrap();
    let t = std::time::Instant::now();
    s.run(4);
    assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
    assert_eq!(
        events(&s, "script_error").len(),
        1,
        "the loop is gone after its tick: {:?}",
        events(&s, "script_error")
    );
    assert!(first_error(&s).contains("script.budget"), "{}", first_error(&s));
}

/// The engine call reading the value holds the world while the getter asks for it.
#[test]
fn a_getter_that_calls_the_engine_does_not_hang() {
    let src = r#"
export function update(self: Entity): void {
  self.set("Position", { get x() { return engine.tick + 5; }, y: 0, z: 0 });
}
"#;
    let d = dir("getter", &[("g.ts", src)]);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = load(&d, "g.ts", 1).unwrap();
        s.run(2);
        let x = s
            .world
            .query::<(&engine_core::scene::SceneId, &engine_core::builtin::Position)>()
            .iter(&s.world)
            .find(|(id, _)| id.0 == 1)
            .map(|(_, p)| p.x);
        let _ = tx.send((x, events(&s, "script_error").len()));
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(20));
    assert_eq!(got.ok(), Some((Some(6.0), 0)), "tick 1 wrote 1 + 5");
}

/// Putting a row back removes its entity at once, in the middle of the tick: its own turn's
/// results have nowhere to go, and a turn it has not had yet is not run.
#[test]
fn an_entity_put_back_into_its_crowd_during_a_turn_is_let_go() {
    use bevy_ecs::prelude::{Entity, World};
    use engine_core::scene::SceneId;
    fn put(world: &mut World, id: u64) -> Result<u32, String> {
        let mut q = world.query::<(Entity, &SceneId)>();
        let e = q.iter(world).find(|(_, i)| i.0 == id).map(|(e, _)| e);
        world.despawn(e.ok_or("no such row")?);
        Ok(0)
    }
    for (target, left) in [("self", 1), ("2", 1)] {
        let src = format!(
            "export function update(self: Entity): void {{ engine.crowdPut({target}); self.state.t = 1; engine.log(`put, 2 is ${{engine.entity(2)}}`); }}"
        );
        let two = "export function update(self: Entity): void { engine.log(\"two ran\"); }";
        let d = dir("put", &[("p.ts", src.as_str()), ("two.ts", two)]);
        let text = scene("p.ts").replace(
            r#""components":{"Position":{"x":10,"#,
            r#""components":{"Script":{"path":"two.ts"},"Position":{"x":10,"#,
        );
        let mut s = Sim::with_modules(&text, None, 1, modules(), d).unwrap();
        s.world.insert_resource(engine_core::module::CrowdAccess {
            add: |_, _, _, _, _, _| Err(String::new()),
            remove: |_, _, _| Err(String::new()),
            goal: |_, _, _, _| Err(String::new()),
            count: |_, _, _| Err(String::new()),
            row: |_, _, _| None,
            take: |_, _, _| Err(String::new()),
            put,
            goal_row: |_, _, _, _| Err(String::new()),
            set_data: |_, _, _, _, _| Err(String::new()),
            send: |_, _, _, _| Err(String::new()),
            near: |_, _, _, _, _| Err(String::new()),
            look: |_, _, _, _| Err(String::new()),
            body: |_, _, _, _| Err(String::new()),
            pose: |_, _, _, _| Err(String::new()),
            add_many: |_, _, _, _, _, _| Err(String::new()),
            send_many: |_, _, _, _| Err(String::new()),
            pace: |_, _, _, _| Err(String::new()),
        });
        s.step();
        assert_eq!(events(&s, "script_error"), Vec::<serde_json::Value>::new());
        let logs = events(&s, "script_log");
        assert_eq!(logs.len(), if target == "self" { 2 } else { 1 }, "{logs:?}");
        assert_eq!(s.world.query::<&SceneId>().iter(&s.world).count(), left);
    }
}

/// One overrun leaves its entities behind, so the same loop every tick filled the memory
/// anyway: the world itself has a limit.
#[test]
fn a_spawn_loop_every_tick_stops_at_the_entity_limit() {
    let src = "export function update(self: Entity): void { while (true) engine.spawn({ Position: { x: 0, y: 0, z: 0 } }); }";
    let d = dir("spawnforever", &[("s.ts", src)]);
    let mut s = load(&d, "s.ts", 1).unwrap();
    s.run(4);
    let made = s
        .world
        .query::<&engine_core::scene::SceneId>()
        .iter(&s.world)
        .count();
    assert_eq!(made, engine_script::MAX_ENTITIES);
    let errors = events(&s, "script_error");
    let last = errors.last().unwrap()["message"].as_str().unwrap();
    assert!(last.contains(codes::TOO_MANY_ENTITIES), "{last}");
}

/// Stopping one job is not enough when each leaves two, or when there are thousands of loops.
#[test]
fn await_loops_that_multiply_are_stopped() {
    for start in [
        "const f = async (): Promise<void> => { await 0; f(); f(); }; f();",
        "for (let i = 0; i < 2000; i++) (async () => { while (true) await 0; })();",
    ] {
        let src = format!(
            "export function update(self: Entity): void {{ if (engine.tick === 0) {{ {start} }} self.state.t = engine.tick; }}"
        );
        let other = "export function update(self: Entity): void { self.state.n = (self.state.n ?? 0) + 1; engine.log(`${self.state.n}`); }";
        let d = dir("awaitmany", &[("m.ts", src.as_str()), ("o.ts", other)]);
        let text = scene("m.ts").replace(
            r#""components":{"Position":{"x":10,"#,
            r#""components":{"Script":{"path":"o.ts"},"Position":{"x":10,"#,
        );
        let mut s = Sim::with_modules(&text, None, 1, modules(), d).unwrap();
        let t = std::time::Instant::now();
        s.run(3);
        assert!(t.elapsed().as_secs() < 60, "{:?}", t.elapsed());
        let errors = events(&s, "script_error");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["count"], 1, "the loops are gone after their tick");
        assert!(first_error(&s).contains("script.budget"), "{}", first_error(&s));
        assert_eq!(
            events(&s, "script_log").len(),
            3,
            "the other entity had every turn"
        );
        // The turn that started the loops keeps its result, and the heap works again.
        let state = s.world.query::<&engine_script::ScriptState>();
        assert!({ state }.iter(&s.world).any(|s| s.data == r#"{"t":2}"#));
    }
}

#[test]
fn an_endless_await_at_load_is_a_load_error() {
    for top in [
        "while (true) await 0;",
        "(async () => { while (true) await 0; })();",
    ] {
        let src = format!("{top}\nexport function update(self: Entity): void {{}}");
        let d = dir("awaitload", &[("t.ts", src.as_str())]);
        let t = std::time::Instant::now();
        let e = load(&d, "t.ts", 1).err().expect("the load fails");
        assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
        assert!(e.0[0].message.contains(codes::BUDGET), "{e}");
    }
}

/// A callback whose engine calls ran out of budget had its timers thrown away, so it fired
/// again every tick, and the error blamed an `await`.
#[test]
fn a_timer_that_spends_the_budget_does_not_fire_again() {
    let src = r#"
export function start(self: Entity): void { engine.after(0.01, "burst"); }
export function burst(self: Entity): void { while (true) engine.spawn({}); }
export function update(self: Entity): void {}
"#;
    let d = dir("timerbudget", &[("t.ts", src)]);
    let mut s = load(&d, "t.ts", 1).unwrap();
    s.run(4);
    let errors = events(&s, "script_error");
    assert_eq!((errors.len(), &errors[0]["count"]), (1, &1.into()), "{errors:?}");
    let e = first_error(&s);
    assert!(e.contains("script.budget") && e.contains("engine calls"), "{e}");
    assert!(e.contains("t.ts:3"), "the line is named: {e}");
}

/// Putting an entity back takes its children along.
#[test]
fn the_children_of_an_entity_put_back_are_let_go_too() {
    use bevy_ecs::prelude::{Entity, World};
    use engine_core::scene::SceneId;
    fn put(world: &mut World, id: u64) -> Result<u64, String> {
        let mut gone = engine_core::hierarchy::descendants(world, &[id]);
        gone.push(id);
        let mut q = world.query::<(Entity, &SceneId)>();
        let found: Vec<Entity> = q
            .iter(world)
            .filter(|(_, i)| gone.contains(&i.0))
            .map(|(e, _)| e)
            .collect();
        for e in found {
            world.despawn(e);
        }
        Ok(0)
    }
    let src = r#"export function update(self: Entity): void {
  const child = engine.entity(3)!;
  engine.scatterPut(2);
  engine.log(`${engine.entity(3)} ${engine.find("target")?.id}`);
  try { engine.destroy(child); } catch (e) {}
}"#;
    let child = "export function update(self: Entity): void { engine.log(\"child ran\"); }";
    let d = dir("putchild", &[("p.ts", src), ("c.ts", child)]);
    let text = scene("p.ts").replace(
        "}]}",
        r#"},{"id":3,"components":{"ChildOf":{"parent":2,"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}},"Script":{"path":"c.ts"}}},{"id":4,"name":"target","components":{}}]}"#,
    );
    let mut s = Sim::with_modules(&text, None, 1, modules(), d).unwrap();
    s.world
        .insert_resource(engine_core::module::ScatterAccess { put, ..NO_SCATTER });
    s.step();
    assert_eq!(events(&s, "script_error"), Vec::<serde_json::Value>::new());
    let logs = events(&s, "script_log");
    assert_eq!(logs.len(), 1, "{logs:?}");
    assert!(logs[0].to_string().contains("null 4"), "{logs:?}");
}

const NO_SCATTER: engine_core::module::ScatterAccess = engine_core::module::ScatterAccess {
    take: |_, _, _, _| Err(String::new()),
    take_many: |_, _, _, _| Err(String::new()),
    put: |_, _| Err(String::new()),
    plant: |_, _, _| Err(String::new()),
    plant_many: |_, _, _, _| Err(String::new()),
    occupied: |_, _, _, _| Vec::new(),
    set_stage: |_, _, _, _, _| Err(String::new()),
    set_data: |_, _, _, _| Err(String::new()),
    count: |_, _, _| Err(String::new()),
    row: |_, _, _| None,
    near: |_, _, _, _, _, _| Vec::new(),
    ray: |_, _, _, _, _| None,
};
