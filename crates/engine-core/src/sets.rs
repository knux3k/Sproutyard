//! The engine's system sets inside each [`Stage`] (decision 0889). bevy orders systems that
//! have no order between them by the shape of the whole schedule, so one more system anywhere
//! could reorder the engine's own and change results. The sets below are chained, each holds
//! one group of engine systems, and every engine system is ordered inside its set, so the
//! engine's run order is fixed whatever a game adds. A game places its systems `.before` or
//! `.after` these sets; one that names no place runs after the last engine set of its stage.

use crate::module::Stage;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::{InternedSystemSet, NodeId};
use std::collections::{BTreeMap, BTreeSet};

/// The engine's systems of [`Stage::Input`], by group, in the order they run (decision 0889).
/// Each stage has such sets, chained, so a game's system never reorders the engine's: put a
/// game system `.before` or `.after` one to fix where it runs. A game system that names no
/// engine set and no other system runs after the stage's last engine set.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum InputSet {
    /// Input events to device and action state, rumble, game speed (`engine-input`).
    Devices,
    /// Setting buttons and their answers (`engine-settings`).
    Settings,
    /// Answers of the ask module (`engine-ask`).
    Ask,
    /// World widgets: pointers, taps, focus, bindings (`engine-ui3d`).
    Ui,
    /// The developer console (`engine-console`).
    Console,
}

/// The engine's systems of [`Stage::Script`] (decision 0889); see [`InputSet`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum ScriptSet {
    /// Game scripts (`engine-script`).
    Scripts,
}

/// The engine's systems of [`Stage::Logic`], by group, in the order they run (decision 0889);
/// see [`InputSet`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum LogicSet {
    /// The sun of `TimeOfDay`.
    Sky,
    /// Structures, then wind and blasts (`engine-physics`), before the step.
    Physics,
    /// Headset rig, hands and gestures, haptics (`engine-xr`, `engine-hands`).
    Hands,
    /// World panels follow their anchors (`engine-ui3d`).
    Ui,
    /// Job schedules (`engine-jobs-ts`).
    Jobs,
    /// Navigation agents (`engine-nav`).
    Nav,
    /// Paths and riders on them (`engine-path`).
    Path,
    /// Timelines (`engine-timeline`).
    Timeline,
    /// Tile maps (`engine-tilemap`).
    TileMap,
    /// Grid maps (`engine-tilemap`).
    GridMap,
    /// Ground edits and tiles (`engine-terrain`).
    Terrain,
    /// Fluids, floating bodies and swimmers (`engine-fluid`).
    Fluid,
    /// Built-in motion: random impulses, follow, integrate, tweens, race ghosts, sprite frames
    /// resolved.
    Motion,
    /// Slices of slow systems.
    Slow,
    /// Crowds (`engine-nav`).
    Crowd,
    /// Sprite animation.
    Sprites,
}

/// The engine's systems of [`Stage::Physics`] (decision 0889); see [`InputSet`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum PhysicsSet {
    /// The physics step and its write-back (`engine-physics`).
    Step,
}

/// The engine's systems of [`Stage::Effects`], by group, in the order they run (decision
/// 0889); see [`InputSet`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum EffectsSet {
    /// Sounds and music (`engine-audio`).
    Audio,
    /// Animation graphs and poses (`engine-anim`).
    Anim,
    /// The headset rig follows what it rides (`engine-xr`).
    Xr,
    /// Trails (`engine-line`).
    Line,
    /// Navigation areas probed after the step (`engine-nav`).
    Nav,
    /// Scatter cells (`engine-scatter`).
    Scatter,
    /// Race ghosts recorded.
    Ghosts,
}

/// The engine's systems of [`Stage::End`], in the order they run (decision 0889); see
/// [`InputSet`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum EndSet {
    /// Inactive entities forgotten.
    Active,
    /// This tick's ground edits cleared (`engine-terrain`).
    Terrain,
    /// The paused-tick count and the tick counter.
    Clock,
}

/// The engine's systems of a paused tick's last live pass (`LivePass::Effects`, decision
/// 0357), in the order they run (decision 0889).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[deny(missing_docs)]
pub enum LiveEffectsSet {
    /// Children of what live entities moved.
    Place,
    /// Animation of `WhilePaused` entities (`engine-anim`).
    Anim,
    /// The headset rig follows what it rides (`engine-xr`).
    Xr,
    /// Panels on `WhilePaused` entities follow them (`engine-ui3d`).
    Ui,
}

use EffectsSet as E;
use InputSet as I;
use LiveEffectsSet as V;
use LogicSet as L;

/// The sets of `Stage::Input`, in order.
const INPUT: [InputSet; 5] = [I::Devices, I::Settings, I::Ask, I::Ui, I::Console];
/// The sets of `Stage::Logic`, in order.
const LOGIC: [LogicSet; 16] = [
    L::Sky,
    L::Physics,
    L::Hands,
    L::Ui,
    L::Jobs,
    L::Nav,
    L::Path,
    L::Timeline,
    L::TileMap,
    L::GridMap,
    L::Terrain,
    L::Fluid,
    L::Motion,
    L::Slow,
    L::Crowd,
    L::Sprites,
];
/// The sets of `Stage::Effects`, in order.
const EFFECTS: [EffectsSet; 7] = [E::Audio, E::Anim, E::Xr, E::Line, E::Nav, E::Scatter, E::Ghosts];
/// The sets of `Stage::End`, in order.
const END: [EndSet; 3] = [EndSet::Active, EndSet::Terrain, EndSet::Clock];
/// The sets of `LivePass::Effects`, in order.
const LIVE: [LiveEffectsSet; 4] = [V::Place, V::Anim, V::Xr, V::Ui];

/// Every engine set, each with the set it belongs to, in run order inside that set.
fn engine_sets() -> Vec<(InternedSystemSet, InternedSystemSet)> {
    let mut sets = Vec::new();
    let mut inside = |of: InternedSystemSet, list: &[InternedSystemSet]| {
        sets.extend(list.iter().map(|s| (of, *s)));
    };
    inside(Stage::Input.intern(), &INPUT.map(|s| s.intern()));
    inside(Stage::Script.intern(), &[ScriptSet::Scripts.intern()]);
    inside(Stage::Logic.intern(), &LOGIC.map(|s| s.intern()));
    inside(Stage::Physics.intern(), &[PhysicsSet::Step.intern()]);
    inside(Stage::Effects.intern(), &EFFECTS.map(|s| s.intern()));
    inside(Stage::End.intern(), &END.map(|s| s.intern()));
    inside(crate::time::LivePass::Effects.intern(), &LIVE.map(|s| s.intern()));
    sets
}

/// Puts the engine's sets in their stages and chains them, in the order of decision 0889.
/// The links ignore deferred commands: the order adds no sync point of its own, so commands
/// apply where they did before the sets (bevy still applies them before an exclusive system
/// that follows a system with commands).
pub(crate) fn order_engine_sets(schedule: &mut Schedule) {
    let sets = engine_sets();
    for (i, &(of, set)) in sets.iter().enumerate() {
        schedule.configure_sets(set.in_set(of));
        if let Some(&(before_of, before)) = i.checked_sub(1).and_then(|j| sets.get(j))
            && before_of == of
        {
            schedule.configure_sets(set.after_ignore_deferred(before));
        }
    }
}

/// Each stage with its last engine set: where a game system that names no place goes after.
fn last_engine_sets() -> [(Stage, InternedSystemSet); 6] {
    [
        (Stage::Input, I::Console.intern()),
        (Stage::Script, ScriptSet::Scripts.intern()),
        (Stage::Logic, L::Sprites.intern()),
        (Stage::Physics, PhysicsSet::Step.intern()),
        (Stage::Effects, E::Ghosts.intern()),
        (Stage::End, EndSet::Clock.intern()),
    ]
}

/// Union-find root of `n`, with path halving.
fn root(parent: &mut BTreeMap<NodeId, NodeId>, mut n: NodeId) -> NodeId {
    while let Some(&p) = parent.get(&n) {
        if p == n {
            break;
        }
        let up = parent.get(&p).copied().unwrap_or(p);
        parent.insert(n, up);
        n = up;
    }
    n
}

fn join(parent: &mut BTreeMap<NodeId, NodeId>, a: NodeId, b: NodeId) {
    let (ra, rb) = (root(parent, a), root(parent, b));
    if ra != rb {
        parent.insert(ra.max(rb), ra.min(rb));
    }
}

/// Puts the systems and sets a game added to a stage with no place of their own after the
/// stage's last engine set (decision 0889). A game system or set is placed by the game when it,
/// or anything linked to it by an order or a set of the game's, is ordered against a stage, an
/// engine set or an engine system, or sits in an engine set; such a group is left as it is, so
/// this adds no cycle. A system whose function is used for more than one system is left as
/// well, because bevy can only order a function's systems all together.
pub(crate) fn place_free_systems(schedule: &mut Schedule) {
    let graph = schedule.graph();
    let sets = &graph.system_sets;
    let key = |s: InternedSystemSet| sets.get_key(s).map(NodeId::Set);
    let stages: Vec<(NodeId, InternedSystemSet)> = last_engine_sets()
        .into_iter()
        .filter_map(|(stage, last)| Some((key(stage.intern())?, last)))
        .collect();
    let engine: BTreeSet<NodeId> = engine_sets().into_iter().filter_map(|(_, s)| key(s)).collect();
    let stage_nodes: BTreeSet<NodeId> = stages.iter().map(|(n, _)| *n).collect();
    // Placed: the stages, the engine's sets and what is in them.
    let mut placed: BTreeSet<NodeId> = stage_nodes.union(&engine).copied().collect();
    let mut parent: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    for (from, to) in graph.dependency().graph().all_edges() {
        join(&mut parent, from, to);
    }
    for (set, child) in graph.hierarchy().graph().all_edges() {
        if engine.contains(&set) {
            placed.insert(child);
        } else if !stage_nodes.contains(&set) {
            join(&mut parent, set, child);
        }
    }
    let placed_roots: BTreeSet<NodeId> = placed.iter().map(|&n| root(&mut parent, n)).collect();
    // How many systems each function stands for.
    let functions: Vec<InternedSystemSet> = graph
        .systems
        .iter()
        .flat_map(|(_, system, _)| system.default_system_sets())
        .collect();
    // The stage of each game set and system, through the game's own sets.
    let mut stage_of: BTreeMap<NodeId, InternedSystemSet> = BTreeMap::new();
    let edges: Vec<(NodeId, NodeId)> = graph.hierarchy().graph().all_edges().collect();
    loop {
        let mut grew = false;
        for &(set, child) in &edges {
            let last = match stages.iter().find(|(n, _)| *n == set) {
                Some((_, last)) => Some(*last),
                None => stage_of.get(&set).copied(),
            };
            if let Some(last) = last
                && !stage_of.contains_key(&child)
            {
                stage_of.insert(child, last);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let mut free: Vec<(InternedSystemSet, InternedSystemSet)> = Vec::new();
    for (&node, &last) in &stage_of {
        let NodeId::System(k) = node else {
            continue;
        };
        if placed_roots.contains(&root(&mut parent, node)) {
            continue;
        }
        let own = graph
            .systems
            .get(k)
            .map(|s| s.system().default_system_sets())
            .unwrap_or_default();
        if let [target] = own[..]
            && functions.iter().filter(|f| **f == target).count() == 1
        {
            free.push((last, target));
        }
    }
    for (last, target) in free {
        schedule.configure_sets(last.before(target));
    }
}
