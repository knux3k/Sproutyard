//! The climate seam (package WLD-18, decision 0582): how weather and scatter read the climate
//! of a world recipe without depending on the terrain module that owns it.
//!
//! The terrain module inserts [`ClimateAccess`] when a ground has a `WorldRecipe`; readers
//! look it up and call its plain functions. No resource, no climate: readers then behave as
//! they did before recipes. The resource is a table of function pointers, not simulation
//! state: it is not in the scene, the schema or the hash.
//!
//! Positions are world metres. A flat recipe reads X and Z; a round one the direction from
//! the planet's centre.

use bevy_ecs::prelude::*;

/// What a world recipe says about a place: its ground as the recipe made it (not its edits).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClimateSample {
    /// Height above the recipe's sea, metres.
    pub height_m: f64,
    pub slope_deg: f64,
    /// Warmth at that height, degrees C.
    pub warm_c: f64,
    /// Wetness the usual wind leaves, thousandths.
    pub wet: f64,
    /// The recipe's climate index, or 255 for none.
    pub climate: u8,
    /// The surface layer, 0 to 3.
    pub layer: u8,
}

/// The climate at a world position, or `None` where no recipe covers it.
pub type ClimateAtFn = fn(&World, [f64; 3]) -> Option<ClimateSample>;
/// Whether the recipe's scatter rule `rule` lets a copy stand at a world position; `None`
/// when no recipe has that rule.
pub type ClimateKeepFn = fn(&World, &str, [f64; 3]) -> Option<bool>;

/// The climate's functions, filled by the terrain module. Not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct ClimateAccess {
    pub at: ClimateAtFn,
    pub keep: ClimateKeepFn,
}
