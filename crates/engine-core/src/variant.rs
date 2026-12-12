//! The build variant of a shipped game (SHP-6, decision 0618).

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Which variant of a game this run is (`release`, `demo`, `dev` or any name the game's
/// `package.variants` gives). A packaged variant's host puts it in the world before the first
/// tick, from the package's manifest; a run from the game folder has none. A script reads it
/// with `engine.resource("BuildVariant")`. Session peers carry the name and refuse a peer of
/// another variant.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct BuildVariant {
    /// The variant's name.
    pub name: String,
    /// The number the variant's `constant` gives (a level cap, a price): 0 when it gives none.
    pub constant: f64,
}
