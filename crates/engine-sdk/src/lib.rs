//! The supported Rust surface of Sproutyard for a game's own modules and operations
//! (decision 0698). A game crate depends on `engine-sdk` and on nothing else of the engine:
//! every name below is documented, listed in `docs/ai/reference/surface.txt` (lines that start
//! with `rust`) and covered by the compatibility promise (`docs/ai/COMPATIBILITY.md`). A
//! rename or removal needs a row in `docs/ai/MIGRATIONS.md`, like any other promised name.
//! Anything the engine crates make `pub` that is not re-exported here is experimental: it may
//! change in any release.
//!
//! The pieces, in the order a game meets them:
//!
//! 1. **Components and resources** are plain Rust structs the game derives with `bevy_ecs`
//!    and `bevy_reflect` (the game depends on those two itself, because their derive macros
//!    name them). [`Registry::register_component`] makes one usable in scene files.
//! 2. A **[`Module`]** registers them and adds systems to a [`Stage`]. Systems read and write
//!    the ECS world of a [`Sim`] and draw random numbers only from [`SimRng`].
//! 3. **Operations** ([`op`], [`Op`]) are the game's commands for agents; the command line
//!    and the MCP server run the same table.
//! 4. [`Engine::builder`] puts modules and operations on top of the built-in engine, and
//!    [`run`] is the game's `main`: every `sproutyard` command with the game's parts added.
//!
//! Failures are data: [`Diagnostic`]s with stable codes inside [`Errors`]. Application code
//! returns them; it never panics on input.
//!
//! Optional engine parts (physics, audio, scripts, ...) are cargo features of this crate with
//! the names of decision 0062, none on by default. [`FEATURES`] lists what a build has.
//!
//! # A whole game in one place
//!
//! ```
//! use bevy_ecs::prelude::*;
//! use bevy_reflect::Reflect;
//! use engine_sdk::{Engine, Module, Registry, Stage};
//! use engine_sdk::{FixedStep, Position, Velocity};
//!
//! /// Moves its entity along x at a fixed speed.
//! #[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
//! struct Cruise {
//!     /// Meters per second.
//!     speed: f32,
//! }
//!
//! struct CruiseModule;
//!
//! impl Module for CruiseModule {
//!     fn name(&self) -> &'static str {
//!         "cruise"
//!     }
//!     fn register(&self, r: &mut Registry) {
//!         r.register_component::<Cruise>();
//!     }
//!     fn add_systems(&self, schedule: &mut Schedule) {
//!         schedule.add_systems(cruise.in_set(Stage::Logic));
//!     }
//! }
//!
//! fn cruise(step: Res<FixedStep>, mut q: Query<(&Cruise, &mut Position)>) {
//!     for (c, mut p) in &mut q {
//!         p.x += c.speed * step.dt;
//!     }
//! }
//!
//! let engine = Engine::builder().module(CruiseModule).build()?;
//! let scene = r#"{"format": "marionette.scene", "version": 1,
//!   "resources": {"FixedStep": {"dt": 0.5}},
//!   "entities": [{"id": 1, "name": "car", "components": {
//!     "Position": {"x": 0.0, "y": 0.0, "z": 0.0}, "Cruise": {"speed": 4.0}}}]}"#;
//! let mut sim = engine.load_text(scene, None, 1, std::path::Path::new("."))?;
//! sim.run(10);
//! assert_eq!(sim.tick(), 10);
//! let mut q = sim.world.query::<&Position>();
//! assert_eq!(q.single(&sim.world)?.x, 20.0); // 10 ticks of 0.5 s at 4 m/s
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Where a game's system runs
//!
//! Inside each [`Stage`] the engine's systems run in named sets, chained in a fixed order
//! ([`InputSet`], [`ScriptSet`], [`LogicSet`], [`PhysicsSet`], [`EffectsSet`], [`EndSet`], and
//! [`LiveEffectsSet`] for a paused tick; decision 0889), so a game's systems never reorder the
//! engine's. A game system that names no place runs after the last engine set of its stage:
//! in `Stage::Logic` after the crowds and sprite animation, before physics. To run elsewhere,
//! order it against a set: `dig.in_set(Stage::Logic).before(LogicSet::Terrain)` digs before
//! the ground is rebuilt this tick. A system ordered only against other systems of the game
//! goes after the engine's sets together with them; one ordered against an engine set (or
//! linked to one that is) is placed by those orders alone. A function added as two systems
//! keeps no default place: give each one an order. `Sim::system_order` lists the run order.
//!
//! ```
//! use bevy_ecs::prelude::*;
//! use engine_sdk::{Engine, LogicSet, Module, Stage};
//!
//! struct Dig;
//! fn dig() {}
//! fn tally() {}
//!
//! impl Module for Dig {
//!     fn name(&self) -> &'static str {
//!         "dig"
//!     }
//!     fn add_systems(&self, schedule: &mut Schedule) {
//!         schedule.add_systems(dig.in_set(Stage::Logic).before(LogicSet::Terrain));
//!         schedule.add_systems(tally.in_set(Stage::Logic)); // after the engine's logic
//!     }
//! }
//!
//! let engine = Engine::builder().module(Dig).build()?;
//! let scene = r#"{"format": "marionette.scene", "version": 1, "entities": []}"#;
//! let mut sim = engine.load_text(scene, None, 1, std::path::Path::new("."))?;
//! sim.run(1);
//! let order = sim.system_order();
//! let logic: Vec<&String> = order.iter().filter(|n| n.contains(":logic#")).collect();
//! // `tally` is the last system of the stage, `dig` the first the game added.
//! assert!(logic.last().is_some_and(|n| n.starts_with("dig:logic#2")));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # An operation
//!
//! The input and output types derive `serde` and `schemars` traits; their doc comments become
//! the schemas an agent reads. Errors are [`Diagnostic`]s with a stable code and a fix.
//!
//! ```
//! use engine_sdk::{Agent, Diagnostic, Engine, Errors, codes, op};
//! use schemars::JsonSchema;
//! use serde::{Deserialize, Serialize};
//!
//! /// Input of `greet_say`.
//! #[derive(Deserialize, JsonSchema)]
//! #[serde(deny_unknown_fields)]
//! struct SayInput {
//!     /// Who to greet.
//!     who: String,
//! }
//!
//! /// Output of `greet_say`.
//! #[derive(Serialize, JsonSchema)]
//! struct SayOutput {
//!     /// The greeting.
//!     text: String,
//! }
//!
//! fn say(_agent: &mut Agent, input: SayInput) -> Result<SayOutput, Errors> {
//!     if input.who.is_empty() {
//!         return Err(Diagnostic::error(codes::BAD_INPUT, "`who` is empty")
//!             .fix("pass a name")
//!             .into());
//!     }
//!     Ok(SayOutput { text: format!("hello {}", input.who) })
//! }
//!
//! let engine = Engine::builder()
//!     .op(op("greet_say", "Greets someone.", false, say))
//!     .build()?;
//! let mut agent = Agent::with_engine(".", true, engine);
//! let out = agent.call("greet_say", serde_json::json!({"who": "tree"}))?;
//! assert_eq!(out["text"], "hello tree");
//! let refused = agent.call("greet_say", serde_json::json!({"who": ""})).unwrap_err();
//! assert_eq!(refused.0[0].code, codes::BAD_INPUT);
//! assert!(refused.0[0].fix.is_some());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Saving and restoring a simulation
//!
//! ```
//! use engine_sdk::{Engine, Position};
//!
//! let engine = Engine::standard();
//! let scene = r#"{"format": "marionette.scene", "version": 1, "resources": {},
//!   "entities": [{"id": 1, "components": {"Position": {"x": 1.0, "y": 0.0, "z": 0.0},
//!     "Velocity": {"x": 1.0, "y": 0.0, "z": 0.0}}}]}"#;
//! let mut sim = engine.load_text(scene, None, 7, std::path::Path::new("."))?;
//! sim.run(5);
//! let snap = sim.save_state();
//! let hash = sim.state_hash();
//! sim.run(60);
//! assert_ne!(sim.state_hash(), hash);
//! sim.restore(&snap)?;
//! assert_eq!(sim.state_hash(), hash); // same state, same hash, on every machine
//! assert_eq!(sim.tick(), snap.tick);
//! let mut q = sim.world.query::<&Position>();
//! assert!(q.single(&sim.world)?.x > 1.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

//! # Reading the game's own files
//!
//! A module that loads its own data (a table, a level list) finds the scene's folder in the
//! [`SceneDir`] resource and reads through the engine's file layer ([`read_file`],
//! [`read_file_to_string`], [`file_exists`]), never `std::fs`: then a packed game reads the
//! file from its `game.pack`, and a mod laid over the game replaces or adds it, with no code
//! of the game's own. [`file_origin`] says where a file was read from.
//!
//! ```
//! use bevy_ecs::prelude::*;
//! use engine_sdk::{SceneDir, file_exists, file_origin, read_file_to_string};
//!
//! /// Reads `tables/prices.txt` next to the scene, wherever the file layer finds it.
//! fn prices(world: &World) -> std::io::Result<String> {
//!     let dir = world.get_resource::<SceneDir>().map(|d| d.0.clone()).unwrap_or_default();
//!     read_file_to_string(&dir.join("tables/prices.txt"))
//! }
//!
//! let game = std::env::temp_dir().join(format!("sdk-files-{}", std::process::id()));
//! std::fs::create_dir_all(game.join("tables"))?;
//! std::fs::write(game.join("tables/prices.txt"), "ore 3")?;
//! let mut world = World::new();
//! world.insert_resource(SceneDir(game.clone()));
//! assert_eq!(prices(&world)?, "ore 3");
//! assert!(file_exists(&game.join("tables/prices.txt")));
//! assert_eq!(file_origin(&game.join("tables/prices.txt")).root, 0); // the game folder itself
//! std::fs::remove_dir_all(&game)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Playing with others
//!
//! With the feature `netplay` a game opens and joins sessions from its own menus (decision
//! 0817). It registers a function that runs after each tick, in a window and in a headset
//! alike; the function reads what this player pressed and tells its `Session`. While one
//! plays, the session says which ticks run, and every machine runs the same ones. Gameplay
//! reads the actions of the player in slot `n` as `p<n>.<action>`.
//!
#![cfg_attr(feature = "netplay", doc = "```")]
#![cfg_attr(not(feature = "netplay"), doc = "```ignore")]
//! use engine_sdk::{Engine, HostAt, SessionFn, SessionNews, SessionOptions};
//!
//! fn menu() -> SessionFn {
//!     Box::new(|world, session| {
//!         while let Some(news) = session.news() {
//!             if let SessionNews::Ended { reason } = news {
//!                 eprintln!("the session is over: {reason}");
//!             }
//!         }
//!         let pressed = |action| session.actions(world).is_some_and(|a| a.just_pressed(action));
//!         let (host, leave) = (pressed("host"), pressed("leave"));
//!         if host {
//!             // Others join by the code `{setting:session.code}` shows in any `UiText`.
//!             session.host(HostAt::Relay("relay.example:7777".into()), SessionOptions::default());
//!         }
//!         if leave {
//!             session.leave();
//!         }
//!     })
//! }
//!
//! let engine = Engine::builder().sessions(menu).build()?;
//! assert!(engine.sessions().is_some());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! `examples/session-game` is a whole game with it. A game without a window calls
//! `Session::advance` with the time instead.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]
#![deny(missing_docs)]

use std::process::ExitCode;

/// Re-exports the supported names and lists them as `SURFACE`, so the list and the exports
/// cannot differ. Each entry is `kind path`; `kind` is what the surface file prints after the
/// colon.
macro_rules! supported {
    ($($kind:literal $(#[$m:meta])* $path:path => $name:ident;)*) => {
        $( $(#[$m])* pub use $path as $name; )*
        /// Every supported name with its kind, in the order of the surface file: what
        /// `docs/ai/reference/surface.txt` lists as `rust engine_sdk::<name>: <kind>`.
        pub const SURFACE: &[(&str, &str)] = &[ $( (stringify!($name), $kind), )* ];
    };
}

supported! {
    // Errors as data.
    "struct" engine_core::Diagnostic => Diagnostic;
    "struct" engine_core::Errors => Errors;
    "enum" engine_core::Severity => Severity;
    "module" engine_agent::codes => codes;
    "module" engine_core::error::codes => core_codes;
    // The module system and the registry.
    "trait" engine_core::Module => Module;
    "enum" engine_core::Stage => Stage;
    "enum" engine_core::InputSet => InputSet;
    "enum" engine_core::ScriptSet => ScriptSet;
    "enum" engine_core::LogicSet => LogicSet;
    "enum" engine_core::PhysicsSet => PhysicsSet;
    "enum" engine_core::EffectsSet => EffectsSet;
    "enum" engine_core::EndSet => EndSet;
    "enum" engine_core::LiveEffectsSet => LiveEffectsSet;
    "struct" engine_core::Registry => Registry;
    "enum" engine_core::Kind => Kind;
    // The simulation.
    "struct" engine_core::Sim => Sim;
    "struct" engine_core::SimSnapshot => SimSnapshot;
    "enum" engine_core::SavedState => SavedState;
    "struct" engine_core::shared_text::SharedText => SharedText;
    "struct" engine_core::Scene => Scene;
    "struct" engine_core::EventLog => EventLog;
    "struct" engine_core::EngineEvent => EngineEvent;
    "struct" engine_core::rng::SimRng => SimRng;
    "fn" engine_core::copy::spawn_scene_entity => spawn_scene_entity;
    // Built-in components and resources a game reads or writes.
    "struct" engine_core::scene::SceneId => SceneId;
    "struct" engine_core::builtin::SceneRef => SceneRef;
    "struct" engine_core::builtin::Position => Position;
    "struct" engine_core::builtin::Velocity => Velocity;
    "struct" engine_core::builtin::FixedStep => FixedStep;
    "struct" engine_core::spatial::Vec2 => Vec2;
    "struct" engine_core::spatial::Vec3 => Vec3;
    "struct" engine_core::spatial::Quat => Quat;
    // Operations and the engine a game builds.
    "struct" engine_agent::Agent => Agent;
    "struct" engine_agent::Engine => Engine;
    "struct" engine_agent::EngineBuilder => EngineBuilder;
    "struct" engine_agent::Op => Op;
    "struct" engine_agent::OpInfo => OpInfo;
    "fn" engine_agent::op => op;
    "const" engine_agent::FEATURES => FEATURES;
    // The heap counter the `sproutyard` binary installs (decision 0032).
    "struct" engine_host::alloc::Counting => Counting;
    // Reading the game's own files through the engine's file layer (package DOC-8).
    "struct" engine_core::module::SceneDir => SceneDir;
    "fn" engine_host::files::read => read_file;
    "fn" engine_host::files::read_to_string => read_file_to_string;
    "fn" engine_host::files::exists => file_exists;
    "fn" engine_host::files::which => file_origin;
    "struct" engine_host::files::Origin => FileOrigin;
    // Places, time and ids a game's systems use (decision 0850).
    "struct" engine_core::spatial::Transform => Transform;
    "struct" engine_core::builtin::SimClock => SimClock;
    "struct" engine_core::sky::TimeOfDay => TimeOfDay;
    "struct" engine_core::copy::SpawnIds => SpawnIds;
    "fn" engine_core::copy::take_ids => take_ids;
    "fn" engine_core::copy::max_scene_id => max_scene_id;
    // A game's own save parts and scene migrations (`Registry::add_parts`,
    // `Registry::add_migration`).
    "struct" engine_core::parts::Part => Part;
    "struct" engine_core::parts::PartMigrate => PartMigrate;
    "struct" engine_core::parts::PartFns => PartFns;
    "type" engine_core::parts::SplitFn => SplitFn;
    "type" engine_core::parts::JoinFn => JoinFn;
    "struct" engine_core::migrate::Step => MigrationStep;
    "enum" engine_core::migrate::Action => MigrationAction;
    "enum" engine_core::migrate::FileKind => MigrationFile;
    "struct" #[cfg(feature = "save")] engine_save::Migrations => Migrations;
    "type" #[cfg(feature = "save")] engine_save::migrate::RustStep => RustStep;
    "struct" #[cfg(feature = "save")] engine_save::SaveModule => SaveModule;
    // Input a system reads: recorded actions (hashed, sent in lockstep), never the raw
    // device values, which are neither.
    "struct" engine_core::actions::ActionState => ActionState;
    "module" engine_core::pointer => pointer;
    "struct" engine_input::RumbleRequest => RumbleRequest;
    // Hands. Gameplay reads `Hand` and `HandState`: in a shared world other players' hands
    // arrive as streamed values, while the `Xr*` components are this machine's headset.
    "struct" #[cfg(feature = "hands")] engine_hands::Hand => Hand;
    "struct" #[cfg(feature = "hands")] engine_hands::HandState => HandState;
    "struct" #[cfg(feature = "hands")] engine_hands::HandTarget => HandTarget;
    "struct" #[cfg(feature = "hands")] engine_hands::HandCommand => HandCommand;
    "struct" #[cfg(feature = "hands")] engine_hands::Grabbable => Grabbable;
    "struct" #[cfg(feature = "hands")] engine_hands::HandGestures => HandGestures;
    "struct" #[cfg(feature = "hands")] engine_hands::HandGestureState => HandGestureState;
    "struct" #[cfg(feature = "anim")] engine_anim::HandPose => HandPose;
    "struct" #[cfg(feature = "anim")] engine_anim::HandGrip => HandGrip;
    "struct" #[cfg(feature = "anim")] engine_anim::HandPoseState => HandPoseState;
    "struct" engine_xr::XrRig => XrRig;
    "struct" engine_xr::XrHand => XrHand;
    "struct" engine_xr::XrTracked => XrTracked;
    // Eye gaze (decision 0990): the game registers a `GazeFn` with `EngineBuilder::eye_gaze`
    // (feature `xr`); the watch and the script are for its tests.
    "struct" engine_xr::gaze::Gaze => Gaze;
    "enum" engine_xr::gaze::GazeStatus => GazeStatus;
    "type" engine_xr::gaze::GazeFn => GazeFn;
    "struct" engine_xr::gaze::GazeOut => GazeOut;
    "struct" engine_xr::gaze::GazeWatch => GazeWatch;
    "struct" engine_xr::gaze::GazeScript => GazeScript;
    // Ground (decision 0851): the core seams, so a game links no ground module. The
    // components that a scene file holds come with `terrain` and `cells`.
    "struct" engine_core::ground::GroundAccess => GroundAccess;
    "struct" engine_core::ground::GroundPoint => GroundPoint;
    "struct" engine_core::ground::GroundStrip => GroundStrip;
    "struct" engine_core::ground::GroundFaces => GroundFaces;
    "struct" engine_core::ground::GroundEdit => GroundEdit;
    "enum" engine_core::ground::GroundEditMode => GroundEditMode;
    "struct" engine_core::ground::GroundRead => GroundRead;
    "struct" engine_core::ground::GroundRect => GroundRect;
    "struct" engine_core::ground::GroundChanges => GroundChanges;
    "struct" engine_core::ground::GroundLog => GroundLog;
    "const" engine_core::ground::NO_GROUND => NO_GROUND;
    "struct" engine_core::ground::GroundStoreAccess => GroundStoreAccess;
    "struct" engine_core::ground::StoreEdit => StoreEdit;
    "enum" engine_core::ground::StoreEditMode => StoreEditMode;
    "struct" #[cfg(feature = "terrain")] engine_terrain::Terrain => Terrain;
    "struct" #[cfg(feature = "terrain")] engine_terrain::TerrainTiles => TerrainTiles;
    "struct" #[cfg(feature = "cells")] engine_cells::StreamAnchor => StreamAnchor;
    // Bodies and view (decision 0852).
    "struct" engine_core::spatial::Camera => Camera;
    "struct" engine_core::frame::ViewScale => ViewScale;
    "fn" engine_core::frame::view_scale => view_scale;
    "fn" engine_core::frame::point_of => point_of;
    "struct" engine_core::frame::CellPoint => CellPoint;
    "fn" engine_core::frame::raycast => raycast;
    "struct" engine_core::module::RayFilter => RayFilter;
    "struct" engine_core::module::RayHit => RayHit;
    "struct" engine_core::module::TileCell => TileCell;
    "struct" engine_core::bodies::BodyAccess => BodyAccess;
    "struct" engine_core::bodies::BodyProbe => BodyProbe;
    "struct" engine_core::bodies::BodyForces => BodyForces;
    "struct" #[cfg(feature = "physics")] engine_physics::components::RigidBody => RigidBody;
    "enum" #[cfg(feature = "physics")] engine_physics::components::BodyKind => BodyKind;
    "struct" #[cfg(feature = "physics")] engine_physics::components::Collider => Collider;
    "enum" #[cfg(feature = "physics")] engine_physics::components::ColliderShape => ColliderShape;
    "struct" #[cfg(feature = "physics")] engine_physics::components::CollisionLayers => CollisionLayers;
    "struct" #[cfg(feature = "physics")] engine_physics::components::ExternalImpulse => ExternalImpulse;
    "struct" #[cfg(feature = "physics")] engine_physics::GameBody => GameBody;
    "struct" #[cfg(feature = "physics")] engine_physics::BodyState => BodyState;
    "struct" #[cfg(feature = "physics")] engine_physics::Contact => Contact;
    "enum" #[cfg(feature = "physics")] engine_physics::Target => Target;
    "struct" #[cfg(feature = "physics")] engine_physics::QueryOptions => QueryOptions;
    "struct" #[cfg(feature = "physics")] engine_physics::Hit => QueryHit;
    "fn" #[cfg(feature = "physics")] engine_physics::add_body => add_body;
    "fn" #[cfg(feature = "physics")] engine_physics::remove_body => remove_body;
    "fn" #[cfg(feature = "physics")] engine_physics::body_state => body_state;
    "fn" #[cfg(feature = "physics")] engine_physics::body_contacts => body_contacts;
    "fn" #[cfg(feature = "physics")] engine_physics::set_body_velocity => set_body_velocity;
    "fn" #[cfg(feature = "physics")] engine_physics::set_body_pose => set_body_pose;
    "fn" #[cfg(feature = "physics")] engine_physics::push_body => push_body;
    "fn" #[cfg(feature = "physics")] engine_physics::overlap => overlap;
    "fn" #[cfg(feature = "physics")] engine_physics::shape_cast => shape_cast;
    "fn" #[cfg(feature = "physics")] engine_physics::raycast_all => raycast_all;
    "fn" #[cfg(feature = "physics")] engine_physics::raycast_first => raycast_first;
    // Water (decision 0853): the core seam; with `fluid`, the components and the ledger.
    "struct" engine_core::module::FluidAccess => FluidAccess;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidField => FluidField;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidCells => FluidCells;
    "enum" #[cfg(feature = "fluid")] engine_fluid::FluidGround => FluidGround;
    "enum" #[cfg(feature = "fluid")] engine_fluid::FluidEdges => FluidEdges;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidSource => FluidSource;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidSink => FluidSink;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidBlock => FluidBlock;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidLedger => FluidLedger;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidLedgerField => FluidLedgerField;
    "struct" #[cfg(feature = "fluid")] engine_fluid::FluidLedgerType => FluidLedgerType;
    "struct" #[cfg(feature = "fluid")] engine_fluid::fine::FluidFine => FluidFine;
    "struct" #[cfg(feature = "fluid")] engine_fluid::fine::FluidFocus => FluidFocus;
    "struct" #[cfg(feature = "fluid")] engine_fluid::fine::FluidFocusKeep => FluidFocusKeep;
    "struct" #[cfg(feature = "fluid")] engine_fluid::air::FluidAir => FluidAir;
    "struct" #[cfg(feature = "fluid")] engine_fluid::bodies::FluidVolume => FluidVolume;
    "struct" #[cfg(feature = "fluid")] engine_fluid::bodies::FluidSwim => FluidSwim;
    "struct" #[cfg(feature = "fluid")] engine_fluid::bodies::FluidIgnore => FluidIgnore;
    "struct" #[cfg(feature = "fluid")] engine_fluid::draw::FluidSurface => FluidSurface;
    // Sky and weather (decision 0854).
    "struct" engine_core::sky::Sky => Sky;
    "enum" engine_core::sky::SkyKind => SkyKind;
    "struct" engine_core::time::TimeControl => TimeControl;
    "struct" engine_core::time::TimeLimits => TimeLimits;
    "struct" engine_core::time::WhilePaused => WhilePaused;
    "struct" engine_core::time::TimeSpeed => TimeSpeed;
    "struct" engine_core::spatial::SkyLight => SkyLight;
    "struct" engine_core::clouds::Clouds => Clouds;
    "struct" engine_core::clouds::Precipitation => Precipitation;
    "enum" engine_core::clouds::PrecipitationKind => PrecipitationKind;
    "struct" engine_core::weather::WeatherAccess => WeatherAccess;
    "struct" engine_core::weather::WorldWeatherAccess => WorldWeatherAccess;
    "struct" engine_core::weather::WeatherSample => WeatherSample;
    "enum" engine_core::weather::WeatherQuantity => WeatherQuantity;
    "struct" engine_core::weather::WeatherRect => WeatherRect;
    "enum" engine_core::weather::WeatherArea => WeatherArea;
    "type" engine_core::weather::WeatherValues => WeatherValues;
    "fn" engine_core::weather::values_from_units => weather_values;
    "struct" #[cfg(feature = "weather")] engine_weather::Weather => Weather;
    "struct" #[cfg(feature = "weather")] engine_weather::WeatherSize => WeatherSize;
    "struct" #[cfg(feature = "weather")] engine_weather::WeatherOrigin => WeatherOrigin;
    "struct" #[cfg(feature = "weather")] engine_weather::WeatherState => WeatherState;
    "struct" #[cfg(feature = "weather")] engine_weather::WeatherWatch => WeatherWatch;
    "struct" #[cfg(feature = "weather")] engine_weather::globe::WorldWeather => WorldWeather;
    "struct" #[cfg(feature = "weather")] engine_weather::globe::WorldWeatherState => WorldWeatherState;
    // Plants and other scattered things (decision 0855).
    "struct" engine_core::module::ScatterAccess => ScatterAccess;
    "struct" engine_core::module::ScatterPlant => ScatterPlant;
    "struct" engine_core::module::ScatterFilter => ScatterFilter;
    "struct" engine_core::module::ScatterRowView => ScatterRowView;
    "struct" #[cfg(feature = "scatter")] engine_scatter::Scatter => Scatter;
    "struct" #[cfg(feature = "scatter")] engine_scatter::ScatterItem => ScatterItem;
    "enum" #[cfg(feature = "scatter")] engine_scatter::ScatterSurface => ScatterSurface;
    "struct" #[cfg(feature = "scatter")] engine_scatter::ScatterClimate => ScatterClimate;
    "struct" #[cfg(feature = "scatter")] engine_scatter::ScatterState => ScatterState;
    "struct" #[cfg(feature = "scatter")] engine_scatter::ScatterStage => ScatterStage;
    "struct" #[cfg(feature = "scatter")] engine_scatter::StageRule => StageRule;
    "struct" #[cfg(feature = "scatter")] engine_scatter::ScatterPiece => ScatterPiece;
    // Sound (decision 0856). Playing one is an effect, not state: it changes no hash.
    "struct" #[cfg(feature = "audio")] engine_audio::SoundRequest => SoundRequest;
    "fn" #[cfg(feature = "audio")] engine_audio::play_sound => play_sound;
    "fn" #[cfg(feature = "audio")] engine_audio::stop_sound => stop_sound;
    "struct" #[cfg(feature = "audio")] engine_audio::SoundCues => SoundCues;
    "struct" #[cfg(feature = "audio")] engine_audio::SoundCue => SoundCue;
    "enum" #[cfg(feature = "audio")] engine_audio::SoundWhen => SoundWhen;
    "struct" #[cfg(feature = "audio")] engine_audio::SoundVariants => SoundVariants;
    "struct" #[cfg(feature = "audio")] engine_audio::SoundSpatial => SoundSpatial;
    "enum" #[cfg(feature = "audio")] engine_audio::Rolloff => Rolloff;
    "struct" #[cfg(feature = "audio")] engine_audio::SoundBus => SoundBus;
    // Playing with others (decision 0817): the game registers a function with
    // `EngineBuilder::sessions`; `NetPlayers` is who plays, as the shared world knows it.
    "struct" #[cfg(feature = "netplay")] engine_net::Session => Session;
    "type" #[cfg(feature = "netplay")] engine_net::SessionFn => SessionFn;
    "type" #[cfg(feature = "netplay")] engine_net::MakeSessionFn => MakeSessionFn;
    "struct" #[cfg(feature = "netplay")] engine_net::SessionOptions => SessionOptions;
    "enum" #[cfg(feature = "netplay")] engine_net::SessionPhase => SessionPhase;
    "enum" #[cfg(feature = "netplay")] engine_net::SessionNews => SessionNews;
    "struct" #[cfg(feature = "netplay")] engine_net::SessionPlayer => SessionPlayer;
    "enum" #[cfg(feature = "netplay")] engine_net::HostAt => HostAt;
    "enum" #[cfg(feature = "netplay")] engine_net::JoinAt => JoinAt;
    "struct" #[cfg(feature = "netplay")] engine_net::stream::StreamSpec => StreamSpec;
    "enum" #[cfg(feature = "netplay")] engine_net::stream::StreamKind => StreamKind;
    "struct" #[cfg(feature = "netplay")] engine_net::NetPlayers => NetPlayers;
}

/// The game's `main`: every `sproutyard` command (`run`, `op`, `ops`, `mcp`, `docs`, `window`,
/// `bench`, ...) with the game's modules and operations added through `engine`.
///
/// ```no_run
/// use engine_sdk::{Counting, Engine};
///
/// #[global_allocator]
/// static ALLOC: Counting = Counting;
///
/// fn main() -> std::process::ExitCode {
///     match Engine::builder().build() {
///         Ok(engine) => engine_sdk::run(engine),
///         Err(e) => {
///             eprintln!("{e}");
///             std::process::ExitCode::FAILURE
///         }
///     }
/// }
/// ```
pub fn run(engine: Engine) -> ExitCode {
    engine_cli::main_with(engine)
}
