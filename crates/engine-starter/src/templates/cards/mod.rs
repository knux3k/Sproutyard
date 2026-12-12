//! Template `cards` (decision 0741): a card game on a board against the computer. Both sides
//! hold a hand of cards with a number on each of four edges. You place one card a turn on an
//! empty cell; every enemy card next to it whose facing edge is lower than the matching edge
//! of yours turns to your side. When the board is full, more cards on your side wins. The
//! deal is made from a seed and then searched, so every level is proven winnable against the
//! computer's rule, and the winning line (`plan`) is what the autopilot plays.
//!
//! C view: a card is `[u8; 4]` (north, east, south, west), the board two `[u8; 16]` arrays
//! (card index and side per cell) in a `Copy` struct, so the search copies a state by value
//! like a C struct passed by value; the only heap use is one move list per search node.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};

pub static DEF: TemplateDef = TemplateDef {
    name: "cards",
    describe: "Card game on a board, against the computer: place cards, turn the ones you outrank, hold more when the board is full.",
    means: "cards on a board: place a card, flip lower ones",
    verb: "outplay the computer and win the",
    keywords: &["card", "cards", "board game", "boardgame", "tabletop", "deck", "duel", "triad"],
    views: &[View::ThreeD],
    kits: &["menus"],
    goal: "the autopilot plays the searched winning line and ends with more cards than the computer",
    deaths: &[],
    controls: "WASD, arrows or the left stick move the cursor on the board; Q and E (or the pad shoulders) pick a card from your hand; Space, Enter or pad South places it. R starts again. F1 toggles the autopilot.",
    readme: "\n## Cards and rules\n\nThe map has one row per card: `*p3718` is one of yours with north 3, east 7, south 1, west 8; `*o` rows are the computer's. Your hand is on the left and the computer's on the right, all face up. You go first and then you take turns. A card you place turns every enemy card next to it whose edge facing yours is lower than your edge (strictly: a tie holds). Turned cards turn nothing further. When every cell is full the side with more cards on the board wins; a tie is a loss. `policy` in CONFIG is the computer's rule: `first` plays its first card on the first free cell (easy); `greedy` plays the move that turns most cards, ties to the lower card and then the lower cell (normal and hard). `plan` is the autopilot's line, a card of your hand and a cell (row times columns plus column) per turn: the search proved it wins against that rule.\n",
    enemy_mark: '\0',
    sfx: &[("place", "jump"), ("flip", "coin"), ("won", "win"), ("lost", "lose")],
    counts: None,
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
        ("card_prev", &[("key:KeyQ", 1.0), ("pad:LeftTrigger", 1.0)]),
        ("card_next", &[("key:KeyE", 1.0), ("pad:RightTrigger", 1.0)]),
        ("place", &[("key:Space", 1.0), ("key:Enter", 1.0), ("pad:South", 1.0)]),
    ],
    level,
    config,
    scene,
    proof_ticks,
};

const fn model(height_m: f64, max_triangles: u64) -> SlotKind {
    SlotKind::Model {
        height_m,
        max_triangles,
    }
}

// Two figures that sit at the sides of the table: you, and the computer's player.
static SLOTS: [Slot; 2] = [
    Slot::new("player", model(1.2, 6000), "a cheerful card player in a waistcoat", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("enemy", model(1.2, 6000), "a sly card shark with a top hat", [0.9, 0.3, 0.3], Guess::Reader),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

/// Ticks one turn takes in the script: the autopilot's pause, and the computer's.
const TURN_TICKS: u64 = 40;

/// Board columns, rows and the cards each side holds, by size: you hold the extra card when
/// the board has an odd number of cells.
fn shape(size: Size) -> (usize, usize) {
    match size {
        Size::Small => (3, 3),
        Size::Medium => (3, 4),
        Size::Large => (4, 4),
    }
}

/// The computer's rule (decision 0741): see `readme`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Policy {
    First,
    Greedy,
}

fn policy_of(d: Difficulty) -> Policy {
    match d {
        Difficulty::Easy => Policy::First,
        _ => Policy::Greedy,
    }
}

// ---------------------------------------------------------------------------------------
// The rules

const NONE: u8 = u8::MAX;
const MAX_CARDS: usize = 16;

/// The cards of a deal, yours first, then the computer's; a card is its four edges, in the
/// order north, east, south, west.
pub(crate) struct Deal {
    pub cols: usize,
    pub rows: usize,
    pub mine: usize,
    pub cards: Vec<[u8; 4]>,
}

/// One position: the card on each cell (index into the deal, `NONE` when empty), which side
/// it is on now (1 yours, 2 the computer's), and which cards have been played.
#[derive(Clone, Copy)]
struct State {
    cell: [u8; MAX_CARDS],
    side: [u8; MAX_CARDS],
    used: u32,
}

impl State {
    fn new() -> Self {
        State { cell: [NONE; MAX_CARDS], side: [0; MAX_CARDS], used: 0 }
    }
}

impl Deal {
    /// Cells next to `at`, as (cell, my edge, their edge) index pairs for north, east, south,
    /// west: my edge `k` faces their edge `(k + 2) % 4`.
    fn near(&self, at: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let (c, r) = (at % self.cols, at / self.cols);
        (0..4).filter_map(move |k| {
            let (dc, dr): (isize, isize) = [(0, -1), (1, 0), (0, 1), (-1, 0)][k];
            let nc = c.checked_add_signed(dc).filter(|&x| x < self.cols)?;
            let nr = r.checked_add_signed(dr).filter(|&x| x < self.rows)?;
            Some((nr * self.cols + nc, k))
        })
    }

    /// The cards `card` of `side` would turn on `at`.
    fn turns(&self, st: &State, side: u8, card: usize, at: usize) -> impl Iterator<Item = usize> + '_ {
        let (cell, owner) = (st.cell, st.side);
        let mine = self.cards[card];
        self.near(at).filter_map(move |(n, k)| {
            let other = cell[n];
            (other != NONE && owner[n] != side && mine[k] > self.cards[other as usize][(k + 2) % 4]).then_some(n)
        })
    }

    /// Plays `card` for `side` on `at` and returns how many cards turned.
    fn play(&self, st: &mut State, side: u8, card: usize, at: usize) -> usize {
        // At most four neighbours turn: a stack array, no allocation.
        let mut hit = [0usize; 4];
        let mut count = 0;
        for n in self.turns(st, side, card, at) {
            hit[count] = n;
            count += 1;
        }
        st.cell[at] = card as u8;
        st.side[at] = side;
        st.used |= 1 << card;
        for &n in &hit[..count] {
            st.side[n] = side;
        }
        count
    }

    fn cells(&self) -> usize {
        self.cols * self.rows
    }

    fn full(&self, st: &State) -> bool {
        (0..self.cells()).all(|i| st.cell[i] != NONE)
    }

    /// The cards on your side minus the computer's.
    fn margin(&self, st: &State) -> i32 {
        (0..self.cells())
            .filter(|&i| st.cell[i] != NONE)
            .map(|i| if st.side[i] == 1 { 1 } else { -1 })
            .sum()
    }

    /// Cards of one side (1 yours, 2 the computer's) not played yet.
    fn hand(&self, st: &State, side: u8) -> impl Iterator<Item = usize> + '_ {
        let used = st.used;
        let range = if side == 1 { 0..self.mine } else { self.mine..self.cards.len() };
        range.filter(move |c| used & (1 << c) == 0)
    }

    /// The computer's move by its rule.
    fn reply(&self, st: &State, policy: Policy) -> Option<(usize, usize)> {
        let free: Vec<usize> = (0..self.cells()).filter(|&i| st.cell[i] == NONE).collect();
        let first = (self.hand(st, 2).next()?, *free.first()?);
        match policy {
            Policy::First => Some(first),
            Policy::Greedy => {
                let mut best = (first, self.turns(st, 2, first.0, first.1).count());
                for card in self.hand(st, 2) {
                    for &at in &free {
                        let n = self.turns(st, 2, card, at).count();
                        // Strictly more only: ties keep the lower card, then the lower cell.
                        if n > best.1 {
                            best = ((card, at), n);
                        }
                    }
                }
                Some(best.0)
            }
        }
    }
}

/// Most positions one search may visit before a deal is given up as too deep.
const NODE_CAP: usize = 150_000;

/// A winning line for you: (card, cell) per turn, and how many positions the search visited.
pub(crate) struct Plan {
    pub moves: Vec<(usize, usize)>,
    pub nodes: usize,
}

/// Depth-first search over your moves; the computer answers by its rule. Moves that turn most
/// cards are tried first, which finds a win quickly when there is one.
fn search(deal: &Deal, st: &State, policy: Policy, line: &mut Vec<(usize, usize)>, nodes: &mut usize) -> bool {
    if deal.full(st) {
        return deal.margin(st) > 0;
    }
    *nodes += 1;
    if *nodes > NODE_CAP {
        return false;
    }
    let mut options: Vec<(usize, usize, usize)> = Vec::new();
    for card in deal.hand(st, 1) {
        for at in (0..deal.cells()).filter(|&i| st.cell[i] == NONE) {
            options.push((deal.turns(st, 1, card, at).count(), card, at));
        }
    }
    // Most turned first; the sort is stable, so ties keep card then cell order.
    options.sort_by_key(|o| std::cmp::Reverse(o.0));
    for (_, card, at) in options {
        let mut next = *st;
        deal.play(&mut next, 1, card, at);
        if let Some((rc, ra)) = deal.reply(&next, policy)
            && !deal.full(&next)
        {
            deal.play(&mut next, 2, rc, ra);
        }
        line.push((card, at));
        if search(deal, &next, policy, line, nodes) {
            return true;
        }
        line.pop();
        if *nodes > NODE_CAP {
            return false;
        }
    }
    false
}

/// The proof: a line that beats the computer, or `None` when there is none (or the search
/// gave up).
pub(crate) fn solve(deal: &Deal, policy: Policy) -> Option<Plan> {
    let mut line = Vec::new();
    let mut nodes = 0;
    search(deal, &State::new(), policy, &mut line, &mut nodes).then_some(Plan { moves: line, nodes })
}

/// Plays a line with the script's own rules and says whether you end ahead (the check the
/// tests make on the search's answer).
#[cfg(test)]
pub(crate) fn replay(deal: &Deal, policy: Policy, moves: &[(usize, usize)]) -> bool {
    let mut st = State::new();
    for &(card, at) in moves {
        if card >= deal.mine || st.used & (1 << card) != 0 || at >= deal.cells() || st.cell[at] != NONE {
            return false;
        }
        deal.play(&mut st, 1, card, at);
        if !deal.full(&st)
            && let Some((rc, ra)) = deal.reply(&st, policy)
        {
            deal.play(&mut st, 2, rc, ra);
        }
    }
    deal.full(&st) && deal.margin(&st) > 0
}

// ---------------------------------------------------------------------------------------
// Making and reading a level

/// The map: one row per card, `*p` or `*o` and its four edges (see `readme`).
fn rows_of(deal: &Deal) -> Vec<String> {
    deal.cards
        .iter()
        .enumerate()
        .map(|(i, c)| format!("*{}{}{}{}{}", if i < deal.mine { 'p' } else { 'o' }, c[0], c[1], c[2], c[3]))
        .collect()
}

pub(crate) fn read(map: &[String], size: Size) -> Option<Deal> {
    let (cols, rows) = shape(size);
    let mut cards = Vec::new();
    let mut mine = 0;
    for row in map {
        let b = row.as_bytes();
        if b.len() != 6 || b[0] != b'*' {
            return None;
        }
        let edges: Vec<u8> = b[2..].iter().map(|c| c.wrapping_sub(b'0')).collect();
        if edges.iter().any(|&e| !(1..=9).contains(&e)) {
            return None;
        }
        cards.push([edges[0], edges[1], edges[2], edges[3]]);
        if b[1] == b'p' {
            mine += 1;
        }
    }
    (cards.len() == cols * rows && mine == cols * rows - cols * rows / 2).then_some(Deal { cols, rows, mine, cards })
}

/// A deal for a seed: edges in a range that leans to you when easy and to the computer when
/// hard. The best of up to 24 tries is kept: easy and normal take the first the search wins
/// (normal one that takes some searching), hard the one that took the most searching.
pub(crate) fn deal_for(seed: u64, size: Size, difficulty: Difficulty) -> Deal {
    let (cols, rows) = shape(size);
    let total = cols * rows;
    let mine = total - total / 2;
    let policy = policy_of(difficulty);
    let ((plo, phi), (olo, ohi)) = match difficulty {
        Difficulty::Easy => ((3, 9), (1, 7)),
        Difficulty::Normal => ((1, 9), (1, 9)),
        Difficulty::Hard => ((1, 8), (2, 9)),
    };
    let mut best: Option<(Deal, usize)> = None;
    for attempt in 0..24u64 {
        let mut rng = Rng::new(seed.wrapping_mul(104_729).wrapping_add(attempt));
        let cards: Vec<[u8; 4]> = (0..total)
            .map(|i| {
                let (lo, hi) = if i < mine { (plo, phi) } else { (olo, ohi) };
                [0; 4].map(|_| rng.range(lo, hi) as u8)
            })
            .collect();
        let deal = Deal { cols, rows, mine, cards };
        let Some(plan) = solve(&deal, policy) else { continue };
        let take = match difficulty {
            Difficulty::Easy => true,
            Difficulty::Normal => plan.nodes >= 8,
            Difficulty::Hard => false,
        };
        let better = best.as_ref().is_none_or(|b| plan.nodes > b.1);
        if better {
            best = Some((deal, plan.nodes));
        }
        if take {
            break;
        }
    }
    best.map(|b| b.0).unwrap_or_else(|| fallback(cols, rows))
}

/// A deal that always wins, for the case that no try worked (never seen): your cards are all
/// nines and the computer's all ones.
fn fallback(cols: usize, rows: usize) -> Deal {
    let total = cols * rows;
    let mine = total - total / 2;
    let cards = (0..total).map(|i| if i < mine { [9; 4] } else { [1; 4] }).collect();
    Deal { cols, rows, mine, cards }
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    rows_of(&deal_for(seed, brief.size, brief.difficulty))
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let policy = policy_of(brief.difficulty);
    let (cols, rows) = shape(brief.size);
    let plan: Vec<(usize, usize)> = read(map, brief.size)
        .and_then(|d| solve(&d, policy))
        .map(|p| p.moves)
        .unwrap_or_default();
    json!({
        "cols": cols, "rows": rows, "turnTicks": TURN_TICKS,
        "policy": match policy { Policy::First => "first", Policy::Greedy => "greedy" },
        "plan": plan,
        "difficulty": format!("{:?}", brief.difficulty).to_lowercase(),
    })
}

/// Your turns times the turn length, then room for the title banner and slack.
fn proof_ticks(_brief: &Brief, map: &[String]) -> u64 {
    let mine = map.iter().filter(|r| r.starts_with("*p")).count() as u64;
    mine * TURN_TICKS * 2 + 160
}

fn scene(brief: &Brief, _map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    // A table seen from above: the cards are drawn on the screen over it, the two figures
    // stand at its ends.
    let sky = [bg[0] * 0.5 + 0.35, bg[1] * 0.5 + 0.38, bg[2] * 0.5 + 0.45];
    ops.push(resource("AmbientLight", json!({"color": rgba(sky), "intensity": 0.25})));
    ops.push(resource("SkyLight", json!({"sky": rgba(sky), "ground": rgba([bg[0] + 0.05, bg[1] + 0.04, bg[2] + 0.03]), "intensity": 0.6})));
    ops.push(resource("Shadows", json!({"distance": 20.0, "resolution": 2048, "softness": 1.5})));
    ops.push(resource("ToneMapping", json!({"exposure": 1.0})));
    ops.push(resource("Bloom", json!({"intensity": 0.15, "threshold": 1.0})));
    ops.push(entity(
        1,
        "camera",
        json!({
            "Camera": {"clear_color": rgba(bg), "projection": {"Perspective": {"far": 200.0, "fov_y_degrees": 45.0, "near": 0.1}}},
            "LookAt": {"target": {"x": 0.0, "y": 0.4, "z": 0.0}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
            "Transform": transform(0.0, 7.0, 7.5),
        }),
    ));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": 0.35, "y": -1.0, "z": -0.45}, "illuminance": 1.6}}),
    ));
    let felt = [0, 1, 2].map(|i| bg[i] * 0.7 + accent[i] * 0.06 + 0.06);
    let mut slab = transform(0.0, -0.1, 0.0);
    slab["scale"] = json!({"x": 16.0, "y": 0.2, "z": 9.0});
    ops.push(entity(
        6,
        "floor",
        json!({"Transform": slab, "Model": {"asset": "primitive:cube"},
               "Material": {"base_color": rgba(felt), "metallic": 0.0, "roughness": 0.9}}),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [Size; 3] = [Size::Small, Size::Medium, Size::Large];
    const LEVELS: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];

    #[test]
    fn same_seed_same_deal() {
        let a = rows_of(&deal_for(7, Size::Medium, Difficulty::Normal));
        assert_eq!(a, rows_of(&deal_for(7, Size::Medium, Difficulty::Normal)));
        assert_ne!(a, rows_of(&deal_for(8, Size::Medium, Difficulty::Normal)));
    }

    /// Every size and difficulty: the deal reads back, its search finds a line, and the line
    /// replayed with the script's rules ends ahead.
    #[test]
    fn every_deal_is_won_by_its_own_plan() {
        for seed in 1..4 {
            for size in SIZES {
                for diff in LEVELS {
                    let deal = deal_for(seed, size, diff);
                    let map = rows_of(&deal);
                    let back = read(&map, size).expect("a map that reads back");
                    assert_eq!(back.cards, deal.cards);
                    let policy = policy_of(diff);
                    let plan = solve(&back, policy).unwrap_or_else(|| panic!("no plan: seed {seed} {size:?} {diff:?}"));
                    assert_eq!(plan.moves.len(), back.mine, "{size:?} {diff:?}");
                    assert!(replay(&back, policy, &plan.moves), "seed {seed} {size:?} {diff:?}");
                }
            }
        }
    }

    #[test]
    fn harder_deals_take_more_searching() {
        let total = |d| {
            (1..4)
                .map(|s| {
                    let deal = deal_for(s, Size::Medium, d);
                    solve(&deal, policy_of(d)).map_or(0, |p| p.nodes)
                })
                .sum::<usize>()
        };
        assert!(total(Difficulty::Hard) > total(Difficulty::Easy));
    }

    /// The rules by hand: a higher edge turns a card, a tie does not, and the turned card
    /// turns nothing more.
    #[test]
    fn a_higher_edge_turns_a_card_and_a_tie_holds() {
        // Two cells in a row; your east edge 5 faces the computer's west edge.
        let deal = Deal { cols: 2, rows: 1, mine: 1, cards: vec![[1, 5, 1, 1], [1, 1, 1, 4]] };
        let mut st = State::new();
        deal.play(&mut st, 2, 1, 1);
        assert_eq!(deal.play(&mut st, 1, 0, 0), 1);
        assert_eq!(st.side[1], 1);
        let tie = Deal { cols: 2, rows: 1, mine: 1, cards: vec![[1, 4, 1, 1], [1, 1, 1, 4]] };
        let mut st = State::new();
        tie.play(&mut st, 2, 1, 1);
        assert_eq!(tie.play(&mut st, 1, 0, 0), 0);
        assert_eq!(st.side[1], 2);
    }

    #[test]
    fn a_hopeless_deal_has_no_plan_and_a_bad_line_is_refused() {
        let deal = Deal { cols: 2, rows: 1, mine: 1, cards: vec![[1; 4], [9; 4]] };
        assert!(solve(&deal, Policy::Greedy).is_none());
        let win = fallback(3, 3);
        let plan = solve(&win, Policy::Greedy).expect("the fallback wins");
        assert!(replay(&win, Policy::Greedy, &plan.moves));
        assert!(!replay(&win, Policy::Greedy, &[(0, 0), (0, 1)]));
        assert!(!replay(&win, Policy::Greedy, &plan.moves[..2]));
    }
}
