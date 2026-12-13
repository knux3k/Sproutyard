//! Template `village` (decision 0748): a top-down role-playing game on tile maps. A town with
//! a villager on the left, a field of herbs on the right: talk, fetch, come back and talk
//! again. 2D, built on the kits `dialogue` (the conversation), `quests` (the three steps) and
//! `menus`. The ground and the hedges are two `TileMap` entities; the player walks tile by tile.
//!
//! C view: the level is a `Vec<String>` of text rows, one byte a tile, indexed `[y][x]`; the
//! generator owns it and the shared code only borrows it as `&[String]`. Legend: `#` hedge or
//! house, `.` grass, `P` where you start, `V` the villager, `*` a herb.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, TOP, colors, entity, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub static DEF: TemplateDef = TemplateDef {
    name: "village",
    describe: "Top-down role-playing game on tile maps: talk to the villager, fetch what they ask for\nfrom the field and bring it back.",
    means: "2D tile-map RPG: talk, fetch, return",
    verb: "gather the",
    keywords: &[
        "rpg",
        "role-playing",
        "roleplaying",
        "village",
        "villager",
        "town",
        "quest",
        "npc",
        "fetch",
        "farm",
    ],
    views: &[View::TwoD],
    kits: &["menus", "dialogue", "quests"],
    goal: "the autopilot talks to the villager, takes the quest, gathers every pickup and talks again",
    deaths: &[],
    controls: "Arrows or WASD walk; walking into the villager talks. Space or pad South goes on in a conversation; arrows or the d-pad and Enter pick an answer. R restarts after a win. F1 toggles the autopilot.",
    readme: "\n## The village\n\nThe map legend: `#` hedge or house, `.` grass, `P` where you start, `V` the villager, `*` a pickup. The town is on the left and the field on the right; the hedge between them has a gate. The ground and the hedges are two `TileMap` entities spawned by the script; the player walks tile by tile. What the villager says is the text `TALK` in `game.ts` (the `dialogue` kit's format, `scenes/kits/dialogue/dialogue.ts`): conditions on `accepted`, `herbs` and `handed` choose the line. The three steps of the quest (talk, gather, return) are the `quests` kit's (`QUEST` in CONFIG).\n",
    // Nothing on the map chases or hurts the player.
    enemy_mark: '\0',
    sfx: &[("pickup", "coin"), ("talk", "jump"), ("accepted", "power-up"), ("won", "win")],
    counts: Some(counts),
    script: include_str!("game.ts"),
    slots,
    actions: &[
        (
            "move_y",
            &[
                ("key:KeyW", 1.0),
                ("key:KeyS", -1.0),
                ("key:ArrowUp", 1.0),
                ("key:ArrowDown", -1.0),
                ("axis:LeftStickY", 1.0),
            ],
        ),
        ("dialogue.next", &[("key:Space", 1.0), ("pad:South", 1.0)]),
    ],
    level,
    config,
    scene,
    proof_ticks,
};

static SLOTS: [Slot; 5] = [
    Slot::new("player", TOP, "a small brave traveller", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("pickup", TOP, "a bunch of healing herbs", [0.4, 0.9, 0.4], Guess::Reader),
    Slot::new("villager", TOP, "a friendly old villager", [1.0, 0.8, 0.4], Guess::Text("a friendly old villager")),
    Slot::new(
        "wall",
        SlotKind::Tile { seen: "from directly above" },
        "a dense green hedge",
        [0.2, 0.45, 0.25],
        Guess::Theme(5),
    ),
    Slot::new(
        "ground",
        SlotKind::Tile { seen: "from directly above" },
        "short meadow grass",
        [0.42, 0.58, 0.34],
        Guess::Theme(6),
    ),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

/// Pickups a village has unless the brief sets `pickup_count`; there are no enemies.
fn counts(size: Size, difficulty: Difficulty) -> (usize, usize) {
    let base = match difficulty {
        Difficulty::Easy => 3,
        Difficulty::Normal => 5,
        Difficulty::Hard => 7,
    };
    (base + usize::from(size == Size::Large), 0)
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    village(seed, brief.size, brief.difficulty, brief.pickup_count.map(|n| n as usize))
}

/// Columns of town inside the fence, from column 1.
const TOWN: usize = 9;

fn dims(size: Size) -> (usize, usize) {
    match size {
        Size::Small => (23, 13),
        Size::Medium => (29, 15),
        Size::Large => (35, 17),
    }
}

/// Tiles reachable from `from` on foot (hedges and the villager block), row by row.
fn reach(g: &[Vec<u8>], from: (usize, usize)) -> Vec<Vec<bool>> {
    let (w, h) = (g[0].len(), g.len());
    let mut seen = vec![vec![false; w]; h];
    let mut queue = VecDeque::from([from]);
    seen[from.1][from.0] = true;
    while let Some((x, y)) = queue.pop_front() {
        for (nx, ny) in [(x + 1, y), (x.wrapping_sub(1), y), (x, y + 1), (x, y.wrapping_sub(1))] {
            if nx < w && ny < h && !seen[ny][nx] && !matches!(g[ny][nx], b'#' | b'V') {
                seen[ny][nx] = true;
                queue.push_back((nx, ny));
            }
        }
    }
    seen
}

fn open_tiles(g: &[Vec<u8>]) -> usize {
    g.iter().flatten().filter(|&&c| !matches!(c, b'#' | b'V')).count()
}

fn reached_tiles(seen: &[Vec<bool>]) -> usize {
    seen.iter().flatten().filter(|&&b| b).count()
}

/// The village, rows from the top: a town (houses, the villager and the start) inside a fence
/// with a two-tile gate, and a field of trees and herbs. Trees are placed only where every open
/// tile stays reachable, and herbs keep three tiles from each other, so a level can always
/// be finished.
pub(crate) fn village(seed: u64, size: Size, difficulty: Difficulty, pickups: Option<usize>) -> Vec<String> {
    let (w, h) = dims(size);
    let mut g = vec![vec![b'#'; w]; h];
    for row in g.iter_mut().take(h - 1).skip(1) {
        for tile in row.iter_mut().take(w - 1).skip(1) {
            *tile = b'.';
        }
    }
    let mut rng = Rng::new(seed);
    // The fence after the town, with the gate on a row away from the corners.
    let fence = TOWN + 1;
    let gate = rng.range(3, (h - 5) as i64) as usize;
    for (y, row) in g.iter_mut().enumerate().take(h - 1).skip(1) {
        if y != gate && y != gate + 1 {
            row[fence] = b'#';
        }
    }
    // Houses of 3 by 2 tiles in the corners of the town; three of the four stand.
    let spots = [(2, 2), (6, 2), (2, h - 4), (6, h - 4)];
    let skip = rng.range(0, 3) as usize;
    for (i, &(x0, y0)) in spots.iter().enumerate() {
        if i == skip {
            continue;
        }
        for row in g.iter_mut().skip(y0).take(2) {
            for tile in row.iter_mut().skip(x0).take(3) {
                *tile = b'#';
            }
        }
    }
    let mid = h / 2;
    let start = (2, mid);
    g[start.1][start.0] = b'P';
    // The villager stands in the open middle of the town, with floor on every side.
    let villager = (6 + rng.range(0, 1) as usize, mid);
    g[villager.1][villager.0] = b'V';
    // Trees in the field, one at a time, kept only while nothing gets cut off.
    let density = match difficulty {
        Difficulty::Easy => 6,
        Difficulty::Normal => 9,
        Difficulty::Hard => 12,
    };
    let total = open_tiles(&g);
    let mut open = total;
    for y in 1..h - 1 {
        for x in fence + 1..w - 1 {
            // The tiles in front of the gate stay free.
            if g[y][x] != b'.' || (x <= fence + 2 && y + 1 >= gate && y <= gate + 2) || !rng.chance(density) {
                continue;
            }
            g[y][x] = b'#';
            open -= 1;
            if reached_tiles(&reach(&g, start)) != open {
                g[y][x] = b'.';
                open += 1;
            }
        }
    }
    // Herbs in the field, far from each other and from the gate.
    let n = pickups.unwrap_or_else(|| counts(size, difficulty).0);
    let mut placed: Vec<(usize, usize)> = vec![(fence, gate)];
    let mut gap = 3;
    for _ in 0..n {
        let mut put = None;
        for try_no in 0..400 {
            // After many misses the gap shrinks, so a small field still gets its herbs.
            if try_no > 0 && try_no % 100 == 0 && gap > 1 {
                gap -= 1;
            }
            let x = rng.range((fence + 2) as i64, (w - 2) as i64) as usize;
            let y = rng.range(1, (h - 2) as i64) as usize;
            if g[y][x] == b'.' && placed.iter().all(|&(px, py)| px.abs_diff(x) + py.abs_diff(y) >= gap) {
                put = Some((x, y));
                break;
            }
        }
        if let Some((x, y)) = put {
            g[y][x] = b'*';
            placed.push((x, y));
        }
    }
    g.into_iter().map(|r| String::from_utf8_lossy(&r).into_owned()).collect()
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let herbs = map.iter().flat_map(|r| r.bytes()).filter(|&b| b == b'*').count();
    // Tuned 2026-12-13 (decision 0748): a tile in 8 ticks is 7.5 tiles a second, and the
    // first town to the gate takes about two seconds. `tilePx` is the pixel size of a tile
    // image (the `Tile` recipes resize to 256).
    json!({
        "view": "2d", "playerStep": 8, "need": herbs, "tilePx": 256,
        "villager": "Elder", "title": brief.title,
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, _) = colors(brief);
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    let height = (h + 1.5).max((w + 1.0) * 9.0 / 16.0);
    ops.push(entity(
        1,
        "camera",
        json!({"Camera": {"clear_color": rgba(bg), "projection": {"Orthographic": {"far": 100.0, "height": height, "near": 0.1}}}, "Transform": transform(0.0, 0.0, 10.0)}),
    ));
    // The conversation's two panels, the `dialogue` kit's own (its `box` and `choices` prefabs
    // as plain entities with ids of their own, since prefab ids would clash with the shared
    // ones). The kit finds them by name and shows them while a conversation is open.
    let panel = json!({
        "accent": {"a": 1.0, "b": 0.2, "g": 0.72, "r": 1.0}, "background": {"a": 0.92, "b": 0.05, "g": 0.03, "r": 0.02},
        "face": "Fixed", "hover": {"a": 1.0, "b": 0.42, "g": 0.3, "r": 0.2}, "interactive": true, "max_distance": 0.0,
        "text_color": {"a": 1.0, "b": 1.0, "g": 0.95, "r": 0.92}, "widget": {"a": 1.0, "b": 0.24, "g": 0.17, "r": 0.12},
    });
    let with = |extra: Value| {
        let mut p = panel.clone(); // two panels share the look; each adds its own numbers
        if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        p
    };
    ops.push(entity(
        7,
        "dialogue box",
        json!({
            "Inactive": {},
            "UiContent": {"items": [
                {"height": 0.0, "id": "speaker", "span": 3, "widget": {"Label": {"align": "Left", "size": 0.04, "text": ""}}},
                {"height": 0.0, "id": "next", "span": 1, "widget": {"Button": {"action": "dialogue.next", "text": "NEXT"}}},
                {"height": 0.15, "id": "text", "span": 4, "widget": {"Label": {"align": "Left", "size": 0.0, "text": ""}}},
            ]},
            "UiNode": {"anchor": "Bottom", "layer": 2, "offset": {"x": 0.0, "y": -24.0}, "size": {"x": 1080.0, "y": 162.0}},
            "UiPanel": with(json!({"columns": 4, "gap": 0.014, "padding": 0.024, "size": {"x": 2.0, "y": 0.3}, "text_size": 0.036})),
        }),
    ));
    ops.push(entity(
        8,
        "dialogue choices",
        json!({
            "Inactive": {},
            "UiContent": {"items": [
                {"height": 0.0, "id": "c0", "span": 1, "widget": {"Button": {"action": "dialogue.choice.0", "text": ""}}},
            ]},
            "UiFocusLinks": {"first": "c0", "links": []},
            "UiFocusTrap": {"cancel_action": ""},
            "UiNode": {"anchor": "Bottom", "layer": 3, "offset": {"x": 0.0, "y": -198.0}, "size": {"x": 648.0, "y": 58.0}},
            "UiPanel": with(json!({"columns": 1, "gap": 0.012, "padding": 0.02, "size": {"x": 1.2, "y": 0.108}, "text_size": 0.034})),
        }),
    ));
}

/// Time for the autopilot to walk the whole field twice and talk twice.
fn proof_ticks(_brief: &Brief, map: &[String]) -> u64 {
    let tiles = (map.len() * map[0].len()) as u64;
    60 * 30 + tiles * 20
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(m: &[String], b: u8) -> usize {
        m.iter().flat_map(|r| r.bytes()).filter(|&x| x == b).count()
    }

    fn grid(m: &[String]) -> Vec<Vec<u8>> {
        m.iter().map(|r| r.as_bytes().to_vec()).collect()
    }

    #[test]
    fn same_seed_same_village() {
        let a = village(7, Size::Medium, Difficulty::Normal, None);
        assert_eq!(a, village(7, Size::Medium, Difficulty::Normal, None));
        assert_ne!(a, village(8, Size::Medium, Difficulty::Normal, None));
    }

    #[test]
    fn every_village_can_be_walked_and_has_its_pieces() {
        for seed in 1..60 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                for d in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
                    let m = village(seed, size, d, None);
                    let tag = format!("seed {seed} {size:?} {d:?}");
                    let (w, h) = dims(size);
                    assert_eq!(m.len(), h, "{tag}");
                    assert!(m.iter().all(|r| r.len() == w), "{tag}");
                    assert_eq!(count(&m, b'P'), 1, "{tag}");
                    assert_eq!(count(&m, b'V'), 1, "{tag}");
                    assert_eq!(count(&m, b'*'), counts(size, d).0, "{tag}: every herb placed");
                    let g = grid(&m);
                    let start = (2, h / 2);
                    assert_eq!(g[start.1][start.0], b'P', "{tag}");
                    // The villager has a free tile beside it to talk from.
                    let seen = reach(&g, start);
                    assert_eq!(reached_tiles(&seen), open_tiles(&g), "{tag}: ground cut off");
                    let (vx, vy) = (0..w)
                        .flat_map(|x| (0..h).map(move |y| (x, y)))
                        .find(|&(x, y)| g[y][x] == b'V')
                        .unwrap();
                    assert!(
                        [(vx + 1, vy), (vx - 1, vy), (vx, vy + 1), (vx, vy - 1)].iter().any(|&(x, y)| seen[y][x]),
                        "{tag}"
                    );
                    // The herbs are all in the field, past the fence.
                    for (y, row) in g.iter().enumerate() {
                        for (x, &c) in row.iter().enumerate() {
                            if c == b'*' {
                                assert!(x > TOWN + 1 && seen[y][x], "{tag}: herb at {x},{y}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_brief_can_set_the_herbs() {
        for n in [1, 4, 12] {
            let m = village(3, Size::Medium, Difficulty::Hard, Some(n));
            assert_eq!(count(&m, b'*'), n);
        }
    }
}
