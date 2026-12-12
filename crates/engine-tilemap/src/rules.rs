//! Animated tiles and automatic edge tiles (decision 0446, package TWO-4): the optional
//! [`TileRules`] component beside a `TileMap`.
//!
//! Both rules change only which tile of the tileset a cell draws. The rows, the palette and
//! the colliders stay as written, so a map without rules builds exactly what it did before.
//!
//! - [`TileAnim`]: a palette symbol cycles through a list of tiles by game time (ticks that
//!   ran unpaused), one step every `ticks` ticks. Nothing is saved for it: the frame is a
//!   function of the tick.
//! - [`EdgeRule`]: cells of a symbol pick a tile from 16 by which of their four neighbours
//!   join them (bit 1 north, 2 east, 4 south, 8 west), so a map is written as one symbol
//!   and the borders draw themselves. When a symbol has both rules, the edge rule wins.
//!
//! Ownership: [`RuleSet`] borrows the component for one rebuild and holds two small
//! lookup tables; it owns no heap data of its own beyond the join tables.

use crate::TileMap;
use crate::build::{Size, cell_byte, cells};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Most frames in one animation.
pub const MAX_FRAMES: usize = 256;

/// A tile that changes with game time.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct TileAnim {
    /// The palette symbol that animates (its own `tile` is shown in no frame: the frames
    /// below replace it; flips and flags stay).
    pub symbol: String,
    /// Tile numbers in the tileset, in order.
    pub tiles: Vec<u32>,
    /// Ticks each frame shows at game speed 1 (at least 1).
    pub ticks: u32,
}

/// Picks the tile of a cell from its neighbours.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct EdgeRule {
    /// The palette symbol this rule draws.
    pub symbol: String,
    /// Symbols that count as joined neighbours; empty means the symbol itself only.
    pub joins: String,
    /// Whether the outside of the map counts as joined (so a level's border draws closed).
    pub outside: bool,
    /// Sixteen tile numbers indexed by the neighbour mask: 1 north joined, 2 east, 4 south,
    /// 8 west. Index 0 is the lone tile, 15 the one with all four neighbours.
    pub tiles: Vec<u32>,
}

/// Animated tiles and edge rules of one map.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct TileRules {
    pub animations: Vec<TileAnim>,
    pub edges: Vec<EdgeRule>,
}

const NONE: u8 = u8::MAX;

/// A checked [`TileRules`] turned into lookups by cell byte.
#[derive(Debug)]
pub struct RuleSet<'a> {
    rules: Option<&'a TileRules>,
    anim: [u8; 128],
    edge: [u8; 128],
    /// Per edge rule: which cell bytes join it.
    joins: Vec<[bool; 128]>,
}

impl<'a> RuleSet<'a> {
    /// No rules: every cell draws its palette tile.
    pub fn none() -> RuleSet<'static> {
        RuleSet {
            rules: None,
            anim: [NONE; 128],
            edge: [NONE; 128],
            joins: Vec::new(),
        }
    }

    /// Checks `rules` against the map's palette. Every message names the entry it is about.
    pub fn new(map: &TileMap, rules: Option<&'a TileRules>) -> Result<Self, String> {
        let Some(r) = rules else {
            return Ok(RuleSet::none());
        };
        let mut set = RuleSet::none();
        set.rules = Some(r);
        let listed = |s: &str| map.palette.iter().any(|k| k.symbol == s);
        let byte = |s: &str| match s.as_bytes() {
            [b] if cell_byte(*b) && *b < 128 => Some(*b),
            _ => None,
        };
        if r.animations.len() > 254 || r.edges.len() > 254 {
            return Err("`TileRules` holds at most 254 animations and 254 edge rules".into());
        }
        for (i, a) in r.animations.iter().enumerate() {
            let Some(b) = byte(&a.symbol).filter(|_| listed(&a.symbol)) else {
                return Err(format!(
                    "TileRules animation {i}: symbol {:?} is not a palette symbol",
                    a.symbol
                ));
            };
            if a.tiles.is_empty() || a.tiles.len() > MAX_FRAMES {
                return Err(format!(
                    "TileRules animation {i}: `tiles` holds 1 to {MAX_FRAMES} tile numbers, not {}",
                    a.tiles.len()
                ));
            }
            if a.ticks == 0 {
                return Err(format!("TileRules animation {i}: `ticks` must be at least 1"));
            }
            if set.anim[b as usize] != NONE {
                return Err(format!(
                    "TileRules animation {i}: symbol {:?} is animated twice",
                    a.symbol
                ));
            }
            set.anim[b as usize] = i as u8;
        }
        for (i, e) in r.edges.iter().enumerate() {
            let Some(b) = byte(&e.symbol).filter(|_| listed(&e.symbol)) else {
                return Err(format!(
                    "TileRules edge rule {i}: symbol {:?} is not a palette symbol",
                    e.symbol
                ));
            };
            if e.tiles.len() != 16 {
                return Err(format!(
                    "TileRules edge rule {i}: `tiles` holds 16 tile numbers (one per neighbour mask), not {}",
                    e.tiles.len()
                ));
            }
            if set.edge[b as usize] != NONE {
                return Err(format!(
                    "TileRules edge rule {i}: symbol {:?} has two rules",
                    e.symbol
                ));
            }
            let mut joined = [false; 128];
            if e.joins.is_empty() {
                joined[b as usize] = true;
            }
            for j in e.joins.bytes() {
                if !cell_byte(j) || j >= 128 {
                    return Err(format!(
                        "TileRules edge rule {i}: `joins` must be printable ASCII"
                    ));
                }
                joined[j as usize] = true;
            }
            set.edge[b as usize] = i as u8;
            set.joins.push(joined);
        }
        Ok(set)
    }

    /// True when some symbol cycles tiles.
    pub fn has_animations(&self) -> bool {
        self.rules.is_some_and(|r| !r.animations.is_empty())
    }

    /// True when some symbol picks its tile from its neighbours.
    pub fn has_edges(&self) -> bool {
        self.rules.is_some_and(|r| !r.edges.is_empty())
    }

    /// A number that changes exactly when some animation shows another frame at game tick
    /// `tick` (0 without animations).
    pub fn phase(&self, tick: u64) -> u64 {
        let Some(r) = self.rules else { return 0 };
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for a in &r.animations {
            h ^= frame(a, tick) as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h | 1
    }

    /// True when the chunk holds a cell of an animated symbol.
    pub fn chunk_animated(&self, rows: &[String], size: Size, cx: usize, cy: usize) -> bool {
        self.has_animations()
            && cells(rows, size, cx, cy)
                .any(|(_, _, b)| self.anim.get(b as usize).is_some_and(|i| *i != NONE))
    }

    /// The tile number cell `(x, y)` with byte `b` draws: its palette tile, or the animation
    /// frame or neighbour tile a rule gives it.
    pub fn tile(
        &self,
        palette_tile: u32,
        b: u8,
        at: (usize, usize),
        rows: &[String],
        size: Size,
        tick: u64,
    ) -> u32 {
        let Some(r) = self.rules else {
            return palette_tile;
        };
        if let Some(rule) = self.edge.get(b as usize).filter(|i| **i != NONE).and_then(|i| {
            let i = *i as usize;
            r.edges.get(i).zip(self.joins.get(i))
        }) {
            let (rule, joins) = rule;
            let (x, y) = at;
            let joined = |dx: isize, dy: isize| {
                let (nx, ny) = (x.checked_add_signed(dx), y.checked_add_signed(dy));
                match (nx, ny) {
                    (Some(nx), Some(ny)) if nx < size.width && ny < size.height => rows
                        .get(ny)
                        .and_then(|row| row.as_bytes().get(nx))
                        .is_some_and(|nb| joins.get(*nb as usize).copied().unwrap_or(false)),
                    _ => rule.outside,
                }
            };
            let mask = usize::from(joined(0, -1))
                | usize::from(joined(1, 0)) << 1
                | usize::from(joined(0, 1)) << 2
                | usize::from(joined(-1, 0)) << 3;
            return rule.tiles.get(mask).copied().unwrap_or(palette_tile);
        }
        if let Some(a) = self
            .anim
            .get(b as usize)
            .filter(|i| **i != NONE)
            .and_then(|i| r.animations.get(*i as usize))
        {
            return a.tiles.get(frame(a, tick)).copied().unwrap_or(palette_tile);
        }
        palette_tile
    }
}

/// The frame index of an animation at game tick `tick`.
fn frame(a: &TileAnim, tick: u64) -> usize {
    let n = a.tiles.len().max(1) as u64;
    ((tick / u64::from(a.ticks.max(1))) % n) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TileKind, TileLayer, TileSize};
    use engine_core::spatial::{Color, Vec2};

    fn kind(s: &str) -> TileKind {
        TileKind {
            symbol: s.into(),
            tile: 0,
            solid: false,
            one_way: false,
            flip_x: false,
            flip_y: false,
        }
    }

    fn map() -> TileMap {
        TileMap {
            tileset: "builtin:white".into(),
            tile_size: TileSize { width: 1, height: 1 },
            cell_size: Vec2 { x: 1.0, y: 1.0 },
            depth: 0.0,
            color: Color::default(),
            palette: vec![kind("#"), kind("~")],
            layers: vec![TileLayer {
                rows: vec![],
                layer: 0,
            }],
        }
    }

    fn rules() -> TileRules {
        TileRules {
            animations: vec![TileAnim {
                symbol: "~".into(),
                tiles: vec![10, 11, 12],
                ticks: 4,
            }],
            edges: vec![EdgeRule {
                symbol: "#".into(),
                joins: String::new(),
                outside: false,
                tiles: (100..116).collect(),
            }],
        }
    }

    #[test]
    fn animation_steps_by_ticks_and_wraps() {
        let m = map();
        let r = rules();
        let set = RuleSet::new(&m, Some(&r)).unwrap();
        let rows = vec!["~".to_string()];
        let size = Size { width: 1, height: 1 };
        let at = |t| set.tile(0, b'~', (0, 0), &rows, size, t);
        assert_eq!([at(0), at(3), at(4), at(8), at(12)], [10, 10, 11, 12, 10]);
        assert_ne!(set.phase(3), set.phase(4));
        assert_eq!(set.phase(0), set.phase(3));
    }

    #[test]
    fn edge_mask_follows_the_neighbours() {
        let m = map();
        let r = rules();
        let set = RuleSet::new(&m, Some(&r)).unwrap();
        let rows: Vec<String> = ["###", ".#.", "..."].iter().map(|s| s.to_string()).collect();
        let size = Size { width: 3, height: 3 };
        let tile = |x, y| set.tile(0, b'#', (x, y), &rows, size, 0);
        // The middle of the top row joins east, west and south.
        assert_eq!(tile(1, 0), 100 + (2 | 4 | 8));
        // The top-left corner joins east only; the outside does not count.
        assert_eq!(tile(0, 0), 100 + 2);
        // The stem joins north only.
        assert_eq!(tile(1, 1), 100 + 1);
    }

    #[test]
    fn bad_rules_are_named() {
        let m = map();
        let mut r = rules();
        r.edges[0].tiles.pop();
        assert!(
            RuleSet::new(&m, Some(&r))
                .unwrap_err()
                .contains("16 tile numbers")
        );
        let mut r = rules();
        r.animations[0].symbol = "?".into();
        assert!(
            RuleSet::new(&m, Some(&r))
                .unwrap_err()
                .contains("not a palette symbol")
        );
    }
}
