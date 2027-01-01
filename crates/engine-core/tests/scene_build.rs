//! A world built on another thread (decision 0909): the init promise, the same ticks and
//! hashes as a build on the ticking thread, panics, stopping a build and restores.

use bevy_ecs::world::World;
use engine_core::build::{BUILD_THREAD, Carry, ThreadCarrier, add_thread_carrier};
use engine_core::compose::{GameState, SceneAdd, SceneAddRequest};
use engine_core::module::SceneChange;
use engine_core::{BuildDone, Module, Modules, Sim};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn scene(ids: &[u64]) -> String {
    let entities: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "name": format!("e{id}"), "components": {"Position": {"x": *id as f32, "y": 0.0, "z": 0.0}} }))
        .collect();
    json!({ "version": 1, "format": "marionette.scene", "resources": {}, "entities": entities }).to_string()
}

/// A folder of scene files for one test, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("scene-build-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn put(&self, name: &str, text: &str) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One init as a test module saw it.
#[derive(Debug, Clone)]
struct Seen {
    module: &'static str,
    thread: std::thread::ThreadId,
    thread_name: Option<String>,
}

/// Records each of its inits, checks that no other init of the log's world runs at the same
/// time, and can be slow or panic.
struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<Seen>>>,
    inside: Arc<AtomicBool>,
    slow: Duration,
    armed: Arc<AtomicBool>,
}

thread_local! {
    /// Stands in for a crate's per-thread note (a crash note, a read-only guard).
    static NOTE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

impl Module for Recorder {
    fn name(&self) -> &'static str {
        self.name
    }
    fn init(&self, _world: &mut World) -> engine_core::Result<()> {
        assert!(!self.inside.swap(true, Ordering::SeqCst), "two inits at once");
        let t = std::thread::current();
        self.log.lock().unwrap().push(Seen {
            module: self.name,
            thread: t.id(),
            thread_name: t.name().map(str::to_string),
        });
        std::thread::sleep(self.slow);
        // What the asking thread's note was, handed back as this thread's note.
        let before = NOTE.with_borrow(|n| n.clone()).unwrap_or_default();
        NOTE.with_borrow_mut(|n| *n = Some(format!("{before}+{}", self.name)));
        self.inside.store(false, Ordering::SeqCst);
        if self.armed.load(Ordering::SeqCst) {
            panic!("init {} failed on purpose", self.name);
        }
        Ok(())
    }
}

struct Game {
    log: Arc<Mutex<Vec<Seen>>>,
    armed: Arc<AtomicBool>,
    modules: Modules,
}

fn game(slow_ms: u64) -> Game {
    let log = Arc::new(Mutex::new(Vec::new()));
    let inside = Arc::new(AtomicBool::new(false));
    let armed = Arc::new(AtomicBool::new(false));
    let modules: Vec<Box<dyn Module>> = ["first", "second", "third"]
        .into_iter()
        .map(|name| {
            Box::new(Recorder {
                name,
                log: Arc::clone(&log),
                inside: Arc::clone(&inside),
                slow: Duration::from_millis(slow_ms),
                armed: if name == "second" {
                    Arc::clone(&armed)
                } else {
                    Arc::new(AtomicBool::new(false))
                },
            }) as Box<dyn Module>
        })
        .collect();
    Game {
        log,
        armed,
        modules: Arc::new(modules),
    }
}

fn sim(g: &Game, seed: u64, dir: &Path) -> Sim {
    Sim::with_modules(
        &scene(&[1, 2]),
        None,
        seed,
        Arc::clone(&g.modules),
        dir.to_path_buf(),
    )
    .unwrap()
}

fn ask(sim: &mut Sim, next: &str) {
    sim.world.insert_resource(SceneChange { path: next.into() });
}

/// Polls like a frame loop until the build is committed; panics after 20 s.
fn poll_until_done(sim: &mut Sim) -> (BuildDone, u32) {
    let end = Instant::now() + Duration::from_secs(20);
    let mut frames = 0;
    loop {
        if let Some(done) = sim.poll_build() {
            return (done, frames);
        }
        assert!(Instant::now() < end, "the build never ended");
        frames += 1;
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn inits_run_one_at_a_time_in_order_on_one_thread_that_does_not_tick() {
    let d = Dir::new("order");
    let next = d.put("next.scene.json", &scene(&[7, 8]));
    let g = game(20);
    let mut sim = sim(&g, 1, &d.0);
    let ticking = std::thread::current().id();
    {
        let first = g.log.lock().unwrap();
        let names: Vec<_> = first.iter().map(|s| s.module).collect();
        assert_eq!(names, ["first", "second", "third"]);
        assert!(
            first.iter().all(|s| s.thread == ticking),
            "a first load builds here"
        );
    }
    g.log.lock().unwrap().clear();
    sim.hold_scene_changes(true);
    ask(&mut sim, &next);
    sim.step();
    assert!(sim.begin_scene_change(None));
    assert!(sim.building());
    let (done, frames) = poll_until_done(&mut sim);
    assert!(matches!(done, BuildDone::SceneChange));
    assert!(
        frames > 0,
        "the build took 60 ms and the caller went on meanwhile"
    );
    let seen = g.log.lock().unwrap().clone();
    let names: Vec<_> = seen.iter().map(|s| s.module).collect();
    assert_eq!(names, ["first", "second", "third"], "registration order");
    assert!(
        seen.iter().all(|s| s.thread == seen[0].thread),
        "one thread: {seen:?}"
    );
    assert_ne!(seen[0].thread, ticking, "not the ticking thread");
    assert_eq!(seen[0].thread_name.as_deref(), Some(BUILD_THREAD));
    assert!(!sim.building());
    assert_eq!(sim.tick(), 1);
}

/// Runs 14 ticks of a scene that asks for `next` (with an add request and game state) at
/// tick 3 and for `back` at tick 9. `held`: build each change on the build thread, letting
/// frames pass while it runs; else load inside the step.
fn run(next: &str, back: &str, extra: &str, held: bool) -> (Vec<String>, String) {
    let g = game(5);
    let dir = Path::new(next).parent().unwrap();
    let mut sim = sim(&g, 9, dir);
    sim.hold_scene_changes(held);
    let mut hashes = Vec::new();
    for t in 0..14 {
        if t == 3 {
            ask(&mut sim, next);
            sim.world.insert_resource(SceneAdd {
                list: vec![SceneAddRequest {
                    path: extra.into(),
                    tag: "extra".into(),
                }],
            });
            sim.world.insert_resource(GameState { data: "kept".into() });
        }
        if t == 9 {
            ask(&mut sim, back);
        }
        sim.step();
        if held && sim.held_scene_change().is_some() {
            assert!(sim.begin_scene_change(None));
            poll_until_done(&mut sim);
        }
        hashes.push(sim.state_hash());
    }
    let events = serde_json::to_string(&sim.events().events).unwrap();
    (hashes, events)
}

#[test]
fn a_world_built_on_another_thread_gives_the_same_hashes_and_events() {
    let d = Dir::new("hashes");
    let next = d.put("next.scene.json", &scene(&[7, 8, 9]));
    let back = d.put("back.scene.json", &scene(&[3]));
    let extra = d.put("extra.scene.json", &scene(&[20]));
    let plain = run(&next, &back, &extra, false);
    assert_eq!(plain, run(&next, &back, &extra, true));
    // A missing file and a broken file fail the same way, with the same event.
    let missing = d.0.join("missing.scene.json").to_string_lossy().into_owned();
    let broken = d.put("broken.scene.json", "{ not a scene");
    let failed = run(&missing, &broken, &extra, false);
    assert!(failed.1.contains("scene_change_failed"));
    assert_eq!(failed, run(&missing, &broken, &extra, true));
}

#[test]
fn a_panic_in_an_init_comes_back_on_the_ticking_thread_with_its_notes() {
    add_thread_carrier(ThreadCarrier {
        name: "scene_build test note",
        into_build: || {
            let note = NOTE.with_borrow(|n| n.clone());
            Some(Box::new(move || NOTE.with_borrow_mut(|n| *n = note)) as Carry)
        },
        out_of_build: || {
            let note = NOTE.with_borrow_mut(|n| n.take());
            Some(Box::new(move || NOTE.with_borrow_mut(|n| *n = note)) as Carry)
        },
    });
    let d = Dir::new("panic");
    let next = d.put("next.scene.json", &scene(&[7]));
    let g = game(0);
    let mut sim = sim(&g, 2, &d.0);
    sim.hold_scene_changes(true);
    // The notes go in and come back on a build that works.
    NOTE.with_borrow_mut(|n| *n = Some("asked".into()));
    ask(&mut sim, &next);
    sim.step();
    sim.begin_scene_change(None);
    poll_until_done(&mut sim);
    assert_eq!(
        NOTE.with_borrow(|n| n.clone()).as_deref(),
        Some("asked+first+second+third")
    );
    // An init that panics: the panic is raised again where the result is taken, after the
    // notes came back, and nothing waits forever.
    g.armed.store(true, Ordering::SeqCst);
    NOTE.with_borrow_mut(|n| *n = Some("again".into()));
    ask(&mut sim, &next);
    sim.step();
    sim.begin_scene_change(None);
    let began = Instant::now();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| poll_until_done(&mut sim)));
    let payload = caught.expect_err("the panic reached the caller");
    let text = payload.downcast_ref::<String>().cloned().unwrap_or_default();
    assert_eq!(text, "init second failed on purpose");
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(
        NOTE.with_borrow(|n| n.clone()).as_deref(),
        Some("again+first+second")
    );
    assert!(!sim.building());
    assert_eq!(sim.tick(), 2, "the world that ran is still there");
}

#[test]
fn a_step_waits_for_a_build_and_a_dropped_build_is_held_again() {
    let d = Dir::new("step");
    let next = d.put("next.scene.json", &scene(&[7]));
    let g = game(30);
    let mut plain = sim(&g, 3, &d.0);
    let mut held = sim(&g, 3, &d.0);
    held.hold_scene_changes(true);
    for s in [&mut plain, &mut held] {
        ask(s, &next);
        s.step();
    }
    held.begin_scene_change(None);
    // A step over a build under way waits for it, then ticks.
    plain.step();
    held.step();
    assert!(!held.building());
    assert_eq!(plain.state_hash(), held.state_hash());
    // A build that is stopped (a closing window) holds the change again: nothing changed.
    let before = held.state_hash();
    ask(&mut held, &next);
    ask(&mut plain, &next);
    plain.step();
    held.step();
    let ticked = held.state_hash();
    assert_ne!(before, ticked);
    held.begin_scene_change(None);
    held.drop_build();
    assert!(!held.building());
    assert!(held.held_scene_change().is_some());
    assert_eq!(held.state_hash(), ticked, "the old world is untouched");
    held.step();
    plain.step();
    assert_eq!(plain.state_hash(), held.state_hash());
}

#[test]
fn a_sim_dropped_while_building_leaves_no_thread_behind() {
    let d = Dir::new("drop");
    let next = d.put("next.scene.json", &scene(&[7]));
    let g = game(100);
    let mut s = sim(&g, 4, &d.0);
    s.hold_scene_changes(true);
    ask(&mut s, &next);
    s.step();
    s.begin_scene_change(None);
    let began = Instant::now();
    drop(s);
    // The build was told to stop after the init it was in, and waited for.
    assert!(began.elapsed() < Duration::from_millis(1500));
    assert_eq!(
        Arc::strong_count(&g.modules),
        1,
        "the build thread let go of the modules"
    );
    assert!(
        g.log.lock().unwrap().len() < 3 + 3,
        "it stopped before all inits ran"
    );
}

#[test]
fn a_restore_built_on_another_thread_is_the_same_restore() {
    let d = Dir::new("restore");
    let next = d.put("next.scene.json", &scene(&[7, 8]));
    let g = game(5);
    let mut a = sim(&g, 5, &d.0);
    ask(&mut a, &next);
    a.run(4);
    let snap = a.save_state();
    let saved = a.state_hash();
    a.run(6);
    let mut b = sim(&g, 5, &d.0);
    b.run(2);
    a.restore(&snap).unwrap();
    b.begin_restore(Arc::new(snap));
    assert!(b.building());
    let (done, _) = poll_until_done(&mut b);
    assert!(matches!(done, BuildDone::Restore(Ok(()))));
    assert!(matches!(b.take_restore_result(), Some(Ok(()))));
    assert!(b.take_restore_result().is_none(), "taken once");
    assert_eq!(a.state_hash(), saved);
    assert_eq!(b.state_hash(), saved);
    a.run(5);
    b.run(5);
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(
        serde_json::to_string(&a.events().events).unwrap(),
        serde_json::to_string(&b.events().events).unwrap()
    );
    // A snapshot that does not load fails as data and leaves the world.
    let before = b.state_hash();
    let mut bad = b.save_state();
    bad.scene = "{ broken".into();
    b.begin_restore(Arc::new(bad));
    let (done, _) = poll_until_done(&mut b);
    assert!(matches!(done, BuildDone::Restore(Err(_))));
    assert!(matches!(b.take_restore_result(), Some(Err(_))));
    assert_eq!(b.state_hash(), before);
    // A step over a restore under way commits it; its starter still finds the result.
    let now = Arc::new(b.save_state());
    b.begin_restore(now);
    b.step();
    assert!(matches!(b.take_restore_result(), Some(Ok(()))));
}

/// Decision 0919: a restore whose snapshot is read on the build thread (a save host reads and
/// migrates its file there) is the same restore; a read that fails is the restore's error and
/// leaves the world as it was.
#[test]
fn a_restore_read_on_the_build_thread_is_the_same_restore() {
    let d = Dir::new("read-restore");
    let g = game(0);
    let mut a = sim(&g, 5, &d.0);
    a.run(3);
    let snap = a.save_state();
    let saved = a.state_hash();
    a.run(4);
    let mut b = sim(&g, 5, &d.0);
    b.run(7);
    a.restore(&snap).unwrap();
    let on = Arc::new(Mutex::new(None::<String>));
    let seen = Arc::clone(&on); // the build thread's half
    let read = snap.clone();
    b.begin_restore_read(Box::new(move || {
        *seen.lock().unwrap() = std::thread::current().name().map(str::to_string);
        Ok(read)
    }));
    assert!(b.building());
    let (done, _) = poll_until_done(&mut b);
    assert!(matches!(done, BuildDone::Restore(Ok(()))));
    assert_eq!(
        on.lock().unwrap().as_deref(),
        Some(BUILD_THREAD),
        "read on the build thread"
    );
    assert!(matches!(b.take_restore_result(), Some(Ok(()))));
    assert_eq!(b.state_hash(), saved);
    assert_eq!(a.state_hash(), b.state_hash());
    a.run(5);
    b.run(5);
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(
        serde_json::to_string(&a.events().events).unwrap(),
        serde_json::to_string(&b.events().events).unwrap()
    );
    // A read that fails: its error, and the world is unchanged.
    let before = b.state_hash();
    b.begin_restore_read(Box::new(|| {
        Err(engine_core::Diagnostic::error("test.read", "cannot read").into())
    }));
    let (done, _) = poll_until_done(&mut b);
    match done {
        BuildDone::Restore(Err(e)) => assert_eq!(e.0[0].code, "test.read"),
        _ => panic!("the read's error"),
    }
    assert_eq!(b.state_hash(), before);
    // A step over it commits it, as for any restore.
    let now = b.save_state();
    b.begin_restore_read(Box::new(move || Ok(now)));
    b.step();
    assert!(matches!(b.take_restore_result(), Some(Ok(()))));
}

/// Notes the thread a system's `Local` is made on, and the first tick of its world.
struct Setup {
    made_on: Arc<Mutex<Vec<Option<String>>>>,
}

#[derive(bevy_ecs::resource::Resource)]
struct MadeOn(Arc<Mutex<Vec<Option<String>>>>);

struct Cached;

impl bevy_ecs::world::FromWorld for Cached {
    fn from_world(world: &mut World) -> Self {
        let name = std::thread::current().name().map(str::to_string);
        world.resource::<MadeOn>().0.lock().unwrap().push(name);
        Self
    }
}

fn cached_system(_cached: bevy_ecs::system::Local<Cached>) {}

impl Module for Setup {
    fn name(&self) -> &'static str {
        "setup"
    }
    fn add_systems(&self, schedule: &mut bevy_ecs::schedule::Schedule) {
        use bevy_ecs::schedule::IntoScheduleConfigs;
        schedule.add_systems(cached_system.in_set(engine_core::Stage::Logic));
    }
    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(MadeOn(Arc::clone(&self.made_on)));
        Ok(())
    }
}

/// Decision 1005: the systems of a changed-to or restored world are set up where the world is
/// built, once, so its first tick does not.
#[test]
fn a_new_worlds_systems_are_set_up_on_the_build_thread() {
    let dir = Dir::new("schedule");
    let next = dir.put("next.scene.json", &scene(&[3]));
    let made_on = Arc::new(Mutex::new(Vec::new()));
    let modules: Modules = Arc::new(vec![Box::new(Setup {
        made_on: Arc::clone(&made_on),
    })]);
    let mut sim = Sim::with_modules(&scene(&[1]), None, 7, modules, dir.0.clone()).unwrap();
    sim.hold_scene_changes(true);
    ask(&mut sim, &next);
    sim.step();
    made_on.lock().unwrap().clear();

    assert!(sim.begin_scene_change(None));
    poll_until_done(&mut sim);
    let on_build = vec![Some(BUILD_THREAD.to_string())];
    assert_eq!(*made_on.lock().unwrap(), on_build, "a scene change");
    let order = sim.system_order();
    assert!(!order.is_empty(), "the run order is known before the first tick");
    sim.step();
    assert_eq!(
        *made_on.lock().unwrap(),
        on_build,
        "the first tick made nothing again"
    );
    assert_eq!(sim.system_order(), order);

    let snap = Arc::new(sim.save_state());
    made_on.lock().unwrap().clear();
    sim.begin_restore(snap);
    poll_until_done(&mut sim);
    sim.step();
    assert_eq!(*made_on.lock().unwrap(), on_build, "a restore");
}

/// One run of a system: its name, the marks it sees changed and added, and whether the carried
/// resource looks changed.
type Run = (&'static str, usize, usize, bool);

/// Counts what each run of two systems sees as changed, and carries an entity and a resource
/// into the next world.
struct Changes {
    seen: Arc<Mutex<Vec<Run>>>,
}

#[derive(bevy_ecs::component::Component)]
struct Mark;

#[derive(bevy_ecs::resource::Resource)]
struct Carried;

#[derive(bevy_ecs::resource::Resource)]
struct Log(Arc<Mutex<Vec<Run>>>);

fn count_changes(
    changed: bevy_ecs::system::Query<(), bevy_ecs::query::Changed<Mark>>,
    added: bevy_ecs::system::Query<(), bevy_ecs::query::Added<Mark>>,
    carried: Option<bevy_ecs::system::Res<Carried>>,
    seen: bevy_ecs::system::Res<Log>,
) {
    use bevy_ecs::change_detection::DetectChanges;
    let resource = carried.is_some_and(|c| c.is_changed());
    let row = ("system", changed.iter().count(), added.iter().count(), resource);
    seen.0.lock().unwrap().push(row);
}

/// The same from a system that has the whole world.
fn count_changes_exclusive(
    world: &mut World,
    changed: &mut bevy_ecs::query::QueryState<(), bevy_ecs::query::Changed<Mark>>,
    added: &mut bevy_ecs::query::QueryState<(), bevy_ecs::query::Added<Mark>>,
) {
    use bevy_ecs::change_detection::DetectChanges;
    let resource = world
        .get_resource_ref::<Carried>()
        .is_some_and(|c| c.is_changed());
    let row = (
        "exclusive",
        changed.iter(world).count(),
        added.iter(world).count(),
        resource,
    );
    world.resource::<Log>().0.lock().unwrap().push(row);
}

impl Module for Changes {
    fn name(&self) -> &'static str {
        "changes"
    }
    fn add_systems(&self, schedule: &mut bevy_ecs::schedule::Schedule) {
        use bevy_ecs::schedule::IntoScheduleConfigs;
        schedule.add_systems(
            (count_changes, count_changes_exclusive)
                .chain()
                .in_set(engine_core::Stage::Logic),
        );
    }
    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(Log(Arc::clone(&self.seen)));
        world.spawn(Mark);
        world.spawn(Mark);
        Ok(())
    }
    fn carry_over(&self, _old: &mut World, new: &mut World) {
        new.spawn(Mark);
        new.insert_resource(Carried);
    }
}

/// Decision 1005: setting a system up ahead does not run it, and its first run still sees all
/// there is as changed, with what `carry_over` put in after the setup. The run after sees
/// nothing. A change made on this thread, which sets nothing up ahead, gives the same.
#[test]
fn a_first_run_sees_everything_as_changed() {
    let dir = Dir::new("changes");
    let next = dir.put("next.scene.json", &scene(&[3]));
    for ahead in [true, false] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let modules: Modules = Arc::new(vec![Box::new(Changes {
            seen: Arc::clone(&seen),
        })]);
        let mut sim = Sim::with_modules(&scene(&[1]), None, 7, modules, dir.0.clone()).unwrap();
        sim.hold_scene_changes(ahead);
        ask(&mut sim, &next);
        sim.step();
        seen.lock().unwrap().clear();
        if ahead {
            assert!(sim.begin_scene_change(None));
            poll_until_done(&mut sim);
        }
        assert!(
            seen.lock().unwrap().is_empty(),
            "nothing ran before the first tick"
        );
        sim.run(2);
        let all = [("system", 3, 3, true), ("exclusive", 3, 3, true)];
        let none = [("system", 0, 0, false), ("exclusive", 0, 0, false)];
        let expected = [all, none].concat();
        assert_eq!(*seen.lock().unwrap(), expected, "a scene change, ahead: {ahead}");

        let snap = Arc::new(sim.save_state());
        seen.lock().unwrap().clear();
        if ahead {
            sim.begin_restore(snap);
            poll_until_done(&mut sim);
        } else {
            sim.restore(&snap).unwrap();
        }
        assert!(
            seen.lock().unwrap().is_empty(),
            "nothing ran before the first tick"
        );
        sim.run(2);
        let all = [("system", 2, 2, false), ("exclusive", 2, 2, false)];
        assert_eq!(
            *seen.lock().unwrap(),
            [all, none].concat(),
            "a restore, ahead: {ahead}"
        );
    }
}
