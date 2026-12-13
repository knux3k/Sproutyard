//! What the physics world holds right now, as plain numbers (package PHY-6, decision 0478):
//! the data behind `observe_physics`. Reading changes nothing and is not hashed.
//!
//! Ownership: [`PhysicsStats`] owns its few vectors; the Rapier world is only borrowed.

/// One body's load: what its solver work scales with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyLoad {
    /// Scene id, or the game body's key when `game` is set.
    pub id: u64,
    pub game: bool,
    pub awake: bool,
    /// Pairs of colliders touching it.
    pub pairs: u32,
    /// Contact points of those pairs.
    pub points: u32,
    pub joints: u32,
}

impl BodyLoad {
    /// The score bodies are ranked by: Rapier does one constraint row per contact point and
    /// about two per joint, so this tracks solver cost far better than the body count.
    pub fn cost(&self) -> u32 {
        self.points + 2 * self.joints
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhysicsStats {
    pub two_d: bool,
    pub dynamic: u32,
    pub awake: u32,
    pub kinematic: u32,
    pub fixed: u32,
    /// Groups of dynamic bodies that touch or are joined (a sleeping group is one island).
    pub islands: u32,
    pub awake_islands: u32,
    pub pairs: u32,
    pub points: u32,
    pub joints: u32,
    /// The costliest bodies by [`BodyLoad::cost`], then lowest id; at most the number asked for.
    pub top: Vec<BodyLoad>,
}

/// The numbers physics steps with now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Applied {
    pub substeps: u32,
    pub pgs_iterations: u32,
    pub sleep_speed: f32,
    pub sleep_time: f32,
}

/// Orders `loads` by cost (highest first), then id, and keeps `n`.
pub(crate) fn keep_top(mut loads: Vec<BodyLoad>, n: usize) -> Vec<BodyLoad> {
    loads.retain(|l| l.cost() > 0);
    loads.sort_by(|a, b| {
        b.cost()
            .cmp(&a.cost())
            .then(a.game.cmp(&b.game))
            .then(a.id.cmp(&b.id))
    });
    loads.truncate(n);
    loads
}
