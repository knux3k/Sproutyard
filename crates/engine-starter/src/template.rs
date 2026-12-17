//! Genre templates: asset slots, generation recipes, and the project files of a game.

use crate::{Art, ArtMap, Brief, Template, View, parse_hex};
use serde_json::{Value, json};

pub const CONFIG_BEGIN: &str = "// BEGIN GAME CONFIG";
pub const CONFIG_END: &str = "// END GAME CONFIG";

pub const SCENE: &str = "scenes/main.scene.json";
pub const SCRIPT: &str = "scenes/scripts/game.ts";
/// Scene id of the entity that runs the game script (tests read its `ScriptState`).
pub const GAME_ENTITY: u64 = 3;

/// What a slot's asset is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlotKind {
    /// A sprite with a transparent background (2D), seen as `facing` says.
    Sprite { facing: &'static str },
    /// A seamless texture tile (2D walls, floors, ground).
    Tile { seen: &'static str },
    /// A wide background picture.
    Backdrop,
    /// A 3D model this tall in meters, with this triangle budget.
    Model { height_m: f64, max_triangles: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub name: &'static str,
    pub kind: SlotKind,
    /// Used when the brief does not describe the slot.
    pub default_describe: &'static str,
    /// Placeholder color (linear RGB) until an asset exists.
    pub placeholder: [f32; 3],
    /// Where the keyword reader's description for this slot comes from.
    pub guess: Guess,
}

impl Slot {
    pub const fn new(
        name: &'static str,
        kind: SlotKind,
        default_describe: &'static str,
        placeholder: [f32; 3],
        guess: Guess,
    ) -> Self {
        Self {
            name,
            kind,
            default_describe,
            placeholder,
            guess,
        }
    }
}

/// Where a brief made from a prompt gets a slot's description.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Guess {
    /// The keyword reader fills it from the prompt. Only for the slots it reads: `player`,
    /// `enemy`, `pickup` and `goal`.
    Reader,
    /// The setting's text with this index (5 wall, 6 floor or ground, 7 backdrop).
    Theme(usize),
    /// "a square block of" the setting's text with this index (a 3D wall).
    BlockOf(usize),
    /// This text, whatever the setting.
    Text(&'static str),
}

pub(crate) const TOP: SlotKind = SlotKind::Sprite {
    facing: "seen from directly above",
};
pub(crate) const SIDE: SlotKind = SlotKind::Sprite {
    facing: "side view facing right",
};

/// The asset slots of a template in a view, in a stable order.
pub fn slots(template: Template, view: View) -> Vec<Slot> {
    (template.def().slots)(view).to_vec()
}

/// Whether the brief's template has enemies: an `enemy` slot in its view.
pub fn has_enemies(brief: &Brief) -> bool {
    (brief.template.def().slots)(brief.view)
        .iter()
        .any(|s| s.name == "enemy")
}

/// The description used for a slot: the brief's, or the template default.
pub fn describe<'a>(brief: &'a Brief, slot: &Slot) -> &'a str {
    match brief.assets.get(slot.name) {
        Some(b) if !b.describe.trim().is_empty() => b.describe.trim(),
        _ => slot.default_describe,
    }
}

/// Generation recipes for one slot (`marionette.recipe/1` documents), in build order: a
/// model slot needs its reference image first.
pub fn recipes(brief: &Brief, slot: &Slot) -> Vec<(String, Value)> {
    let what = describe(brief, slot);
    let style = if brief.style.trim().is_empty() {
        String::new()
    } else {
        format!(", {}", brief.style.trim())
    };
    let note = format!(
        "Starter slot `{}` of \"{}\" (game_make, decision 0150).",
        slot.name, brief.title
    );
    match slot.kind {
        SlotKind::Sprite { facing } => vec![(
            slot.name.to_string(),
            json!({
                "format": "marionette.recipe/1", "name": slot.name, "output": "texture",
                "prompt": format!("{what}{style}, single game sprite {facing}, centred, flat plain magenta background (#ff00ff), crisp edges, bold readable silhouette, no text"),
                "texture": {"resize": [256, 256], "remove_background": true},
                "notes": note,
            }),
        )],
        SlotKind::Tile { seen } => vec![(
            slot.name.to_string(),
            json!({
                "format": "marionette.recipe/1", "name": slot.name, "output": "texture",
                "prompt": format!("{what}{style}, seamless tileable game texture seen {seen}, even flat light, no text"),
                "texture": {"resize": [256, 256], "tileable": true},
                "notes": note,
            }),
        )],
        SlotKind::Backdrop => vec![(
            slot.name.to_string(),
            json!({
                "format": "marionette.recipe/1", "name": slot.name, "output": "texture",
                "prompt": format!("{what}{style}, wide side-scrolling game background landscape, no characters, no text"),
                "texture": {"resize": [1024, 512]},
                "notes": note,
            }),
        )],
        SlotKind::Model {
            height_m,
            max_triangles,
        } => {
            let reference = format!("{}_ref", slot.name);
            vec![
                (
                    reference.clone(),
                    json!({
                        "format": "marionette.recipe/1", "name": reference, "output": "image",
                        "prompt": format!("{what}{style}, single object, three-quarter front view, centred, whole object in frame, plain light grey background, soft even studio light, stylised low-poly game asset, clean shapes, no text"),
                        "notes": note,
                    }),
                ),
                (
                    slot.name.to_string(),
                    json!({
                        "format": "marionette.recipe/1", "name": slot.name, "output": "model", "from": reference,
                        "model": {"height_m": height_m, "max_triangles": max_triangles, "max_texture_px": 512},
                        "notes": note,
                    }),
                ),
            ]
        }
    }
}

/// The generated level for a brief and seed.
pub fn level(brief: &Brief, seed: u64) -> Vec<String> {
    (brief.template.def().level)(brief, seed)
}

fn rgb(c: [f32; 3]) -> Value {
    json!([round3(c[0]), round3(c[1]), round3(c[2])])
}

fn round3(v: f32) -> f64 {
    (v as f64 * 1000.0).round() / 1000.0
}

pub(crate) fn rgba(c: [f32; 3]) -> Value {
    json!({"r": round3(c[0]), "g": round3(c[1]), "b": round3(c[2]), "a": 1.0})
}

pub(crate) fn colors(brief: &Brief) -> ([f32; 3], [f32; 3]) {
    let bg = parse_hex(&brief.colors.background).unwrap_or([0.007, 0.01, 0.027]);
    let accent = parse_hex(&brief.colors.accent).unwrap_or([1.0, 0.63, 0.13]);
    (bg, accent)
}

/// Where the game's sound for a recipe is, from the scene's folder.
pub fn sfx_file(recipe: &str) -> String {
    format!("../{SFX_DIR}/{recipe}.wav")
}

/// Folder of a starter game's sound effects, relative to the project.
pub const SFX_DIR: &str = "assets/sfx";

/// The recipes a template's sounds need, once each.
pub fn sfx_recipes(template: Template) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for &(_, recipe) in template.def().sfx {
        if !out.contains(&recipe) {
            out.push(recipe);
        }
    }
    out
}

/// The CONFIG object the template script reads.
pub fn config(brief: &Brief, art: &ArtMap, map: &[String]) -> Value {
    let (bg, accent) = colors(brief);
    let mut arts = serde_json::Map::new();
    for slot in slots(brief.template, brief.view) {
        let a = art.get(slot.name).cloned().unwrap_or(Art::Shape {
            color: slot.placeholder.map(f64::from),
        });
        // A backdrop placeholder is no backdrop at all: the clear color shows.
        if slot.kind == SlotKind::Backdrop && matches!(a, Art::Shape { .. }) {
            continue;
        }
        let k = brief.assets.get(slot.name).and_then(|b| b.scale).unwrap_or(1.0);
        let a = match a {
            Art::Shape { color } => Art::Shape {
                color: color.map(|c| (c * 1000.0).round() / 1000.0),
            },
            Art::Model { asset, scale } => Art::Model {
                asset,
                scale: ((scale * k as f64) * 1000.0).round() / 1000.0,
            },
            other => other,
        };
        let mut v = serde_json::to_value(&a).unwrap_or_default();
        if k != 1.0 && !matches!(a, Art::Model { .. }) {
            v["scale"] = json!(round3(k));
        }
        arts.insert(slot.name.into(), v);
    }
    let words = json!({
        "pickups": brief.words.pickups.to_uppercase(),
        "win": brief.words.win,
        "lose": brief.words.lose,
    });
    // Event to sound file, from the scene's folder (the player's base).
    let sfx: serde_json::Map<String, Value> = brief
        .template
        .def()
        .sfx
        .iter()
        .map(|&(event, recipe)| (event.to_string(), json!(sfx_file(recipe))))
        .collect();
    let common = json!({
        "title": brief.title,
        "sfx": Value::Object(sfx),
        "map": map,
        "words": words,
        "colors": {"background": rgb(bg), "accent": rgb(accent)},
        "art": Value::Object(arts),
    });
    let Value::Object(mut out) = common else {
        return common;
    };
    let extra = (brief.template.def().config)(brief, map);
    if let Value::Object(extra) = extra {
        out.extend(extra);
    }
    Value::Object(out)
}

/// The script's config block (between the markers, inclusive).
pub fn config_block(config: &Value) -> String {
    // One map row per line keeps the level readable and diffs small.
    let mut text = serde_json::to_string_pretty(config).unwrap_or_default();
    text = compact_arrays(&text);
    format!("{CONFIG_BEGIN}\nconst CONFIG: any = {text};\n{CONFIG_END}")
}

/// Puts short arrays of numbers (colors, regions) on one line.
fn compact_arrays(pretty: &str) -> String {
    let mut out = String::new();
    let mut lines = pretty.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim_end().ends_with('[') {
            let mut items = Vec::new();
            let mut tail = String::new();
            let mut ok = true;
            let mut look = lines.clone();
            for l in look.by_ref() {
                let t = l.trim();
                if t.starts_with(']') {
                    tail = t.to_string();
                    break;
                }
                let v = t.trim_end_matches(',');
                if v.parse::<f64>().is_err() {
                    ok = false;
                    break;
                }
                items.push(v.to_string());
            }
            if ok && !tail.is_empty() && items.len() <= 4 {
                for _ in 0..=items.len() {
                    lines.next();
                }
                out.push_str(line.trim_end());
                out.push_str(&items.join(", "));
                out.push_str(&tail);
                out.push('\n');
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// The template script with its config block filled in.
pub fn script(brief: &Brief, config: &Value) -> String {
    let source = brief.template.def().script;
    // The templates carry the config markers (tested); without them the script is unchanged.
    replace_config(source, &config_block(config)).unwrap_or_else(|| source.to_string())
}

/// Replaces the config block of a script, keeping everything else. `None` when the markers
/// are missing.
pub fn replace_config(source: &str, block: &str) -> Option<String> {
    let a = source.find(CONFIG_BEGIN)?;
    let b = source[a..].find(CONFIG_END)? + a + CONFIG_END.len();
    Some(format!("{}{}{}", &source[..a], block, &source[b..]))
}

/// The config block (markers included) as it stands in a script.
pub fn current_config(source: &str) -> Option<&str> {
    let a = source.find(CONFIG_BEGIN)?;
    let b = source[a..].find(CONFIG_END)? + a + CONFIG_END.len();
    Some(&source[a..b])
}

fn binding(input: &str, scale: f64) -> Value {
    json!({"input": input, "scale": scale})
}

/// The input map (`scenes/main.actions.json`).
pub fn actions(template: Template) -> Value {
    let mut actions = serde_json::Map::new();
    actions.insert(
        "move_x".into(),
        json!({"bindings": [binding("key:KeyD", 1.0), binding("key:KeyA", -1.0), binding("key:ArrowRight", 1.0), binding("key:ArrowLeft", -1.0), binding("axis:LeftStickX", 1.0)]}),
    );
    for (name, bindings) in template.def().actions {
        let list: Vec<Value> = bindings
            .iter()
            .map(|&(input, scale)| binding(input, scale))
            .collect();
        actions.insert((*name).into(), json!({ "bindings": list }));
    }
    // Start opens the pause menu when the menus kit is in the game, so restart moves to North.
    let menus = crate::menus::enabled(template.def());
    let restart_pad = if menus { "pad:North" } else { "pad:Start" };
    actions.insert(
        "restart".into(),
        json!({"bindings": [binding("key:KeyR", 1.0), binding(restart_pad, 1.0)]}),
    );
    if menus {
        for (name, bindings) in crate::menus::actions() {
            let list: Vec<Value> = bindings.iter().map(|&(i, s)| binding(i, s)).collect();
            actions.insert(name.into(), json!({ "bindings": list }));
        }
    }
    actions.insert("autoplay".into(), json!({"bindings": [binding("key:F1", 1.0)]}));
    json!({"format": "marionette.input-map", "version": 1, "actions": Value::Object(actions)})
}

pub(crate) fn transform(x: f64, y: f64, z: f64) -> Value {
    json!({"translation": {"x": x, "y": y, "z": z}, "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}})
}

pub(crate) fn entity(id: u64, name: &str, components: Value) -> Value {
    json!({"op": "entity_create", "input": {"scene": SCENE, "id": id, "name": name, "components": components}})
}

pub(crate) fn resource(name: &str, value: Value) -> Value {
    json!({"op": "resource_set", "input": {"scene": SCENE, "resource": name, "value": value}})
}

/// The scene of a board seen from above (the puzzle and tower templates): lights, a camera
/// that holds the whole map in view, and the floor slab under it.
pub(crate) fn board_scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    // The whole map in view from the south, 62 degrees down, like the 3D maze.
    let tan_half_v = (22.5f64).to_radians().tan();
    let tan_half_h = tan_half_v * 16.0 / 9.0;
    let d = ((w / 2.0 + 0.5) / tan_half_h).max((h / 2.0 + 1.5) / tan_half_v) * 1.05;
    let pitch = 62f64.to_radians();
    let (cy, cz) = (
        (d * pitch.sin() * 100.0).round() / 100.0,
        (d * pitch.cos() * 100.0).round() / 100.0,
    );
    let sky = [bg[0] * 0.5 + 0.35, bg[1] * 0.5 + 0.38, bg[2] * 0.5 + 0.45];
    ops.push(resource(
        "AmbientLight",
        json!({"color": rgba(sky), "intensity": 0.25}),
    ));
    ops.push(resource("SkyLight", json!({"sky": rgba(sky), "ground": rgba([bg[0] + 0.05, bg[1] + 0.04, bg[2] + 0.03]), "intensity": 0.6})));
    ops.push(resource(
        "Shadows",
        json!({"distance": (w.max(h) * 0.8).ceil(), "resolution": 2048, "softness": 1.5}),
    ));
    ops.push(resource("ToneMapping", json!({"exposure": 1.0})));
    ops.push(resource("Bloom", json!({"intensity": 0.15, "threshold": 1.0})));
    ops.push(entity(
        1,
        "camera",
        json!({
            "Camera": {"clear_color": rgba(bg), "projection": {"Perspective": {"far": 200.0, "fov_y_degrees": 45.0, "near": 0.1}}},
            "LookAt": {"target": {"x": 0.0, "y": 0.0, "z": 0.3}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
            "Transform": transform(0.0, cy, cz),
        }),
    ));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": 0.35, "y": -1.0, "z": -0.45}, "illuminance": 1.6}}),
    ));
    let floor = [0, 1, 2].map(|i| bg[i] * 0.8 + accent[i] * 0.04 + 0.05);
    let mut slab = transform(0.0, -0.1, 0.0);
    slab["scale"] = json!({"x": w, "y": 0.2, "z": h});
    ops.push(entity(
        6,
        "floor",
        json!({"Transform": slab, "Model": {"asset": "primitive:cube"},
               "Material": {"base_color": rgba(floor), "metallic": 0.0, "roughness": 0.9}}),
    ));
}

/// The scene recipe (`build.ops.json`, format `marionette.ops`). The level itself is spawned
/// by the script, so the scene holds only the camera, lights, HUD and the game entity.
pub fn build_ops(brief: &Brief, map: &[String]) -> Value {
    let (_, accent) = colors(brief);
    // The title scene comes first: a person's own operations run after the main scene's.
    let menus = crate::menus::enabled(brief.template.def());
    let mut ops = if menus {
        crate::menus::title_ops(brief)
    } else {
        Vec::new()
    };
    ops.extend([
        json!({"op": "scene_create", "input": {"scene": SCENE}}),
        resource("FixedStep", json!({"dt": 0.016666668})),
        resource("InputConfig", json!({"action_map": "main.actions.json"})),
    ]);
    (brief.template.def().scene)(brief, map, &mut ops);
    ops.push(entity(
        GAME_ENTITY,
        "game",
        json!({"Script": {"path": "scripts/game.ts"}}),
    ));
    ops.push(entity(
        4,
        "hud",
        json!({"UiNode": {"anchor": "TopLeft", "layer": 1, "offset": {"x": 12, "y": 10}, "size": {"x": 700, "y": 18}}, "UiText": {"color": rgba(accent), "size": 18, "text": ""}}),
    ));
    ops.push(entity(
        5,
        "banner",
        json!({"UiNode": {"anchor": "Center", "layer": 1, "offset": {"x": 0, "y": -60}, "size": {"x": 700, "y": 32}}, "UiText": {"color": rgba(accent), "size": 32, "text": ""}}),
    ));
    if menus {
        ops.extend(crate::menus::game_ops(SCENE, brief));
    }
    ops.push(json!({"op": "scene_validate", "input": {"scene": SCENE}}));
    json!({"format": "marionette.ops", "version": 1, "ops": ops})
}

/// Presses F1 (autopilot) on the first tick.
pub fn autoplay_inputs() -> Value {
    json!({"format": "marionette.input-events", "version": 1, "events": [
        {"tick": 0, "input": "key:F1", "value": 1},
        {"tick": 2, "input": "key:F1", "value": 0},
    ]})
}

/// The autopilot test: it wins by `ticks`, with this state hash.
pub fn autoplay_test(ticks: u64, hash: &str) -> Value {
    json!({
        "scene": SCENE, "seed": 1, "ticks": ticks, "input": "tests/autoplay.inputs.json",
        "assertions": [
            {"event": {"kind": crate::templates::WIN_EVENT}},
            // The main events have sounds (decision 0501): the win and the pickups ask for one.
            {"event": {"kind": "sound_request", "at_least": 2}},
            {"field": {"entity": GAME_ENTITY, "path": "ScriptState.data.result", "op": "eq", "value": "won"}},
            {"state_hash": hash},
        ],
    })
}

/// The idle test: nobody touches the controls and the game is not won.
pub fn idle_test(ticks: u64, hash: &str) -> Value {
    json!({
        "scene": SCENE, "seed": 1, "ticks": ticks,
        "assertions": [
            {"event": {"kind": crate::templates::WIN_EVENT, "at_most": 0}},
            {"state_hash": hash},
        ],
    })
}

pub const IDLE_TICKS: u64 = 1200;

/// The playtest goal file (`tests/main.playtest.json`, decision 0639): the win rule every
/// template follows, the moves a player has, the deaths and pickups to place, and three
/// players. The autopilot's key replayed as input is the yardstick the other two are read
/// against. `ticks` is the proof budget of the level; the explorer heads for the entity
/// named `goal` and may simulate eight times that, choosing every 6 ticks (decision 0639).
pub fn playtest_goal(template: Template, ticks: u64) -> Value {
    let def = template.def();
    let mut actions = vec![json!({"action": "move_x", "values": [-1, 0, 1]})];
    for (name, bindings) in def.actions {
        // A template may bind `move_x` itself (it replaces the shared one): listed once.
        if *name == "move_x" {
            continue;
        }
        // The values a player can make: still, and each direction a binding gives.
        let mut values: Vec<i64> = vec![0];
        for &(_, scale) in *bindings {
            let v = scale.signum() as i64;
            if !values.contains(&v) {
                values.push(v);
            }
        }
        values.sort_unstable();
        actions.push(json!({"action": name, "values": values}));
    }
    json!({
        "scene": SCENE, "seeds": [1, 2, 3], "ticks": ticks, "every": 6, "budget": ticks * 8,
        "toward": "goal",
        "win": {"event": crate::templates::WIN_EVENT},
        "lose": {"field": {"entity": GAME_ENTITY, "path": "ScriptState.data.result", "op": "eq", "value": "lost"}},
        "actions": actions,
        "track": "player", "pickups": "pickup", "deaths": def.deaths,
        "players": [
            {"kind": "input", "path": "tests/autoplay.inputs.json"},
            {"kind": "explorer"},
            {"kind": "random"},
        ],
    })
}

/// The project's README.
pub fn readme(brief: &Brief, map: &[String]) -> String {
    let controls = brief.template.def().controls;
    // The pitch ends with the prompt it came from, whose numbers may no longer be true after
    // a change; the README keeps the sentence and states the real counts below it.
    let pitch_text = brief.pitch.split(" From the prompt:").next().unwrap_or("").trim();
    let pitch = if pitch_text.is_empty() {
        String::new()
    } else {
        format!("{pitch_text}\n\n")
    };
    // What the level really holds (the pitch may quote the prompt's own numbers).
    let count = |marks: &[char]| {
        map.iter()
            .flat_map(|r| r.chars())
            .filter(|c| marks.contains(c))
            .count()
    };
    let enemy_mark = brief.template.def().enemy_mark;
    // A template without enemies does not count them, nor one whose enemies are not on the
    // map (`'\0'`: they come in waves, and its own README section says how many).
    let enemies = if has_enemies(brief) && enemy_mark != '\0' {
        let n = count(&[enemy_mark]);
        format!(", {n} {}", if n == 1 { "enemy" } else { "enemies" })
    } else {
        String::new()
    };
    let contents = format!(
        "This level has {} {}{enemies} and {} rows by {} columns (seed {}).\n\n",
        count(&['*']),
        brief.words.pickups,
        map.len(),
        map.first().map_or(0, |r| r.chars().count()),
        brief.seed,
    );
    let menus = if crate::menus::enabled(brief.template.def()) {
        "\n## Menus\n\nThe game starts on `scenes/title.scene.json` (the `menus` kit, `scenes/kits/menus/`): New game, load, settings and credits. Esc or Start pauses in play. Change the look in `scenes/kits/menus/theme.ts`; `kit_status` shows what you edited.\n"
    } else {
        ""
    };
    let readme = brief.template.def().readme;
    format!(
        "# {title}\n\n{pitch}{contents}Made with the Sproutyard game starter (`game_make`, template `{template}`, decision 0150).\n\n\
         {controls}\n\n\
         ## Files\n\n\
         - `brief.json`: the whole design (template, words, colors, one line per asset slot, seed).\n\
         - `scenes/scripts/game.ts`: the game. `game_make` rewrites only its CONFIG block.\n\
         - `build.ops.json`: the scene recipe, rebuilt by `game_make`. Put your own scene operations in\n  `custom.ops.json` (same format); they run after it.\n\
         - `assets/generated/*.recipe.json`: art still to generate (`sproutyard generate run`).\n\
         - `tests/`: the autopilot wins (`autoplay.test.json`); doing nothing does not (`idle.test.json`);\n  `main.playtest.json` lets `playtest_run` play it without the autopilot (win rate, deaths, dead ends).\n\n\
         ## Change it\n\n\
         Edit `brief.json` (for example `pickup_count`, `enemy_count`, `words`, `seed`), then `sproutyard op game_make '{{\"path\": \"<this folder>\", \"refresh\": true}}'` from the\n\
         parent project. After `sproutyard generate run`, the same refresh swaps the placeholders for the\n\
         generated art and re-pins the tests.\n{menus}{readme}",
        title = brief.title,
        template = brief.template.name(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_block_round_trips_and_keeps_the_rest() {
        let src = "a\n// BEGIN GAME CONFIG\nconst CONFIG: any = {};\n// END GAME CONFIG\nb\n";
        let out = replace_config(src, "// BEGIN GAME CONFIG\nX\n// END GAME CONFIG").unwrap();
        assert_eq!(out, "a\n// BEGIN GAME CONFIG\nX\n// END GAME CONFIG\nb\n");
        assert!(replace_config("no markers", "x").is_none());
    }

    #[test]
    fn short_number_arrays_go_on_one_line() {
        let v = json!({"c": [0.1, 0.2, 0.3], "map": ["##", "#."]});
        let text = compact_arrays(&serde_json::to_string_pretty(&v).unwrap());
        assert!(text.contains("\"c\": [0.1, 0.2, 0.3]"), "{text}");
        assert!(text.contains("\"##\","), "{text}");
        let back: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back, v);
    }
}
