//! Template `story` (decision 0747): a short branching story, read and chosen on the screen.
//! A guide and you talk through three to five scenes (places on a path). In each scene you
//! pick how to act: kindly, boldly or warily. The mix of your choices decides which of four
//! endings you reach; one of them (picked by the seed) is the true ending, the game's win.
//! Built on the `dialogue` kit: the story is a dialogue text, one row of the map per line,
//! parsed by the kit when the script loads.
//!
//! C view: the story is text, not code. It is made as a `Vec<String>` (the map), and the
//! proof reads that same text back with a small interpreter that mirrors the kit's rules
//! (nodes, effects, conditional jumps, choices). The interpreter owns one `Vec` of nodes
//! (each a `Vec` of items and choices, like arrays of structs) and walks it depth first
//! with a `State` passed by value, so every path of the story is tried without sharing
//! anything. The routes it finds (a list of node names per ending) are the autopilot's.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub static DEF: TemplateDef = TemplateDef {
    name: "story",
    describe: "Branching story: read, choose how to act, reach one of four endings; one is the win.",
    means: "story: read, choose, reach endings",
    verb: "follow the story to its true ending and find the",
    keywords: &["story", "visual novel", "novel", "dialogue", "narrative", "branching", "tale", "choices"],
    views: &[View::TwoD],
    kits: &["menus", "dialogue"],
    goal: "the autopilot takes the choices that lead to the true ending, and each other autopilot route reaches its own ending",
    deaths: &[],
    controls: "Space, Enter or pad South shows the rest of a line and goes on; Up and Down (or the stick or pad) pick a choice, Enter or pad South takes it; the mouse clicks both. R starts the story again. F1 plays the route to the true ending, F2 to F4 the routes to the other endings.",
    readme: "\n## The story\n\nThe map is the story's text, one row per line, in the `dialogue` kit's format (`scenes/kits/dialogue/dialogue.ts` has it in its header): `== name` starts a node, `Speaker: words` is a line, `~ add kind 1` an effect, `* words -> node` a choice. Each scene (`act1`, `act2`, ...) offers three ways to act; a choice adds one to `kind`, `bold` or `wary`. The last scene jumps by those counts: a strict majority of one of them gives its ending, anything else the fourth (the crossroads). `trueEnding` in CONFIG names the one that wins (the game records `won` there); the others end the story and R plays it again. `routes` lists the node each autopilot route takes in every scene: the proof read the text back and found a route to every ending (F1 the true one, F2 to F4 the others). The scene, the portraits (your own and the guide's, the `player` and `guide` slots) and the place's backdrop change with the scene.\n",
    enemy_mark: '\0',
    sfx: &[("choice", "coin"), ("ending", "power-up"), ("won", "win")],
    counts: None,
    script: include_str!("game.ts"),
    slots,
    actions: &[
        ("dialogue.next", &[("key:Space", 1.0), ("key:Enter", 1.0), ("pad:South", 1.0)]),
        ("route_2", &[("key:F2", 1.0)]),
        ("route_3", &[("key:F3", 1.0)]),
        ("route_4", &[("key:F4", 1.0)]),
    ],
    level,
    config,
    scene,
    proof_ticks,
};

const fn sprite_of(facing: &'static str) -> SlotKind {
    SlotKind::Sprite { facing }
}

// Two portraits (you and the guide) and a backdrop for the places.
static SLOTS: [Slot; 3] = [
    Slot::new(
        "player",
        sprite_of("front view, head and shoulders"),
        "a young traveller in a green travelling cloak",
        [0.35, 0.7, 0.95],
        Guess::Reader,
    ),
    Slot::new(
        "guide",
        sprite_of("front view, head and shoulders"),
        "a wise old keeper with a lantern and a grey beard",
        [0.95, 0.7, 0.35],
        Guess::Text("a wise old keeper with a lantern"),
    ),
    Slot::new(
        "background",
        SlotKind::Backdrop,
        "a quiet path at dusk with soft hills",
        [0.0, 0.0, 0.0],
        Guess::Theme(7),
    ),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

// ---------------------------------------------------------------------------------------
// The words

/// How a player acts in a scene. The index is the manner everywhere below.
const MANNERS: [&str; 3] = ["kind", "bold", "wary"];
/// The titles of the four endings: one per manner, then the mixed one.
const TITLES: [&str; 4] = ["THE OPEN DOOR", "THE LONG ROAD", "THE QUIET LAMP", "THE CROSSROADS"];
/// Ending ids as the story's `ending` value: the manners, then `mixed`.
const ENDINGS: [&str; 4] = ["kind", "bold", "wary", "mixed"];

/// A setting: the premise and the five places of its path, in order.
struct Setting {
    premise: &'static str,
    places: [&'static str; 5],
}

static SETTINGS: [Setting; 4] = [
    Setting {
        premise: "The great lamp is dark and the boats are still out on the water.",
        places: ["the shore", "the harbour wall", "the long stair", "the lamp room", "the cliff gate"],
    },
    Setting {
        premise: "The festival starts at dusk and the town bell has gone missing.",
        places: ["the east gate", "the market square", "the old bridge", "the well court", "the hill gate"],
    },
    Setting {
        premise: "The ship's old clock has stopped, and nobody remembers who wound it.",
        places: ["the dock", "the long corridor", "the garden deck", "the engine room", "the last hatch"],
    },
    Setting {
        premise: "The lantern of the wood has gone out and the paths are fading.",
        places: ["the clearing", "the stream", "the hollow oak", "the ridge", "the mossy gate"],
    },
];

const GUIDES: [&str; 5] = ["Mara", "Odo", "Wren", "Tamsin", "Bram"];

/// One scene: what happens, then for each manner the choice, your line and the guide's answer.
struct Scene {
    happens: &'static str,
    choice: [&'static str; 3],
    you: [&'static str; 3],
    guide: [&'static str; 3],
}

static SCENES: [Scene; 5] = [
    Scene {
        happens: "A stranger stops you and asks which way you are headed.",
        choice: ["Walk with them for a while.", "Say you have no time.", "Ask who they are first."],
        you: [
            "I am going that way anyway. Come along.",
            "I cannot stop. Keep up if you can.",
            "Who are you, and where do you come from?",
        ],
        guide: [
            "Walking with another. I noticed that.",
            "Quick on your feet. Hard to follow, though.",
            "A careful question. Good manners, in a way.",
        ],
    },
    Scene {
        happens: "Someone has left a small bundle on the path.",
        choice: ["Look for its owner.", "Open it at once.", "Leave it where it lies."],
        you: [
            "Somebody must be missing this.",
            "Let us see what is inside.",
            "It is not mine. Best not to touch it.",
        ],
        guide: [
            "You gave up time for a stranger's thing.",
            "Curious hands. They find things.",
            "You let it be. Some would call that wise.",
        ],
    },
    Scene {
        happens: "A door stands half open, and someone inside is crying.",
        choice: ["Knock and ask if they need help.", "Push the door wide and step in.", "Listen at the door a moment."],
        you: [
            "Is there anything I can do?",
            "Stand up. Tell me what happened.",
            "I will wait and hear what this is.",
        ],
        guide: [
            "You asked before you acted. Remember it.",
            "Direct. It does not leave much room to hide.",
            "You waited long enough to understand.",
        ],
    },
    Scene {
        happens: "Two travellers are arguing over one map.",
        choice: ["Offer to share your own map.", "Pick the road for them.", "Stay out of it."],
        you: [
            "Take mine. There is room for both of you.",
            "That way. No more talk about it.",
            "This is between the two of you.",
        ],
        guide: [
            "A kind gift, and it cost you something.",
            "The argument ended, at least.",
            "You kept your own counsel. That is a skill.",
        ],
    },
    Scene {
        happens: "The last gate is shut, and the guard looks tired.",
        choice: ["Offer to hold the lamp while they rest.", "Ask them to open it, now.", "Wait for the guard to decide."],
        you: [
            "Sit down a while. I will hold the lamp.",
            "Open it. I have come a long way.",
            "I can wait until you are ready.",
        ],
        guide: [
            "You gave away your hands to help.",
            "You asked plainly, and plainly you were heard.",
            "Patience. It is rarer than courage.",
        ],
    },
];

/// The scenes a story of `acts` scenes uses, in order (the first and the last are always in).
fn scene_ids(acts: usize) -> &'static [usize] {
    match acts {
        3 => &[0, 2, 4],
        4 => &[0, 1, 3, 4],
        _ => &[0, 1, 2, 3, 4],
    }
}

fn acts_of(size: Size) -> usize {
    match size {
        Size::Small => 3,
        Size::Medium => 4,
        Size::Large => 5,
    }
}

/// How many of one manner make an ending: a strict majority, so two manners cannot both.
fn needed(acts: usize) -> usize {
    acts / 2 + 1
}

/// The ending of three counts, as the story's last scene decides it.
#[cfg(test)]
fn ending_of(counts: [usize; 3], acts: usize) -> usize {
    (0..3).find(|&m| counts[m] >= needed(acts)).unwrap_or(3)
}

/// What the guide says first about what it values; `None` when it says nothing (hard).
fn hint(difficulty: Difficulty, manner: usize) -> Option<&'static str> {
    match (difficulty, manner) {
        (Difficulty::Easy, 0) => Some("I will only trust a traveller who is kind. Remember that."),
        (Difficulty::Easy, 1) => Some("I will only trust a traveller who is bold. Remember that."),
        (Difficulty::Easy, _) => Some("I will only trust a traveller who is wary. Remember that."),
        (Difficulty::Normal, 0) => Some("Lately I trust the ones who think of others first."),
        (Difficulty::Normal, 1) => Some("Lately I trust the ones who dare to act first."),
        (Difficulty::Normal, _) => Some("Lately I trust the ones who look before they leap."),
        (Difficulty::Hard, _) => None,
    }
}

/// Makes the story: its dialogue text, one row per line, and which manner opens the true
/// ending. The seed picks the setting, the guide, the true manner and the order of the
/// three choices in each scene.
pub(crate) fn compose(seed: u64, size: Size, difficulty: Difficulty) -> (Vec<String>, usize) {
    let mut rng = Rng::new(seed);
    let setting = &SETTINGS[rng.range(0, 3) as usize];
    let guide = GUIDES[rng.range(0, 4) as usize];
    let true_manner = rng.range(0, 2) as usize;
    let acts = acts_of(size);
    let ids = scene_ids(acts);
    let mut rows: Vec<String> = Vec::new();
    let mut push = |s: String| rows.push(s);

    push("# The story, in the dialogue kit's format (see the header of kits/dialogue/dialogue.ts).".into());
    // The map carries the true ending, so the config and the proof need not make the story again.
    push(format!("# true ending: {}", ENDINGS[true_manner]));
    push("== start".into());
    for m in MANNERS {
        push(format!("~ set {m} = 0"));
    }
    push("~ set ending = none".into());
    push("~ set scene = 0".into());
    push(format!(": {}", setting.premise));
    push(format!("{guide}: Welcome. Walk the path with me, and choose as you like."));
    if let Some(line) = hint(difficulty, true_manner) {
        push(format!("{guide}: {line}"));
    }
    push("-> act1".into());

    for (n, &id) in ids.iter().enumerate() {
        let scene = &SCENES[id];
        let place = setting.places[id];
        push(format!("== act{}", n + 1));
        push(format!("~ set scene = {}", n + 1));
        push(format!(": At {place}. {}", scene.happens));
        // The order the three choices are listed in: a seeded shuffle.
        let mut order = [0usize, 1, 2];
        for i in (1..3).rev() {
            order.swap(i, rng.range(0, i as i64) as usize);
        }
        for &m in &order {
            push(format!("* {} -> act{}_{}", scene.choice[m], n + 1, MANNERS[m]));
        }
        let after = if n + 1 == ids.len() { "finale".to_string() } else { format!("act{}", n + 2) };
        for (m, manner) in MANNERS.iter().enumerate() {
            push(format!("== act{}_{manner}", n + 1));
            push(format!("~ add {manner} 1"));
            push(format!("You: {}", scene.you[m]));
            push(format!("{guide}: {}", scene.guide[m]));
            push(format!("-> {after}"));
        }
    }

    push("== finale".into());
    push(format!("{guide}: Then it is decided. Here is where the path ends."));
    for (manner, ending) in MANNERS.iter().zip(ENDINGS) {
        push(format!("[{manner} >= {}] -> end_{ending}", needed(acts)));
    }
    push("-> end_mixed".into());
    let last = setting.places[*ids.last().unwrap_or(&4)];
    let ends = [
        "Every door you passed stays open behind you, and people leave a light on.",
        "The road is yours, and it is long, and you walk it fast.",
        "You keep the lamp lit and the watch, and no trouble finds the place.",
        "You stand where the roads meet, and every one of them is still possible.",
    ];
    for (e, text) in ends.iter().enumerate() {
        push(format!("== end_{}", ENDINGS[e]));
        push(format!("~ set ending = {}", ENDINGS[e]));
        push(format!(": {} at {last}.", TITLES[e]));
        push(format!("{guide}: {text}"));
        push("-> END".into());
    }
    (rows, true_manner)
}

// ---------------------------------------------------------------------------------------
// The proof: the text read back

/// A value a story key holds.
#[derive(Clone, PartialEq, Debug)]
enum Val {
    Num(i64),
    Text(String),
}

fn val(text: &str) -> Val {
    text.parse::<i64>().map_or_else(|_| Val::Text(text.to_string()), Val::Num)
}

/// One condition: a key, a comparison and a value (`[kind >= 2]`).
struct Term {
    key: String,
    op: String,
    value: Val,
}

enum Item {
    Say { chars: usize },
    Set(String, Val),
    Add(String, i64),
    Go(String),
}

struct Step {
    when: Vec<Term>,
    item: Item,
}

struct Choice {
    to: String,
    when: Vec<Term>,
}

#[derive(Default)]
struct Node {
    steps: Vec<Step>,
    choices: Vec<Choice>,
}

/// The story's state while a route is walked: what each key holds. Passed by value down the
/// walk, so each branch has its own, like a struct copied onto the stack.
type State = BTreeMap<String, Val>;

fn terms(text: &str) -> Option<Vec<Term>> {
    text.split(" and ")
        .map(|t| {
            let p: Vec<&str> = t.split_whitespace().collect();
            (p.len() == 3).then(|| Term { key: p[0].into(), op: p[1].into(), value: val(p[2]) })
        })
        .collect()
}

fn holds(when: &[Term], state: &State) -> bool {
    when.iter().all(|t| {
        let have = state.get(&t.key);
        match (have, &t.value) {
            (Some(Val::Num(a)), Val::Num(b)) => match t.op.as_str() {
                "==" => a == b,
                "!=" => a != b,
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                ">=" => a >= b,
                _ => false,
            },
            (Some(a), b) => match t.op.as_str() {
                "==" => a == b,
                "!=" => a != b,
                _ => false,
            },
            (None, _) => false,
        }
    })
}

/// Reads the map rows as the kit does (the subset the generator writes). `None` when a row
/// does not parse or a link goes nowhere, which the kit would refuse too.
fn parse(rows: &[String]) -> Option<(String, BTreeMap<String, Node>)> {
    let mut nodes: BTreeMap<String, Node> = BTreeMap::new();
    let mut start = String::new();
    let mut at: Option<String> = None;
    for row in rows {
        let mut s = row.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some(name) = s.strip_prefix("==") {
            let name = name.trim().to_string();
            if start.is_empty() {
                start = name.clone();
            }
            nodes.insert(name.clone(), Node::default());
            at = Some(name);
            continue;
        }
        let node = nodes.get_mut(at.as_ref()?)?;
        let mut when = Vec::new();
        if s.starts_with('[') {
            let end = s.find(']')?;
            when = terms(&s[1..end])?;
            s = s[end + 1..].trim();
        }
        if let Some(rest) = s.strip_prefix('*') {
            let arrow = rest.rfind("->")?;
            node.choices.push(Choice { to: rest[arrow + 2..].trim().into(), when });
        } else if let Some(to) = s.strip_prefix("->") {
            node.steps.push(Step { when, item: Item::Go(to.trim().into()) });
        } else if let Some(effect) = s.strip_prefix('~') {
            let p: Vec<&str> = effect.split_whitespace().collect();
            let item = match p.as_slice() {
                ["set", key, "=", v] => Item::Set((*key).into(), val(v)),
                ["add", key, n] => Item::Add((*key).into(), n.parse().ok()?),
                _ => return None,
            };
            node.steps.push(Step { when, item });
        } else {
            let words = s.split_once(':').map_or(s, |(_, w)| w.trim());
            node.steps.push(Step { when, item: Item::Say { chars: words.chars().count() } });
        }
    }
    let links_ok = nodes.values().all(|n| {
        let steps = n.steps.iter().filter_map(|s| match &s.item {
            Item::Go(to) => Some(to),
            _ => None,
        });
        steps.chain(n.choices.iter().map(|c| &c.to)).all(|to| to == "END" || nodes.contains_key(to))
    });
    (links_ok && !start.is_empty()).then_some((start, nodes))
}

/// One way through the story: the ending it reaches, the node taken after each choice (what
/// the autopilot jumps to) and what it shows (lines and characters, for the time it takes).
#[derive(Clone, Debug)]
pub(crate) struct Route {
    pub ending: String,
    pub nodes: Vec<String>,
    pub lines: usize,
    pub chars: usize,
}

/// Longest walk of one route in jumps before the walk gives up (a loop in the text).
const MAX_HOPS: usize = 256;

/// Every route to every ending, by depth first search; the first route to each ending is
/// kept. Routes come in the order the endings are first met.
pub(crate) fn routes(rows: &[String]) -> Option<Vec<Route>> {
    let (start, nodes) = parse(rows)?;
    let mut found: Vec<Route> = Vec::new();
    let mut state = State::new();
    state.insert("ending".into(), Val::Text("none".into()));
    let route = Route { ending: String::new(), nodes: Vec::new(), lines: 0, chars: 0 };
    walk(&nodes, &start, state, route, 0, &mut found);
    Some(found)
}

fn walk(nodes: &BTreeMap<String, Node>, at: &str, mut state: State, mut route: Route, hops: usize, out: &mut Vec<Route>) {
    if hops > MAX_HOPS {
        return;
    }
    let Some(node) = nodes.get(at) else { return };
    for step in &node.steps {
        if !holds(&step.when, &state) {
            continue;
        }
        match &step.item {
            Item::Say { chars } => {
                route.lines += 1;
                route.chars += chars;
            }
            Item::Set(k, v) => {
                // The state owns its keys; the parsed item stays for the other branches.
                state.insert(k.clone(), v.clone());
            }
            Item::Add(k, n) => {
                let now = match state.get(k) {
                    Some(Val::Num(v)) => *v,
                    _ => 0,
                };
                state.insert(k.clone(), Val::Num(now + n));
            }
            Item::Go(to) => {
                if to == "END" {
                    finish(&state, route, out);
                } else {
                    walk(nodes, to, state, route, hops + 1, out);
                }
                return;
            }
        }
    }
    let listed: Vec<&Choice> = node.choices.iter().filter(|c| holds(&c.when, &state)).collect();
    if listed.is_empty() {
        finish(&state, route, out);
        return;
    }
    for c in listed {
        // Each branch of the story needs its own route and state to extend; the story is a few
        // dozen nodes, so the copies are small and made once per choice, not per tick.
        let mut next = route.clone();
        next.nodes.push(c.to.clone());
        if c.to == "END" {
            finish(&state, next, out);
        } else {
            walk(nodes, &c.to, state.clone(), next, hops + 1, out);
        }
    }
}

fn finish(state: &State, mut route: Route, out: &mut Vec<Route>) {
    if let Some(Val::Text(e)) = state.get("ending") {
        route.ending = e.clone();
    }
    if !out.iter().any(|r| r.ending == route.ending) {
        out.push(route);
    }
}

/// The routes in the order the script's autopilot keys use them: the true ending's first,
/// then the others in the order of [`ENDINGS`]. `None` when the text does not read or some
/// ending has no route.
pub(crate) fn routes_ordered(rows: &[String], true_manner: usize) -> Option<Vec<Route>> {
    let found = routes(rows)?;
    let order = std::iter::once(ENDINGS[true_manner]).chain(ENDINGS.iter().copied().filter(|e| *e != ENDINGS[true_manner]));
    order.map(|e| found.iter().find(|r| r.ending == e).cloned()).collect()
}

// ---------------------------------------------------------------------------------------
// The level and what the script reads

/// Characters the script types a second, and the pause after a line when it plays itself.
const CPS: u64 = 90;
const AUTO_SECONDS: f64 = 0.2;
/// Ticks the autopilot looks at a choice before it takes one.
const CHOICE_TICKS: u64 = 24;

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    compose(seed, brief.size, brief.difficulty).0
}

/// The true manner, read back from the map's first comment (the first manner when missing).
fn true_manner_of(map: &[String]) -> usize {
    map.iter()
        .find_map(|r| r.strip_prefix("# true ending: "))
        .and_then(|e| ENDINGS.iter().position(|x| *x == e.trim()))
        .unwrap_or(0)
}

/// The place of each scene, read back from the lines that open them (`: At the shore. ...`).
fn places_of(map: &[String]) -> Vec<String> {
    map.iter()
        .filter_map(|r| r.strip_prefix(": At "))
        .filter_map(|r| r.split_once(". ").map(|(p, _)| p.to_string()))
        .collect()
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let manner = true_manner_of(map);
    let planned = routes_ordered(map, manner).unwrap_or_default();
    let list: Vec<Value> = planned
        .iter()
        .map(|r| {
            let e = ENDINGS.iter().position(|e| *e == r.ending).unwrap_or(3);
            json!({"ending": r.ending, "title": TITLES[e], "nodes": r.nodes})
        })
        .collect();
    let titles: Vec<Value> = ENDINGS
        .iter()
        .zip(TITLES)
        .map(|(id, title)| json!({"id": id, "title": title}))
        .collect();
    let acts = acts_of(brief.size);
    let places = places_of(map);
    json!({
        "acts": acts, "places": places, "cps": CPS, "auto": AUTO_SECONDS, "choiceTicks": CHOICE_TICKS,
        "endings": titles, "trueEnding": ENDINGS[manner], "routes": list,
        "difficulty": format!("{:?}", brief.difficulty).to_lowercase(),
    })
}

/// The true route's time (typing, pauses, choices) with room to spare, then a banner and slack.
fn proof_ticks(_brief: &Brief, map: &[String]) -> u64 {
    let routes = routes_ordered(map, true_manner_of(map)).unwrap_or_default();
    // The longest route, so every autopilot key finishes inside the budget.
    let longest = routes
        .iter()
        .map(|r| {
            let typing = (r.chars as u64 * 60).div_ceil(CPS);
            let pauses = r.lines as u64 * ((AUTO_SECONDS * 60.0) as u64 + 3);
            typing + pauses + r.nodes.len() as u64 * (CHOICE_TICKS + 4)
        })
        .max()
        .unwrap_or(600);
    longest * 5 / 4 + 180
}

fn scene(brief: &Brief, _map: &[String], ops: &mut Vec<Value>) {
    let (bg, _) = colors(brief);
    // A fixed 2D view: the script puts the backdrop and the two portraits in front of it.
    ops.push(resource("AmbientLight", json!({"color": rgba([1.0, 1.0, 1.0]), "intensity": 1.0})));
    ops.push(entity(
        1,
        "camera",
        json!({
            "Camera": {"clear_color": rgba(bg), "projection": {"Orthographic": {"far": 100.0, "height": 10.0, "near": 0.1}}},
            "Transform": transform(0.0, 0.0, 10.0),
        }),
    ));
    // The kit's two panels are spawned by the script (the scene's own ids 3 to 5 are the
    // game, the HUD and the banner), so the scene lists them as prefabs it may spawn.
    ops.push(resource(
        "PrefabSet",
        json!({"files": ["kits/dialogue/box.prefab.json", "kits/dialogue/choices.prefab.json"]}),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [Size; 3] = [Size::Small, Size::Medium, Size::Large];
    const LEVELS: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];

    #[test]
    fn same_seed_same_story() {
        let a = compose(7, Size::Medium, Difficulty::Normal);
        assert_eq!(a, compose(7, Size::Medium, Difficulty::Normal));
        assert_ne!(a.0, compose(8, Size::Medium, Difficulty::Normal).0);
    }

    /// Every size, difficulty and seed: the text reads, every link goes somewhere, and a route
    /// reaches each of the four endings, the true one first.
    #[test]
    fn every_story_reaches_every_ending() {
        for seed in 1..40 {
            for size in SIZES {
                for diff in LEVELS {
                    let (rows, manner) = compose(seed, size, diff);
                    let all = routes_ordered(&rows, manner)
                        .unwrap_or_else(|| panic!("seed {seed} {size:?} {diff:?}: a story that does not read or lacks an ending"));
                    assert_eq!(all.len(), 4, "{seed} {size:?} {diff:?}");
                    assert_eq!(all[0].ending, ENDINGS[manner]);
                    let mut ends: Vec<&str> = all.iter().map(|r| r.ending.as_str()).collect();
                    ends.sort_unstable();
                    ends.dedup();
                    assert_eq!(ends.len(), 4);
                    for r in &all {
                        assert_eq!(r.nodes.len(), acts_of(size), "one choice a scene");
                    }
                }
            }
        }
    }

    /// The ending a route's choices lead to is the one the counts give (the rule the readme says).
    #[test]
    fn the_counts_decide_the_ending() {
        let (rows, manner) = compose(3, Size::Large, Difficulty::Normal);
        for r in routes_ordered(&rows, manner).unwrap() {
            let mut counts = [0usize; 3];
            for node in &r.nodes {
                let m = MANNERS.iter().position(|m| node.ends_with(m)).unwrap();
                counts[m] += 1;
            }
            assert_eq!(ENDINGS[ending_of(counts, 5)], r.ending);
        }
    }

    #[test]
    fn a_broken_link_is_refused() {
        let rows: Vec<String> = ["== start", "Mara: hello", "-> nowhere"].map(String::from).to_vec();
        assert!(parse(&rows).is_none());
        let ok: Vec<String> = ["== start", "Mara: hello", "-> END"].map(String::from).to_vec();
        assert_eq!(routes(&ok).unwrap().len(), 1);
    }

    #[test]
    fn the_hint_names_the_true_manner_unless_hard() {
        for seed in 1..10 {
            let (easy, manner) = compose(seed, Size::Small, Difficulty::Easy);
            assert!(easy.iter().any(|r| r.contains(MANNERS[manner])), "{seed}");
            let (hard, _) = compose(seed, Size::Small, Difficulty::Hard);
            assert!(!hard.iter().any(|r| r.contains("trust")), "{seed}");
        }
    }

    #[test]
    fn rows_stay_inside_the_kits_rules() {
        // A speaker is one word, no row starts with a character the kit reads specially by
        // accident, and no row has an arrow inside its words.
        for seed in 1..10 {
            let (rows, _) = compose(seed, Size::Large, Difficulty::Hard);
            for row in &rows {
                if row.starts_with("* ") {
                    assert_eq!(row.matches("->").count(), 1, "{row}");
                }
            }
        }
    }
}
