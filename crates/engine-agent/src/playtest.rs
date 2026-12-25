//! Automatic playtests (decision 0639): a goal file, players that choose input as they go,
//! and one bounded report of what happened over seeds times players.
//!
//! Goal file (`tests/*.playtest.json`; paths relative to the project root):
//!
//! ```json
//! {
//!   "scene": "scenes/main.scene.json", "seeds": [1, 2, 3], "ticks": 3600,
//!   "win": { "event": "won" },
//!   "lose": { "field": { "name": "game", "path": "ScriptState.data.result", "op": "eq", "value": "lost" } },
//!   "actions": [ { "action": "move_x", "values": [-1, 0, 1] }, { "action": "jump", "values": [0, 1] } ],
//!   "track": "player", "pickups": "pickup", "deaths": ["hurt"],
//!   "players": [ { "kind": "explorer" }, { "kind": "random" } ]
//! }
//! ```
//!
//! Ownership, in C terms: `run` owns every heap table (the explorer's sorted maps, the
//! report lists) on its own stack frame; one [`Sim`] at a time lives inside `play_one` and
//! is dropped when the run ends. Players get `&mut` to their own tables only. Nothing is
//! shared between runs except the `Tally` that `run` passes down by `&mut`.

use crate::bad_input as bad;
use crate::observe::{CompareOp, holds, lookup};
use crate::project::{find_files, rel};
use crate::{Agent, Op, codes, op, read_text};
use bevy_ecs::entity::Entity;
use engine_core::builtin::Position;
use engine_core::rng::SimRng;
use engine_core::scene::{SceneId, SceneName};
use engine_core::spatial::Transform;
use engine_core::{Diagnostic, Errors, Sim};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "playtest_run",
        "Plays a goal file (`tests/*.playtest.json`, skill page `playtests.md`) for seeds times players \
         (explorer, random, bot script, input file): win rate, ticks to win, deaths, stalls, dead ends and \
         pickups never reached, by position. Optional heat-map PNG.",
        false,
        run,
    )]
}

/// Most entries in each list of the answer (the answer stays within the 2 KB rule).
const LIST_CAP: usize = 5;
/// Most action choices a goal may have (the product of every action's values).
const MAX_CHOICES: usize = 64;
/// Most cells a run keeps in its tables before it stops counting new ones.
const MAX_CELLS: usize = 65_536;
/// Heat map: pixels per cell and the largest side.
const HEAT_PX: usize = 4;
const HEAT_MAX_SIDE: usize = 1024;

/// A win or lose rule: an event of this kind happened, or a field holds.
#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Rule {
    /// An event kind.
    Event(String),
    /// As `test_run`'s `field`.
    Field(FieldRule),
}

#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct FieldRule {
    pub entity: Option<u64>,
    pub name: Option<String>,
    pub path: String,
    pub op: CompareOp,
    #[serde(default)]
    pub value: Value,
}

/// One action a player may set, and the values it may set it to.
#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ActionChoice {
    pub action: String,
    pub values: Vec<f32>,
}

#[derive(Deserialize, JsonSchema, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case", deny_unknown_fields, tag = "kind")]
pub enum Player {
    Random,
    Explorer,
    /// A bot script that writes `self.state.press`.
    Script {
        path: String,
    },
    Input {
        path: String,
    },
}

impl Player {
    fn label(&self) -> String {
        match self {
            Player::Random => "random".into(),
            Player::Explorer => "explorer".into(),
            Player::Script { path } => format!("script {path}"),
            Player::Input { path } => format!("input {path}"),
        }
    }
}

#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub scene: String,
    #[serde(default)]
    pub seeds: Vec<u64>,
    pub ticks: u64,
    pub win: Rule,
    pub lose: Option<Rule>,
    #[serde(default)]
    pub actions: Vec<ActionChoice>,
    /// Name of the player's entity.
    pub track: String,
    pub pickups: Option<String>,
    #[serde(default)]
    pub deaths: Vec<String>,
    #[serde(default)]
    pub players: Vec<Player>,
    pub cell: Option<f32>,
    pub every: Option<u64>,
    pub stall: Option<u64>,
    pub toward: Option<String>,
    pub budget: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunInput {
    /// A *.playtest.json file (default: the one under `tests`).
    pub path: Option<String>,
    pub goal: Option<Goal>,
    /// A .png to write the heat map to.
    pub heatmap: Option<String>,
    /// Wall-clock bound (default 120).
    pub seconds: Option<f64>,
}

/// A count at a place.
#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Place {
    // The cell, as a world position (cell index times cell size).
    pub at: [f32; 3],
    pub count: u32,
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct DeadEnd {
    // The middle cell of the trap.
    pub at: [f32; 3],
    // Cells the player could still reach in it.
    pub cells: usize,
    pub count: u32,
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct TicksToWin {
    pub min: u64,
    pub median: u64,
    pub max: u64,
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct PlayerReport {
    pub player: String,
    pub runs: u32,
    pub wins: u32,
    pub win_rate: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticks_to_win: Option<TicksToWin>,
    pub losses: u32,
    // Runs that hit the tick limit.
    pub timeouts: u32,
    // Runs ended in a dead end.
    pub trapped: u32,
    // Runs ended when every reachable cell and choice was tried with nothing left to find.
    pub exhausted: u32,
    // Most cells one run reached.
    pub cells_seen: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deaths: Vec<Place>,
    // Where a run was when it stopped finding new cells for `stall` ticks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stalls: Vec<Place>,
    // Places the player can enter but never leave again (no choice leads back out).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dead_ends: Vec<DeadEnd>,
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Unreached {
    pub id: u64,
    pub at: [f32; 3],
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Heatmap {
    pub path: String,
    pub width: usize,
    pub height: usize,
    // The two world axes the image shows (x right, the second one up).
    pub axes: String,
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct RunOutput {
    pub goal: String,
    pub seeds: usize,
    pub players: Vec<PlayerReport>,
    // Pickups no run reached (first 5), and how many there are.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub never_reached: Vec<Unreached>,
    pub never_reached_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heatmap: Option<Heatmap>,
    // The wall-clock bound stopped the call early.
    pub cut_short: bool,
}

pub(crate) fn load_file(path: &Path, shown: &str) -> Result<Goal, Errors> {
    let text = read_text(path, shown)?;
    serde_json::from_str(&text).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::BAD_INPUT, format!("invalid playtest goal: {e}"))
                .file(shown)
                .at(Some(e.line()), Some(e.column()))
                .fix("see the `goal` part of playtest_run's input schema"),
        )
    })
}

fn run(agent: &mut Agent, input: RunInput) -> Result<RunOutput, Errors> {
    let (shown, mut goal) = match input.goal {
        Some(g) => ("inline".to_string(), g),
        None => {
            let given = input.path.unwrap_or_else(|| "tests".into());
            let p = agent.resolve(&given)?;
            let file = if p.is_dir() {
                let mut files = find_files(&p, ".playtest.json");
                if files.len() != 1 {
                    return Err(Diagnostic::error(
                        codes::NOT_FOUND,
                        format!(
                            "{} *.playtest.json files under `{given}`; expected one",
                            files.len()
                        ),
                    )
                    .fix("name the goal file in `path`, or pass `goal` inline")
                    .into());
                }
                files.remove(0)
            } else {
                p
            };
            let shown = rel(agent, &file);
            let goal = load_file(&file, &shown)?;
            (shown, goal)
        }
    };
    let choices = choices(&goal.actions)?;
    // The lists move out of the goal: runs read the rest of it by reference.
    let players = match std::mem::take(&mut goal.players) {
        p if p.is_empty() => vec![Player::Explorer, Player::Random],
        p => p,
    };
    if players
        .iter()
        .any(|p| matches!(p, Player::Random | Player::Explorer))
        && choices.len() < 2
    {
        return Err(bad(
            "a random player or the explorer needs `actions` with at least two choices",
            "list the actions a player has, each with its values",
        ));
    }
    let seeds = match std::mem::take(&mut goal.seeds) {
        s if s.is_empty() => vec![1, 2, 3],
        s => s,
    };
    let cell = goal.cell.unwrap_or(1.0);
    if !(cell.is_finite() && cell > 0.0) {
        return Err(bad(
            format!("`cell` must be above 0, got {cell}"),
            "use the size of a tile, such as 1",
        ));
    }
    let settings = Settings {
        every: goal.every.unwrap_or(8).max(1),
        stall: goal.stall.unwrap_or(600).max(1),
        cell,
    };
    let started = Instant::now();
    let limit = input.seconds.unwrap_or(120.0).max(0.0);
    let mut tally = Tally::default();
    let mut reports = Vec::with_capacity(players.len());
    let mut cut_short = false;
    for (index, player) in players.iter().enumerate() {
        let mut acc = Acc::default();
        for &seed in &seeds {
            if started.elapsed().as_secs_f64() > limit {
                cut_short = true;
                break;
            }
            let ctx = Ctx {
                goal: &goal,
                settings: &settings,
                choices: &choices,
                player,
                seed,
                index: index as u64,
                started: &started,
                limit,
            };
            let end = play_one(agent, &ctx, &mut tally, &mut acc)?;
            cut_short |= end == End::Cut;
        }
        reports.push(acc.report(player.label(), cell));
    }
    let mut never: Vec<Unreached> = tally
        .pickups
        .iter()
        .filter(|(id, _)| !tally.reached.contains(id))
        .map(|(&id, &c)| Unreached {
            id,
            at: world(c, cell),
        })
        .collect();
    let never_reached_count = never.len();
    never.truncate(LIST_CAP);
    let heatmap = match &input.heatmap {
        Some(out) => Some(write_heatmap(agent, out, &tally)?),
        None => None,
    };
    Ok(RunOutput {
        goal: shown,
        seeds: seeds.len(),
        players: reports,
        never_reached: never,
        never_reached_count,
        heatmap,
        cut_short,
    })
}

/// Every combination of action values, first action slowest. One choice is one value per
/// action, stored as a small index so the explorer's tables key on (cell, u16).
fn choices(actions: &[ActionChoice]) -> Result<Vec<Vec<f32>>, Errors> {
    let mut out: Vec<Vec<f32>> = vec![Vec::new()];
    for a in actions {
        if a.values.is_empty() || a.values.iter().any(|v| !v.is_finite()) {
            return Err(bad(
                format!("action `{}` needs finite values", a.action),
                "give the values a player may set, such as [-1, 0, 1]",
            ));
        }
        let mut next = Vec::with_capacity(out.len() * a.values.len());
        for c in &out {
            for &v in &a.values {
                let mut d = c.clone(); // each combination is its own small row
                d.push(v);
                next.push(d);
            }
        }
        out = next;
        if out.len() > MAX_CHOICES {
            return Err(bad(
                format!("the actions make more than {MAX_CHOICES} choices"),
                "list fewer actions or fewer values each",
            ));
        }
    }
    if actions.is_empty() {
        out.clear();
    }
    Ok(out)
}

struct Settings {
    every: u64,
    stall: u64,
    cell: f32,
}

struct Ctx<'a> {
    goal: &'a Goal,
    settings: &'a Settings,
    choices: &'a [Vec<f32>],
    player: &'a Player,
    seed: u64,
    index: u64,
    started: &'a Instant,
    limit: f64,
}

/// A cell of the map of places: the tracked position divided by the cell size, rounded.
type Cell = [i32; 3];

fn cell_of(p: [f32; 3], size: f32) -> Cell {
    // `as` saturates on overflow and maps NaN to 0, so a wild position cannot panic.
    [
        (p[0] / size).round() as i32,
        (p[1] / size).round() as i32,
        (p[2] / size).round() as i32,
    ]
}

fn world(c: Cell, size: f32) -> [f32; 3] {
    [c[0] as f32 * size, c[1] as f32 * size, c[2] as f32 * size]
}

/// What the whole call learns across runs: visits per cell (the heat map), death cells,
/// pickups seen and pickups reached.
#[derive(Default)]
struct Tally {
    visits: BTreeMap<Cell, u32>,
    deaths: BTreeSet<Cell>,
    pickups: BTreeMap<u64, Cell>,
    reached: BTreeSet<u64>,
}

/// One player's results over its seeds.
#[derive(Default)]
struct Acc {
    runs: u32,
    wins: Vec<u64>,
    losses: u32,
    timeouts: u32,
    trapped: u32,
    exhausted: u32,
    cells_seen: usize,
    deaths: BTreeMap<Cell, u32>,
    stalls: BTreeMap<Cell, u32>,
    dead_ends: BTreeMap<Cell, (usize, u32)>,
}

/// The most counted places first (ties by place), capped.
fn top(map: &BTreeMap<Cell, u32>, size: f32) -> Vec<Place> {
    let mut v: Vec<(Cell, u32)> = map.iter().map(|(&c, &n)| (c, n)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(LIST_CAP);
    v.into_iter()
        .map(|(c, count)| Place {
            at: world(c, size),
            count,
        })
        .collect()
}

impl Acc {
    fn report(&self, player: String, size: f32) -> PlayerReport {
        let mut wins = self.wins.clone(); // sorted copy for the median; the order of runs stays
        wins.sort_unstable();
        let ticks_to_win = (!wins.is_empty()).then(|| TicksToWin {
            min: wins[0],
            median: wins[wins.len() / 2],
            max: wins[wins.len() - 1],
        });
        let mut ends: Vec<(Cell, usize, u32)> = self
            .dead_ends
            .iter()
            .map(|(&c, &(cells, n))| (c, cells, n))
            .collect();
        ends.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        ends.truncate(LIST_CAP);
        PlayerReport {
            player,
            runs: self.runs,
            wins: wins.len() as u32,
            win_rate: if self.runs == 0 {
                0.0
            } else {
                wins.len() as f32 / self.runs as f32
            },
            ticks_to_win,
            losses: self.losses,
            timeouts: self.timeouts,
            trapped: self.trapped,
            exhausted: self.exhausted,
            cells_seen: self.cells_seen,
            deaths: top(&self.deaths, size),
            stalls: top(&self.stalls, size),
            dead_ends: ends
                .into_iter()
                .map(|(c, cells, count)| DeadEnd {
                    at: world(c, size),
                    cells,
                    count,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum End {
    Won,
    Lost,
    Timeout,
    Trapped,
    Exhausted,
    Cut,
}

/// One online run's tables (every player but the explorer): cells seen, and since the last
/// new cell, the cells stood in and the (cell, choice) pairs tried. Sorted sets keep every
/// walk over them in one order.
#[derive(Default)]
struct Walk {
    visits: BTreeMap<Cell, u32>,
    /// Since the last new cell: cells stood in, and (cell, choice) tried.
    window: BTreeSet<Cell>,
    window_tried: BTreeSet<(Cell, u16)>,
    last_new: u64,
    stalled: bool,
}

impl Walk {
    /// Counts a visit; true when the cell is new to this run.
    fn visit(&mut self, c: Cell, tick: u64) -> bool {
        if self.visits.len() >= MAX_CELLS && !self.visits.contains_key(&c) {
            return false;
        }
        let n = self.visits.entry(c).or_insert(0);
        *n += 1;
        let new = *n == 1;
        if new {
            self.last_new = tick;
            self.window.clear();
            self.window_tried.clear();
            self.stalled = false;
        }
        self.window.insert(c);
        new
    }

    /// After a stall: every choice was tried in every cell stood in since the last new
    /// cell. Then nothing new can be found from here, and if those cells are fewer than the
    /// run has seen, the player cannot get back to the others: a dead end.
    fn closed(&self, n: usize) -> bool {
        self.window
            .iter()
            .all(|&c| (0..n as u16).all(|k| self.window_tried.contains(&(c, k))))
    }

    /// The window's middle cell (by sorted order), to name the trap.
    fn middle(&self) -> Option<Cell> {
        self.window.iter().nth(self.window.len() / 2).copied()
    }
}

/// Most bytes of saved states the explorer keeps per run; past it, new places are counted
/// but not returned to.
const MAX_SNAPSHOT_BYTES: usize = 64 << 20;
/// Periods in one branch of the explorer, and most periods one choice is held.
const BRANCH_PERIODS: u32 = 12;
const HOLD_PERIODS: u64 = 4;
/// Branches from a place before it can count as a stall or a dead end.
const WELL_TRIED: u32 = 4;

/// The explorer's key: where the player is and how many pickups are gone. The same place
/// with more pickups taken is a new state worth reaching.
type Key = (Cell, u16);

/// A saved state with its scene text deflated: a level's scene is mostly the same static
/// entities in every copy, so it packs to a few percent (the archive's memory bound).
struct Packed {
    scene: Vec<u8>,
    tick: u64,
    rng: u64,
    modules: BTreeMap<&'static str, Vec<u8>>,
}

impl Packed {
    fn new(snap: engine_core::module::SimSnapshot) -> Self {
        use std::io::Write;
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        // Writing into a Vec cannot fail; an error here would only lose the copy's packing.
        let scene = match z.write_all(snap.scene.as_bytes()).and_then(|()| z.finish()) {
            Ok(b) => b,
            Err(_) => snap.scene.into_bytes(),
        };
        Packed {
            scene,
            tick: snap.tick,
            rng: snap.rng,
            modules: snap.modules,
        }
    }

    fn bytes(&self) -> usize {
        self.scene.len() + self.modules.values().map(Vec::len).sum::<usize>()
    }

    fn restore(&self, sim: &mut Sim) -> Result<(), Errors> {
        use std::io::Read;
        let mut scene = String::new();
        flate2::read::DeflateDecoder::new(&self.scene[..])
            .read_to_string(&mut scene)
            .map_err(|e| {
                Errors::from(Diagnostic::error(
                    codes::BAD_INPUT,
                    format!("saved state unreadable: {e}"),
                ))
            })?;
        // The modules' bytes are copied because restore takes a whole snapshot by reference.
        let snap = engine_core::module::SimSnapshot {
            scene,
            tick: self.tick,
            rng: self.rng,
            modules: self.modules.clone(),
        };
        sim.restore(&snap)
    }
}

/// One state the explorer can return to.
struct Entry {
    snap: Option<Packed>,
    /// Game tick when it was first (or fastest) reached.
    tick: u64,
    /// Branches started here, keys they found that were new, and whether one ended alive.
    chosen: u32,
    found: u32,
    survived: bool,
}

/// The explorer (decision 0639): an archive of states by [`Key`], each with a saved copy of
/// the simulation. Each branch returns to the state chosen least (pickups taken weigh in its
/// favour), then plays held random choices for up to [`BRANCH_PERIODS`]. A death ends the
/// branch, so lives are never the limit; a win ends the run. Game time is the tick along the
/// branch, so `ticks_to_win` is the time of the path that won.
///
/// Heap: the archive (a sorted map of saved states, at most [`MAX_SNAPSHOT_BYTES`] of scene
/// text) and the graph of moves between cells, both owned by this frame and dropped with it.
fn explore(agent: &Agent, ctx: &Ctx, tally: &mut Tally, acc: &mut Acc) -> Result<End, Errors> {
    let goal = ctx.goal;
    let s = ctx.settings;
    let n = ctx.choices.len();
    let mut rng = SimRng::new(ctx.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (ctx.index + 1));
    let (mut sim, _) = load(agent, ctx)?;
    // One quiet period first, so the game has spawned its player and pickups.
    sim.run(s.every);
    let Some(&(_, _, at)) = named(&mut sim, &goal.track).first() else {
        return Err(bad(
            format!("no entity named `{}` after {} ticks", goal.track, s.every),
            "name the player's entity in `track`",
        ));
    };
    let start = cell_of(at, s.cell);
    let target = match &goal.toward {
        Some(name) => named(&mut sim, name).first().map(|x| cell_of(x.2, s.cell)),
        None => None,
    };
    let pickup_ids: Vec<u64> = match &goal.pickups {
        Some(name) => named(&mut sim, name)
            .into_iter()
            .map(|(id, _, at)| {
                tally.pickups.entry(id).or_insert(cell_of(at, s.cell));
                id
            })
            .collect(),
        None => Vec::new(),
    };
    let mut archive: BTreeMap<Key, Entry> = BTreeMap::new();
    let mut bytes = 0usize;
    let first = Packed::new(sim.save_state());
    bytes += first.bytes();
    archive.insert(
        (start, 0),
        Entry {
            snap: Some(first),
            tick: sim.tick(),
            chosen: 0,
            found: 0,
            survived: false,
        },
    );
    let mut moves: BTreeSet<(Cell, Cell)> = BTreeSet::new();
    let mut seen: BTreeSet<Cell> = BTreeSet::new();
    seen.insert(start);
    let budget = goal.budget.unwrap_or(goal.ticks.saturating_mul(8));
    let mut spent = 0u64;
    let mut end = End::Timeout;
    let mut won_at = None;
    let mut now = vec![f32::NAN; goal.actions.len()];
    let mut branch = 0u32;
    let mut won_cell: Option<Cell> = None;
    let mut cell_at_win: Cell = start;
    'search: while spent < budget {
        branch = branch.wrapping_add(1);
        if ctx.started.elapsed().as_secs_f64() > ctx.limit {
            end = End::Cut;
            break;
        }
        // The state to return to: least chosen, the most pickups taken first, ties by rng.
        let most = archive.keys().map(|k| k.1).max().unwrap_or(0) as u32;
        let mut best: Vec<Key> = Vec::new();
        let mut best_score = u32::MAX;
        // A state whose every branch died is not chosen again after two tries.
        let open = |e: &Entry| e.snap.is_some() && (e.survived || e.chosen < 2);
        for (k, e) in archive.iter().filter(|(_, e)| open(e)) {
            // Rules take turns: states with more pickups taken (levels that ask for all of
            // them), places seen least (levels that ask for distance), and with `toward`,
            // places nearest that entity.
            let score = match (branch % 3, target) {
                (0, _) => e.chosen + 2 * (most - k.1 as u32),
                (2, Some(t)) => e.chosen + far(k.0, t) / 2,
                _ => e.chosen + tally.visits.get(&k.0).copied().unwrap_or(0) / 4,
            };
            if score < best_score {
                best_score = score;
                best.clear();
            }
            if score == best_score {
                best.push(*k);
            }
        }
        let Some(&from) = best.get((rng.next_u64() % best.len().max(1) as u64) as usize) else {
            break;
        };
        let Some(entry) = archive.get_mut(&from) else {
            break;
        };
        entry.chosen += 1;
        if let Some(snap) = &entry.snap {
            snap.restore(&mut sim)?;
        }
        // Every action is let go for the first tick after a restore, so a held button is
        // pressed again (a jump needs the edge), then the branch's choices start.
        let t = sim.tick();
        for a in &goal.actions {
            crate::engine::queue_live(&mut sim, t, &a.action, true, 0.0)?;
        }
        now.fill(0.0);
        sim.step();
        spent += 1;
        let mut seen_events = sim.events().end();
        let mut cell = from.0;
        let mut held = 0u64;
        let mut k = 0usize;
        let mut alive = true;
        let mut found = 0u32;
        for _ in 0..BRANCH_PERIODS {
            if held == 0 {
                k = (rng.next_u64() % n as u64) as usize;
                held = 1 + rng.next_u64() % HOLD_PERIODS;
            }
            held -= 1;
            let t = sim.tick();
            press(&mut sim, t, &goal.actions, &mut now, &ctx.choices[k])?;
            for _ in 0..s.every {
                let here = named(&mut sim, &goal.track)
                    .first()
                    .map_or(cell, |x| cell_of(x.2, s.cell));
                sim.step();
                spent += 1;
                let mut died = false;
                let mut lost_now = false;
                seen_events = events_since(&sim, seen_events, |e| {
                    if let Rule::Event(kind) = &goal.win
                        && &e.kind == kind
                        && won_at.is_none()
                        && !lost_now
                    {
                        won_at = Some(e.tick);
                    }
                    // A lose event ends this branch, as a lose field does.
                    if let Some(Rule::Event(kind)) = &goal.lose
                        && &e.kind == kind
                        && won_at.is_none()
                    {
                        lost_now = true;
                    }
                    if goal.deaths.iter().any(|d| d == &e.kind) {
                        died = true;
                    }
                });
                if lost_now {
                    alive = false;
                    break;
                }
                if died {
                    *acc.deaths.entry(here).or_insert(0) += 1;
                    tally.deaths.insert(here);
                    alive = false;
                }
                if won_at.is_some() {
                    end = End::Won;
                    cell_at_win = cell;
                    won_cell = named(&mut sim, &goal.track).first().map(|x| cell_of(x.2, s.cell));
                    break 'search;
                }
                if !alive {
                    break;
                }
            }
            if let Rule::Field(f) = &goal.win
                && field_holds(&mut sim, f)
            {
                won_at = Some(sim.tick());
                end = End::Won;
                break 'search;
            }
            if let Some(Rule::Field(f)) = &goal.lose
                && field_holds(&mut sim, f)
            {
                alive = false;
            }
            if !alive || sim.tick() > goal.ticks {
                break;
            }
            // Where the branch is now, and how much of the level it has taken.
            let next = named(&mut sim, &goal.track)
                .first()
                .map_or(cell, |x| cell_of(x.2, s.cell));
            let present: BTreeSet<u64> = match &goal.pickups {
                Some(name) => named(&mut sim, name).iter().map(|x| x.0).collect(),
                None => BTreeSet::new(),
            };
            let mut taken = 0u16;
            for id in &pickup_ids {
                if !present.contains(id) {
                    tally.reached.insert(*id);
                    taken = taken.saturating_add(1);
                }
            }
            if next != cell {
                moves.insert((cell, next));
            }
            cell = next;
            *tally.visits.entry(cell).or_insert(0) += 1;
            seen.insert(cell);
            let key = (cell, taken);
            let room = archive.len() < MAX_CELLS;
            match archive.get_mut(&key) {
                Some(e) => {
                    // A faster way to a known state replaces its copy.
                    if sim.tick() < e.tick && e.snap.is_some() {
                        let snap = Packed::new(sim.save_state());
                        if let Some(old) = &e.snap {
                            bytes = bytes - old.bytes() + snap.bytes();
                        }
                        e.snap = Some(snap);
                        e.tick = sim.tick();
                    }
                }
                None if room => {
                    found += 1;
                    let snap = (bytes < MAX_SNAPSHOT_BYTES).then(|| Packed::new(sim.save_state()));
                    bytes += snap.as_ref().map_or(0, Packed::bytes);
                    archive.insert(
                        key,
                        Entry {
                            snap,
                            tick: sim.tick(),
                            chosen: 0,
                            found: 0,
                            survived: false,
                        },
                    );
                }
                None => {}
            }
        }
        if let Some(e) = archive.get_mut(&from) {
            e.found += found;
            e.survived |= alive;
        }
    }
    acc.runs += 1;
    acc.cells_seen = acc.cells_seen.max(seen.len());
    match end {
        End::Won => acc.wins.push(won_at.unwrap_or(sim.tick())),
        End::Cut => {}
        _ => acc.timeouts += 1,
    }
    // Stalls: places tried often that never led anywhere new.
    let mut tried: BTreeMap<Cell, (u32, u32, bool)> = BTreeMap::new();
    for ((c, _), e) in &archive {
        let t = tried.entry(*c).or_insert((0, 0, false));
        t.0 += e.chosen;
        t.1 += e.found;
        t.2 |= e.survived;
    }
    for (c, &(chosen, found, _)) in &tried {
        if chosen >= WELL_TRIED && found == 0 {
            *acc.stalls.entry(*c).or_insert(0) += chosen;
        }
    }
    // Dead ends: a well-tried place (left alive at least once) from which every place the
    // seen moves lead to is also well tried, and neither the start nor the win is among them.
    // The player can stand there, but every way on has been tried and none gets back.
    if let Some(w) = won_cell {
        moves.insert((cell_at_win, w));
    }
    let well = |c: &Cell| tried.get(c).is_some_and(|t| t.0 >= WELL_TRIED && t.2);
    let mut trapped: Vec<Cell> = Vec::new();
    for c in tried.keys().filter(|c| well(c)) {
        let ahead = forward(&moves, *c);
        if !ahead.contains(&start) && won_cell.is_none_or(|w| !ahead.contains(&w)) && ahead.iter().all(well) {
            trapped.push(*c);
        }
    }
    for group in groups(&trapped, &moves) {
        let mid = group[group.len() / 2];
        let e = acc.dead_ends.entry(mid).or_insert((group.len(), 0));
        e.1 += 1;
    }
    Ok(end)
}

/// Cells between two cells, walking along the axes (saturating, so it cannot overflow).
fn far(a: Cell, b: Cell) -> u32 {
    (0..3).fold(0u32, |sum, i| sum.saturating_add(a[i].abs_diff(b[i])))
}

/// Every cell some chain of seen moves leads to from `from` (itself included).
fn forward(moves: &BTreeSet<(Cell, Cell)>, from: Cell) -> BTreeSet<Cell> {
    let mut out = BTreeSet::new();
    out.insert(from);
    let mut stack = vec![from];
    while let Some(c) = stack.pop() {
        // The moves are sorted by their first cell: walk only those that start at `c`.
        for &(_, b) in moves.range((c, [i32::MIN; 3])..=(c, [i32::MAX; 3])) {
            if out.insert(b) {
                stack.push(b);
            }
        }
    }
    out
}

/// `cells` split into groups joined by seen moves (either way), each sorted.
fn groups(cells: &[Cell], moves: &BTreeSet<(Cell, Cell)>) -> Vec<Vec<Cell>> {
    let set: BTreeSet<Cell> = cells.iter().copied().collect();
    let mut near: BTreeMap<Cell, Vec<Cell>> = BTreeMap::new();
    for &(a, b) in moves {
        if set.contains(&a) && set.contains(&b) {
            near.entry(a).or_default().push(b);
            near.entry(b).or_default().push(a);
        }
    }
    let mut done = BTreeSet::new();
    let mut out = Vec::new();
    for &c in cells {
        if !done.insert(c) {
            continue;
        }
        let mut group = vec![c];
        let mut stack = vec![c];
        while let Some(x) = stack.pop() {
            for &y in near.get(&x).map_or(&[][..], Vec::as_slice) {
                if done.insert(y) {
                    group.push(y);
                    stack.push(y);
                }
            }
        }
        group.sort_unstable();
        out.push(group);
    }
    out
}

/// The bot entity's id: past every id in the scene.
fn bot_id(scene: &Value) -> u64 {
    scene["entities"]
        .as_array()
        .map(|a| a.iter().filter_map(|e| e["id"].as_u64()).max().unwrap_or(0))
        .unwrap_or(0)
        + 1
}

/// `to` written relative to the folder `from` (both project-relative, `/` separated).
fn relative(from: &str, to: &str) -> String {
    let a: Vec<&str> = from.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let b: Vec<&str> = to.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out: Vec<&str> = vec![".."; a.len() - same];
    out.extend_from_slice(&b[same..]);
    out.join("/")
}

/// Loads the scene for one run; a script player's bot joins as one extra entity.
fn load(agent: &Agent, ctx: &Ctx) -> Result<(Sim, Option<u64>), Errors> {
    let Player::Script { path } = ctx.player else {
        let mut sim = agent.load_sim(&ctx.goal.scene, ctx.seed)?;
        if let Player::Input { path } = ctx.player {
            crate::engine::feed(agent, &mut sim, Some(path), &[])?;
        }
        return Ok((sim, None));
    };
    let scene_path = agent.resolve(&ctx.goal.scene)?;
    agent.resolve(path)?;
    let text = crate::read_game_text(&scene_path, &ctx.goal.scene)?;
    let mut scene: Value = serde_json::from_str(&text).map_err(|e| {
        Errors::from(Diagnostic::error(codes::BAD_INPUT, format!("invalid scene: {e}")).file(&ctx.goal.scene))
    })?;
    let id = bot_id(&scene);
    let dir = ctx.goal.scene.rsplit_once('/').map_or("", |(d, _)| d);
    let script = relative(dir, path);
    let Some(list) = scene["entities"].as_array_mut() else {
        return Err(bad(
            "the scene has no `entities` list",
            "check the scene with scene_validate",
        ));
    };
    list.push(serde_json::json!({
        "id": id, "name": "playtest_bot",
        "components": { "Script": { "path": script } },
    }));
    let base = scene_path.parent().unwrap_or(Path::new(""));
    let sim = agent
        .engine
        .load_text(&scene.to_string(), Some(&ctx.goal.scene), ctx.seed, base)?;
    Ok((sim, Some(id)))
}

/// Entities with this name, by scene id, and their position.
fn named(sim: &mut Sim, name: &str) -> Vec<(u64, Entity, [f32; 3])> {
    let mut q = sim.world.query::<(
        Entity,
        &SceneId,
        &SceneName,
        Option<&Position>,
        Option<&Transform>,
    )>();
    let mut out: Vec<(u64, Entity, [f32; 3])> = q
        .iter(&sim.world)
        .filter(|(_, _, n, _, _)| n.0 == name)
        .map(|(e, id, _, p, t)| {
            let at = match (p, t) {
                (Some(p), _) => [p.x, p.y, p.z],
                (None, Some(t)) => [t.translation.x, t.translation.y, t.translation.z],
                (None, None) => [0.0; 3],
            };
            (id.0, e, at)
        })
        .collect();
    out.sort_by_key(|x| x.0);
    out
}

/// One component of one entity as JSON (`None` when either is missing).
fn component(sim: &mut Sim, entity: Entity, name: &str) -> Option<Value> {
    let entry = sim.registry().get(name)?;
    let value = entry.copy(&sim.world, Some(entity))?;
    Some(sim.registry().to_json(value.as_partial_reflect()))
}

fn field_holds(sim: &mut Sim, f: &FieldRule) -> bool {
    let entity = match (&f.name, f.entity) {
        (Some(n), _) => named(sim, n).first().map(|x| x.1),
        (None, Some(id)) => {
            let mut q = sim.world.query::<(Entity, &SceneId)>();
            q.iter(&sim.world).find(|(_, s)| s.0 == id).map(|(e, _)| e)
        }
        (None, None) => None,
    };
    let Some(entity) = entity else { return false };
    let comp = f.path.split('.').next().unwrap_or("");
    let Some(v) = component(sim, entity, comp) else {
        return false;
    };
    let mut map = BTreeMap::new();
    map.insert(comp.to_string(), v);
    holds(lookup(&map, &f.path).as_ref(), f.op, &f.value)
}

/// New events since absolute position `from`; returns the new end.
fn events_since(sim: &Sim, from: u64, mut each: impl FnMut(&engine_core::module::EngineEvent)) -> u64 {
    let log = sim.events();
    let skip = from.saturating_sub(log.dropped) as usize;
    for e in log.events.iter().skip(skip) {
        each(e);
    }
    log.end()
}

/// Queues `choice` as direct action events at `tick`, only the actions that change.
fn press(
    sim: &mut Sim,
    tick: u64,
    actions: &[ActionChoice],
    now: &mut [f32],
    choice: &[f32],
) -> Result<(), Errors> {
    for (i, a) in actions.iter().enumerate() {
        if now[i] != choice[i] {
            now[i] = choice[i];
            crate::engine::queue_live(sim, tick, &a.action, true, choice[i])?;
        }
    }
    Ok(())
}

/// What the bot asks for: `self.state.press` of its entity, as (action, value).
fn bot_press(sim: &mut Sim, bot: u64) -> Vec<(String, f32)> {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    let Some(e) = q.iter(&sim.world).find(|(_, s)| s.0 == bot).map(|(e, _)| e) else {
        return Vec::new();
    };
    let Some(state) = component(sim, e, "ScriptState") else {
        return Vec::new();
    };
    let mut map = BTreeMap::new();
    map.insert("ScriptState".to_string(), state);
    match lookup(&map, "ScriptState.data.press") {
        Some(Value::Object(m)) => m
            .into_iter()
            .filter_map(|(k, v)| v.as_f64().map(|x| (k, x as f32)))
            .collect(),
        _ => Vec::new(),
    }
}

fn play_one(agent: &Agent, ctx: &Ctx, tally: &mut Tally, acc: &mut Acc) -> Result<End, Errors> {
    if *ctx.player == Player::Explorer {
        return explore(agent, ctx, tally, acc);
    }
    let (mut sim, bot) = load(agent, ctx)?;
    let goal = ctx.goal;
    let s = ctx.settings;
    // The player's own generator: its own stream per seed and player, apart from the game's.
    let mut rng = SimRng::new(ctx.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (ctx.index + 1));
    let mut walk = Walk::default();
    let mut now = vec![0.0f32; goal.actions.len()];
    let mut bot_now: BTreeMap<String, f32> = BTreeMap::new();
    let mut seen_events = sim.events().end();
    let mut pickups_left: BTreeSet<u64> = BTreeSet::new();
    let mut pickups_known = false;
    let mut last: Option<(Cell, u16)> = None;
    let mut cell: Cell = [0; 3];
    let mut end = End::Timeout;
    let mut won_at = None;
    let mut tick = 0u64;
    'run: while tick < goal.ticks {
        if ctx.started.elapsed().as_secs_f64() > ctx.limit {
            end = End::Cut;
            break;
        }
        // Where the player is now.
        if let Some(&(_, _, at)) = named(&mut sim, &goal.track).first() {
            cell = cell_of(at, s.cell);
        }
        *tally.visits.entry(cell).or_insert(0) += 1;
        let new = walk.visit(cell, tick);
        if let Some(prev) = last {
            walk.window_tried.insert(prev);
        }
        acc.cells_seen = acc.cells_seen.max(walk.visits.len());
        // Pickups: listed once the game has spawned them, then each one gone is reached.
        if let Some(name) = &goal.pickups {
            let here: BTreeSet<u64> = named(&mut sim, name).iter().map(|x| x.0).collect();
            if !pickups_known && tick > 0 {
                for (id, _, at) in named(&mut sim, name) {
                    tally.pickups.entry(id).or_insert(cell_of(at, s.cell));
                }
                pickups_known = true;
            }
            for id in pickups_left.difference(&here) {
                tally.reached.insert(*id);
            }
            pickups_left = here;
        }
        // Stalls and dead ends.
        if !new && tick - walk.last_new >= s.stall && !walk.stalled {
            walk.stalled = true;
            *acc.stalls.entry(cell).or_insert(0) += 1;
        }
        let n = ctx.choices.len();
        if walk.stalled && n > 0 && *ctx.player == Player::Random && walk.closed(n) {
            if walk.window.len() < walk.visits.len() {
                let mid = walk.middle().unwrap_or(cell);
                let e = acc.dead_ends.entry(mid).or_insert((walk.window.len(), 0));
                e.1 += 1;
                end = End::Trapped;
            } else {
                end = End::Exhausted;
            }
            break;
        }
        // The player's choice for the next period.
        match ctx.player {
            Player::Random | Player::Explorer => {
                let k = (rng.next_u64() % n as u64) as u16;
                press(&mut sim, tick, &goal.actions, &mut now, &ctx.choices[k as usize])?;
                last = Some((cell, k));
            }
            Player::Script { .. } => {
                if let Some(id) = bot {
                    for (action, v) in bot_press(&mut sim, id) {
                        if bot_now.get(&action) != Some(&v) {
                            crate::engine::queue_live(&mut sim, tick, &action, true, v)?;
                            bot_now.insert(action, v);
                        }
                    }
                }
            }
            Player::Input { .. } => {}
        }
        // Play one period, watching events every tick for the win and deaths.
        for _ in 0..s.every {
            // Where the player stands before the tick: a death moves it (home, a respawn).
            let here = named(&mut sim, &goal.track)
                .first()
                .map_or(cell, |x| cell_of(x.2, s.cell));
            sim.step();
            tick += 1;
            let mut died = false;
            let mut lost_now = false;
            seen_events = events_since(&sim, seen_events, |e| {
                if let Rule::Event(kind) = &goal.win
                    && &e.kind == kind
                    && won_at.is_none()
                    && !lost_now
                {
                    won_at = Some(e.tick);
                }
                // A lose event ends the run where it happens: a win after it is not a win.
                if let Some(Rule::Event(kind)) = &goal.lose
                    && &e.kind == kind
                    && won_at.is_none()
                {
                    lost_now = true;
                }
                if goal.deaths.iter().any(|d| d == &e.kind) {
                    died = true;
                }
            });
            if died {
                *acc.deaths.entry(here).or_insert(0) += 1;
                tally.deaths.insert(here);
            }
            if lost_now {
                end = End::Lost;
                break 'run;
            }
            if won_at.is_some() {
                end = End::Won;
                break 'run;
            }
            if tick >= goal.ticks {
                break;
            }
        }
        if let Rule::Field(f) = &goal.win
            && field_holds(&mut sim, f)
        {
            won_at = Some(tick);
            end = End::Won;
            break;
        }
        let lost = match &goal.lose {
            Some(Rule::Field(f)) => field_holds(&mut sim, f),
            Some(Rule::Event(_)) | None => false,
        };
        if lost {
            end = End::Lost;
            break;
        }
    }
    acc.runs += 1;
    match end {
        End::Won => acc.wins.push(won_at.unwrap_or(tick)),
        End::Lost => acc.losses += 1,
        End::Timeout => acc.timeouts += 1,
        End::Trapped => acc.trapped += 1,
        End::Exhausted => acc.exhausted += 1,
        End::Cut => {}
    }
    Ok(end)
}

/// One PNG of visits per cell over every run: dark to bright by visits (log scale), death
/// cells red, pickups never reached cyan. The two axes with the widest spread are shown.
fn write_heatmap(agent: &Agent, out: &str, tally: &Tally) -> Result<Heatmap, Errors> {
    if !out.ends_with(".png") {
        return Err(bad(
            format!("heat map `{out}` is not a .png"),
            "name a .png file in the project",
        ));
    }
    let mut cells: Vec<Cell> = tally.visits.keys().copied().collect();
    cells.extend(tally.pickups.values().copied());
    let (lo, hi) = cells
        .iter()
        .fold(([i32::MAX; 3], [i32::MIN; 3]), |(mut lo, mut hi), c| {
            for i in 0..3 {
                lo[i] = lo[i].min(c[i]);
                hi[i] = hi[i].max(c[i]);
            }
            (lo, hi)
        });
    let span = |i: usize| {
        if cells.is_empty() {
            1
        } else {
            (hi[i] - lo[i]) as i64 + 1
        }
    };
    // The two widest axes, x before y before z on ties.
    let mut axes = [0usize, 1, 2];
    axes.sort_by(|&a, &b| span(b).cmp(&span(a)).then(a.cmp(&b)));
    let (u, v) = if axes[0] < axes[1] {
        (axes[0], axes[1])
    } else {
        (axes[1], axes[0])
    };
    let w = (span(u) as usize).min(HEAT_MAX_SIDE / HEAT_PX);
    let h = (span(v) as usize).min(HEAT_MAX_SIDE / HEAT_PX);
    let mut grid = vec![0u32; w * h];
    let at = |c: &Cell| -> Option<usize> {
        let x = (c[u] - lo[u]) as usize;
        let y = (c[v] - lo[v]) as usize;
        (x < w && y < h).then(|| (h - 1 - y) * w + x)
    };
    for (c, &n) in &tally.visits {
        if let Some(i) = at(c) {
            grid[i] = grid[i].saturating_add(n);
        }
    }
    let top = grid.iter().copied().max().unwrap_or(0).max(1);
    let mut mark = vec![0u8; w * h];
    for c in &tally.deaths {
        if let Some(i) = at(c) {
            mark[i] = 1;
        }
    }
    for (id, c) in &tally.pickups {
        if !tally.reached.contains(id)
            && let Some(i) = at(c)
        {
            mark[i] = 2;
        }
    }
    let (pw, ph) = (w * HEAT_PX, h * HEAT_PX);
    let mut rgba = vec![0u8; pw * ph * 4];
    let scale = ((top as f32) + 1.0).ln();
    for y in 0..ph {
        for x in 0..pw {
            let i = (y / HEAT_PX) * w + x / HEAT_PX;
            let t = ((grid[i] as f32) + 1.0).ln() / scale;
            let edge = x % HEAT_PX == 0 || y % HEAT_PX == 0;
            let px = match mark[i] {
                1 if !edge => [230, 40, 40],
                2 if !edge => [40, 220, 230],
                _ if grid[i] == 0 => [20, 20, 24],
                _ => [
                    (60.0 + 195.0 * t) as u8,
                    (30.0 + 200.0 * t * t) as u8,
                    (40.0 * (1.0 - t)) as u8,
                ],
            };
            let o = (y * pw + x) * 4;
            rgba[o..o + 3].copy_from_slice(&px);
            rgba[o + 3] = 255;
        }
    }
    let bytes = engine_assets::encode_png(pw as u32, ph as u32, &rgba);
    agent.write_file(out, &bytes)?;
    let name = ["x", "y", "z"];
    Ok(Heatmap {
        path: out.to_string(),
        width: pw,
        height: ph,
        axes: format!("{}{}", name[u], name[v]),
    })
}
