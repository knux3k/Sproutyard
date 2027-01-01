//! Observation: scene tree, entity queries, single entities, screenshots, logs, statistics.
//! Works on a live session (`session`) or on a scene file simulated for `ticks` with `seed`
//! (`scene`), which is how the stateless CLI observes. Never changes simulation state.

use crate::session::{LogEntry, Session};
use crate::{Agent, Op, codes, op, page, sha256_hex};
use engine_core::scene::Scene;
use engine_core::{Diagnostic, Errors, Sim};
use engine_render::{DebugView, FrameData, Gpu, Offscreen, assets::encode_png, extract, extract_for};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;
use std::time::Instant;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "observe_tree",
            "List entities (id, name, component names), paged. A prefab copy is one line (its root, \
             with `prefab` and `copy_entities`) unless `expand` is set. `nest` lists each child \
             (`ChildOf`) right after its parent, with `parent` set.",
            false,
            tree,
        ),
        op(
            "observe_query",
            "Find entities that have all `with` components, the `tag` (in `Tags`) if given, and \
             match every `where` predicate (path like `Position.x`, op eq|ne|lt|le|gt|ge|exists). \
             `select` picks component values to return.",
            false,
            query,
        ),
        op("observe_entity", "All components of one entity.", false, entity),
        op(
            "observe_text",
            "Lay out one screen `UiText` as the renderer does: lines (text and width), measured size, \
             whether it overflows its node, characters no font has (decision 0521).",
            false,
            text,
        ),
        op(
            "observe_screenshot",
            "Render the world from a camera with no window and save a PNG; returns its path (not the pixels). \
             `view` picks a debug view; `views` tiles several into one labelled sheet.",
            false,
            screenshot,
        ),
        crate::observe_frame::op_frame(),
        crate::observe_look::op_look(),
        crate::explain::op_explain(),
        crate::profile::op_profile(),
        op(
            "observe_logs",
            "Session log entries since `cursor`; returns `next_cursor`.",
            false,
            logs,
        ),
        op(
            "observe_stats",
            "Tick, entity count and step / render timings of a session. With `scripts: true`, also \
             time and turns per script file since the scripts loaded, slowest first, paged.",
            false,
            stats,
        ),
        #[cfg(feature = "physics")]
        op(
            "observe_raycast",
            "Cast a ray through the physics scene; returns the first entity hit, distance, point and normal.",
            false,
            raycast,
        ),
        #[cfg(feature = "physics")]
        op(
            "observe_overlap",
            "Every entity and game body overlapping a shape at a pose, sorted; optional layer mask.",
            false,
            overlap,
        ),
        #[cfg(feature = "physics")]
        op(
            "observe_shape_cast",
            "Sweep a shape along a direction; returns the first entity or game body hit, distance, point and normal.",
            false,
            shape_cast,
        ),
        op(
            "observe_events",
            "Engine events so far (sound, jump, collision_started, collision_stopped), filtered and paged. \
             Sounds carry gain and pan: this is the headless audio log.",
            false,
            events,
        ),
    ]
}

/// Which world to look at: a live `session`, or `scene` loaded and run `ticks` with `seed`
/// (and `input`, a scripted input file or recording, relative to the project root).
#[derive(Deserialize, JsonSchema, Clone, Default)]
pub struct WorldTarget {
    pub session: Option<String>,
    pub scene: Option<String>,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub ticks: u64,
    /// Scripted input for a `scene` target (`*.inputs.json`); ignored for sessions.
    pub input: Option<String>,
}

/// Runs `f` on the target world. Stateless targets are loaded, stepped and discarded.
pub(crate) fn with_world<T>(
    agent: &mut Agent,
    target: &WorldTarget,
    f: impl FnOnce(&mut Agent, &mut Sim, &str) -> Result<T, Errors>,
) -> Result<T, Errors> {
    match (&target.session, &target.scene) {
        (Some(id), None) => {
            let mut session = take_session(agent, id)?;
            let scene = session.scene.clone();
            let result = f(agent, &mut session.sim, &scene);
            agent.sessions.insert(id.clone(), session);
            result
        }
        (None, Some(scene)) => {
            let mut sim = crate::project::load_sim(agent, scene, target.seed)?;
            crate::engine::feed(agent, &mut sim, target.input.as_deref(), &[])?;
            sim.run(target.ticks);
            f(agent, &mut sim, scene)
        }
        _ => Err(Diagnostic::error(
            codes::TARGET,
            "observe needs exactly one of `session` and `scene`",
        )
        .fix("pass `session`, or `scene` with optional `seed` and `ticks`")
        .into()),
    }
}

fn take_session(agent: &mut Agent, id: &str) -> Result<Session, Errors> {
    crate::session::take(agent, id)
}

#[derive(Deserialize, JsonSchema)]
pub struct TreeInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    #[serde(default)]
    pub offset: usize,
    /// Page size (default: what fits in about 1.4 KB, at most 50; max 500).
    pub limit: Option<usize>,
    /// List every entity of prefab copies too (default: one line per copy).
    #[serde(default)]
    pub expand: bool,
    /// Order as a tree: each child (`ChildOf`) right after its parent, children in id order,
    /// with `parent` set on children (default: id order, no `parent`).
    #[serde(default)]
    pub nest: bool,
}

#[derive(Serialize, JsonSchema, Clone)]
pub struct TreeEntry {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub components: Vec<String>,
    /// True when the entity or a parent has `Inactive` (decision 0342); absent otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inactive: bool,
    /// On a collapsed prefab copy's root: the prefab file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefab: Option<String>,
    /// On a collapsed prefab copy's root: how many entities the copy has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_entities: Option<usize>,
    /// With `nest`: the parent this entity follows (`ChildOf.parent`); absent on roots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct TreeOutput {
    pub tick: u64,
    pub total: usize,
    pub entities: Vec<TreeEntry>,
    /// Offset of the next page, if there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

/// Scene ids of the entities that are off (decision 0342).
fn off_ids(world: &mut bevy_ecs::world::World) -> std::collections::BTreeSet<u64> {
    engine_core::active::off_states(world)
        .into_iter()
        .filter_map(|(id, off)| off.then_some(id))
        .collect()
}

fn tree(agent: &mut Agent, input: TreeInput) -> Result<TreeOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let scene = sim.snapshot();
        let off = off_ids(&mut sim.world);
        let (hidden, roots) = if input.expand {
            Default::default()
        } else {
            crate::prefab::collapsed(&scene)
        };
        let all: Vec<TreeEntry> = scene
            .entities
            .iter()
            .filter(|e| !hidden.contains(&e.id))
            .map(|e| {
                let copy = roots.get(&e.id);
                TreeEntry {
                    id: e.id,
                    name: e.name.clone(),
                    components: e.components.keys().cloned().collect(),
                    inactive: off.contains(&e.id),
                    prefab: copy.map(|c| c.0.clone()),
                    copy_entities: copy.map(|c| c.1),
                    parent: None,
                }
            })
            .collect();
        let all = if input.nest { nested(&scene, all) } else { all };
        let (entities, next_offset) = page(&all, input.offset, input.limit);
        Ok(TreeOutput {
            tick: sim.tick(),
            total: all.len(),
            entities,
            next_offset,
        })
    })
}

/// `entries` (in id order) as a tree, depth first: each entry is followed by its children
/// (`ChildOf`) in id order, which get `parent` (decision 0344). An entry whose parent is not
/// listed (a collapsed prefab copy, a missing parent, a cycle) starts its own tree. Each
/// entry appears once.
fn nested(scene: &Scene, entries: Vec<TreeEntry>) -> Vec<TreeEntry> {
    use std::collections::{BTreeMap, BTreeSet};
    let parent_of: BTreeMap<u64, u64> = scene
        .entities
        .iter()
        .filter_map(|e| Some((e.id, e.components.get("ChildOf")?.get("parent")?.as_u64()?)))
        .collect();
    let listed: BTreeSet<u64> = entries.iter().map(|e| e.id).collect();
    // Parent id to the positions of its listed children (in id order, as `entries` is).
    let mut under: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if let Some(&p) = parent_of.get(&e.id).filter(|p| listed.contains(p)) {
            under.entry(p).or_default().push(i);
        }
    }
    let mut slots: Vec<Option<TreeEntry>> = entries.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    // Roots first, then anything a cycle left unplaced, as its own root.
    let starts: Vec<usize> = (0..slots.len())
        .filter(|&i| {
            slots[i]
                .as_ref()
                .is_some_and(|e| !parent_of.get(&e.id).is_some_and(|p| listed.contains(p)))
        })
        .chain(0..slots.len())
        .collect();
    for start in starts {
        let mut stack = vec![(start, None)];
        while let Some((i, parent)) = stack.pop() {
            let Some(mut e) = slots[i].take() else {
                continue;
            };
            e.parent = parent;
            // Pushed in reverse so the lowest id comes out first.
            if let Some(kids) = under.get(&e.id) {
                stack.extend(kids.iter().rev().map(|&k| (k, Some(e.id))));
            }
            out.push(e);
        }
    }
    out
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Exists,
}

/// A test on one value inside a component, e.g. `Position.x > 0`.
#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Predicate {
    /// Component name, then fields, separated by dots: `Position.x`,
    /// `Camera.projection.Perspective.fov_y_degrees`.
    pub path: String,
    pub op: CompareOp,
    /// Value to compare with (not needed for `exists`).
    #[serde(default)]
    pub value: Value,
}

/// Looks a dotted path up in an entity's components.
/// Reads `Component.field.sub` from an entity's components. A JSON text value (such as
/// `ScriptState.data`) is parsed when the path goes further into it, so
/// `ScriptState.data.score` reads `self.state.score` of a script.
pub fn lookup(components: &std::collections::BTreeMap<String, Value>, path: &str) -> Option<Value> {
    let mut parts = path.split('.');
    let mut v = components.get(parts.next()?)?.clone();
    for p in parts {
        if let Value::String(text) = &v {
            v = serde_json::from_str(text).ok()?;
        }
        v = match v {
            Value::Object(mut m) => m.remove(p)?,
            Value::Array(mut a) => {
                let i = p.parse::<usize>().ok()?;
                if i >= a.len() {
                    return None;
                }
                a.swap_remove(i)
            }
            _ => return None,
        };
    }
    Some(v)
}

/// Evaluates a predicate. Numbers compare as f64; other values only with eq/ne.
pub fn holds(actual: Option<&Value>, op: CompareOp, expected: &Value) -> bool {
    let Some(a) = actual else { return false };
    if op == CompareOp::Exists {
        return true;
    }
    match (a.as_f64(), expected.as_f64()) {
        (Some(x), Some(y)) => match op {
            CompareOp::Eq => x == y,
            CompareOp::Ne => x != y,
            CompareOp::Lt => x < y,
            CompareOp::Le => x <= y,
            CompareOp::Gt => x > y,
            CompareOp::Ge => x >= y,
            CompareOp::Exists => true,
        },
        _ => match op {
            CompareOp::Eq => a == expected,
            CompareOp::Ne => a != expected,
            _ => false,
        },
    }
}

/// Ids (sorted) of entities with all `with` components that satisfy every predicate.
pub fn matching(scene: &Scene, with: &[String], predicates: &[Predicate]) -> Vec<u64> {
    scene
        .entities
        .iter()
        .filter(|e| matches(e, with, predicates))
        .map(|e| e.id)
        .collect()
}

/// Whether `e` has every component in `with` and passes every predicate.
fn matches(e: &engine_core::scene::SceneEntity, with: &[String], predicates: &[Predicate]) -> bool {
    with.iter().all(|c| e.components.contains_key(c))
        && predicates
            .iter()
            .all(|p| holds(lookup(&e.components, &p.path).as_ref(), p.op, &p.value))
}

/// True when `e`'s `Tags` list holds `tag` (decision 0344).
fn has_tag(e: &engine_core::scene::SceneEntity, tag: &str) -> bool {
    e.components
        .get("Tags")
        .and_then(|t| t.get("tags"))
        .and_then(Value::as_array)
        .is_some_and(|tags| tags.iter().any(|t| t.as_str() == Some(tag)))
}

#[derive(Deserialize, JsonSchema)]
pub struct QueryInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Component names every result must have.
    #[serde(default)]
    pub with: Vec<String>,
    /// Only entities whose `Tags` list has this tag.
    pub tag: Option<String>,
    #[serde(default, rename = "where")]
    pub predicates: Vec<Predicate>,
    /// Component names whose values to include in each result (default: none).
    #[serde(default)]
    pub select: Vec<String>,
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema, Clone)]
pub struct QueryItem {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub values: Map<String, Value>,
    /// True when the entity or a parent has `Inactive` (decision 0342); absent otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inactive: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct QueryOutput {
    pub tick: u64,
    pub total: usize,
    pub items: Vec<QueryItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

fn query(agent: &mut Agent, input: QueryInput) -> Result<QueryOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        // The world's own registry, so a game's declared components count (decision 0366).
        for name in input.with.iter().chain(&input.select) {
            if sim.registry().get(name).is_none() && sim.registry().game().get(name).is_none() {
                return Err(
                    Diagnostic::error(codes::NOT_FOUND, format!("unknown component `{name}`"))
                        .component(name.clone())
                        .fix("list component names with project_schema")
                        .into(),
                );
            }
        }
        let scene = sim.snapshot();
        let off = off_ids(&mut sim.world);
        let all: Vec<QueryItem> = scene
            .entities
            .iter()
            .filter(|e| matches(e, &input.with, &input.predicates))
            .filter(|e| input.tag.as_deref().is_none_or(|t| has_tag(e, t)))
            .map(|e| {
                let values = input
                    .select
                    .iter()
                    .filter_map(|c| e.components.get(c).map(|v| (c.clone(), v.clone())))
                    .collect();
                QueryItem {
                    id: e.id,
                    name: e.name.clone(),
                    values,
                    inactive: off.contains(&e.id),
                }
            })
            .collect();
        let (items, next_offset) = page(&all, input.offset, input.limit);
        Ok(QueryOutput {
            tick: sim.tick(),
            total: all.len(),
            items,
            next_offset,
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct EntityInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub id: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct EntityOutput {
    pub tick: u64,
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub components: Map<String, Value>,
}

fn entity(agent: &mut Agent, input: EntityInput) -> Result<EntityOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let scene = sim.snapshot();
        let e = scene.entities.iter().find(|e| e.id == input.id).ok_or_else(|| {
            Errors::from(
                Diagnostic::error(codes::NO_ENTITY, format!("no entity {}", input.id))
                    .entity(input.id)
                    .fix("list entities with observe_tree"),
            )
        })?;
        Ok(EntityOutput {
            tick: sim.tick(),
            id: e.id,
            name: e.name.clone(),
            components: e.components.clone().into_iter().collect(),
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct TextInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Entity with `UiNode` and `UiText`.
    pub id: u64,
}

/// Lines shown at most; `line_count` gives the full number.
const TEXT_LINES_SHOWN: usize = 40;
/// Characters shown per line at most.
const TEXT_LINE_CHARS: usize = 120;

#[derive(Serialize, JsonSchema)]
pub struct TextLineOutput {
    pub text: String,
    /// Pixels.
    pub width: f32,
}

#[derive(Serialize, JsonSchema)]
pub struct TextOutput {
    pub tick: u64,
    pub id: u64,
    /// `bitmap` for the 5x7 font, else the font chain as written (decision 0521).
    pub font: String,
    pub line_count: usize,
    /// The first lines (long lines shortened).
    pub lines: Vec<TextLineOutput>,
    /// Size the text needs, in pixels.
    pub width: f32,
    pub height: f32,
    /// The node's size, in pixels.
    pub node_width: f32,
    pub node_height: f32,
    /// The text needs more room than its node has: it is drawn past the node's edges.
    pub overflow: bool,
    /// Characters drawn as a box because no font in the chain has them.
    pub missing: u32,
    /// Fonts that could not be read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub font_errors: Vec<String>,
}

/// Layout parameters of a real-font text as the renderer draws it (decision 0521).
pub(crate) fn font_params(
    style: &engine_core::ui::UiTextStyle,
    size: f32,
    width: f32,
) -> engine_render::assets::text::TextParams {
    use engine_render::assets::text::{Align, TextParams};
    TextParams {
        size,
        width,
        wrap: style.wrap,
        align: match style.align {
            engine_core::ui::TextAlign::Left => Align::Left,
            engine_core::ui::TextAlign::Center => Align::Center,
            engine_core::ui::TextAlign::Right => Align::Right,
        },
        line_height: style.line_height,
    }
}

/// Measured width and height of screen text in layout pixels, and whether it overflows a
/// `node_w` x `node_h` node, by the rules `observe_text` reports. None for a look that is not
/// text.
pub(crate) fn text_extent(
    look: &engine_render::extract::UiLook,
    (node_w, node_h): (f32, f32),
    base: &Path,
    fonts: &mut engine_render::assets::text::Fonts,
) -> Option<(f32, f32, bool)> {
    use engine_render::extract::UiLook;
    match look {
        UiLook::Text { text, size, .. } => {
            use engine_render::assets::font::{CELL_H, CELL_W};
            let advance = size * CELL_W as f32 / CELL_H as f32;
            let lines = text.split('\n');
            let (mut width, mut count) = (0.0f32, 0usize);
            for line in lines {
                width = width.max(line.chars().count() as f32 * advance);
                count += 1;
            }
            let height = count as f32 * size;
            Some((width, height, width > node_w || height > node_h))
        }
        UiLook::FontText {
            text, size, style, ..
        } => {
            let chain = fonts.chain(&style.font, "", base);
            let layout = fonts.layout(text, &chain, &font_params(style, *size, node_w));
            // Half a pixel of slack: widths are sums of fractional advances.
            let over = layout.width > node_w + 0.5 || layout.height > node_h + 0.5;
            Some((layout.width, layout.height, over))
        }
        _ => None,
    }
}

fn text(agent: &mut Agent, input: TextInput) -> Result<TextOutput, Errors> {
    use engine_render::assets::text::Fonts;
    use engine_render::extract::UiLook;
    with_world(agent, &input.target, |agent, sim, scene| {
        let base = agent
            .resolve(scene)?
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let frame = extract(&sim.world);
        let no_text = || {
            Errors::from(
                Diagnostic::error(codes::NO_ENTITY, format!("no screen text on entity {}", input.id))
                    .entity(input.id)
                    .fix("pass an entity with UiNode and UiText that is not on a world canvas"),
            )
        };
        let draw = frame
            .ui
            .iter()
            .find(|u| u.entity == input.id)
            .ok_or_else(no_text)?;
        let (node_width, node_height) = (draw.node.size.x, draw.node.size.y);
        let mut out = TextOutput {
            tick: sim.tick(),
            id: input.id,
            font: String::new(),
            line_count: 0,
            lines: Vec::new(),
            width: 0.0,
            height: 0.0,
            node_width,
            node_height,
            overflow: false,
            missing: 0,
            font_errors: Vec::new(),
        };
        let shown = |t: &str| t.chars().take(TEXT_LINE_CHARS).collect::<String>();
        match &draw.look {
            UiLook::Text { text, size, .. } => {
                use engine_render::assets::font::{CELL_H, CELL_W};
                let advance = size * CELL_W as f32 / CELL_H as f32;
                out.font = "bitmap".into();
                for line in text.split('\n') {
                    let width = line.chars().count() as f32 * advance;
                    out.width = out.width.max(width);
                    out.line_count += 1;
                    if out.lines.len() < TEXT_LINES_SHOWN {
                        out.lines.push(TextLineOutput {
                            text: shown(line),
                            width,
                        });
                    }
                }
                out.height = out.line_count as f32 * size;
                out.overflow = out.width > node_width || out.height > node_height;
            }
            UiLook::FontText {
                text, size, style, ..
            } => {
                let mut fonts = Fonts::new();
                let chain = fonts.chain(&style.font, "", &base);
                let layout = fonts.layout(text, &chain, &font_params(style, *size, node_width));
                let chars: Vec<char> = text.chars().collect();
                out.font = style.font.clone();
                out.line_count = layout.lines.len();
                out.lines = layout
                    .lines
                    .iter()
                    .take(TEXT_LINES_SHOWN)
                    .map(|l| TextLineOutput {
                        text: shown(&chars[l.start..l.end].iter().collect::<String>()),
                        width: l.width,
                    })
                    .collect();
                out.width = layout.width;
                out.height = layout.height;
                // Half a pixel of slack: widths are sums of fractional advances.
                out.overflow = layout.width > node_width + 0.5 || layout.height > node_height + 0.5;
                out.missing = layout.missing;
                out.font_errors = fonts.errors;
            }
            _ => return Err(no_text()),
        }
        Ok(out)
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct ScreenshotInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Camera entity id (default: the lowest-id camera).
    pub camera: Option<u64>,
    /// Image size `WIDTHxHEIGHT` (default 640x360).
    pub size: Option<String>,
    /// MSAA samples, 1 or 4 (default 4).
    pub msaa: Option<u32>,
    /// Output PNG path (default `.sproutyard/screenshots/<name>-t<tick>.png`).
    pub out: Option<String>,
    /// Draw screen UI at this player's scale (decision 0522), 0.75 to 2; the world keeps
    /// whatever it had afterwards.
    pub ui_scale: Option<f32>,
    /// Debug view (decision 0420; keys in skill `sproutyard-tune-render-cost`).
    #[serde(default)]
    pub view: ScreenshotView,
    /// Debug layers to draw (decision 0631), e.g. `colliders`, `nav`; an unknown name lists the known ones.
    #[serde(default)]
    pub debug: Vec<String>,
    /// Write each visible entity's id on it and return `labels` (decision 0632).
    #[serde(default)]
    pub labels: bool,
    /// `labels.next_cursor` of the last page.
    #[serde(default)]
    pub labels_cursor: usize,
    /// Labels per page (default 12).
    pub labels_limit: Option<usize>,
    /// Tiles of one labelled sheet instead (at most 16; `size` each, default 320x180).
    #[serde(default)]
    pub views: Vec<SheetTile>,
    // Tiles per row of a sheet (default: a square). A plain comment: doc comments grow the
    // core listing, which has a ceiling.
    pub columns: Option<u32>,
}

// One tile of a sheet; `tick` only for a `scene` target (default: its `ticks`).
#[derive(Deserialize, JsonSchema, Clone, Copy, Default)]
#[serde(deny_unknown_fields)]
pub struct SheetTile {
    pub camera: Option<u64>,
    #[serde(default)]
    pub view: ScreenshotView,
    pub tick: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScreenshotOutput {
    /// PNG path as given (relative to the project root unless absolute).
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub tick: u64,
    pub sha256: String,
    /// State hash of the world that was rendered (rendering never changes it).
    pub state_hash: String,
    pub gpu: String,
    pub render_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<LabelPage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug: Option<DebugInfo>,
    // A sheet's tile labels (view, camera, tick), in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<String>,
}

/// One page of the labels a screenshot drew (`total` in all; `skipped` texts left out for overlap).
#[derive(Serialize, JsonSchema)]
pub struct LabelPage {
    pub total: usize,
    pub skipped: usize,
    pub items: Vec<LabelOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<usize>,
}

#[derive(Serialize, JsonSchema, Clone, PartialEq, Debug)]
pub struct LabelOut {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Pixels `[x0, y0, x1, y1]`, y down.
    pub rect: [i32; 4],
}

#[derive(Serialize, JsonSchema)]
pub struct DebugInfo {
    pub shapes: usize,
    pub dropped: usize,
    pub skipped: usize,
}

/// Longest label name returned.
const LABEL_NAME: usize = 24;

/// Draws the layers and labels of a request onto `frame` as seen by `camera` (decision 0631).
pub(crate) fn add_debug(
    frame: &mut FrameData,
    world: &bevy_ecs::world::World,
    camera: Option<u64>,
    size: (u32, u32),
    layers: &[String],
    labels: bool,
) -> Result<engine_render::debug_draw::DebugReport, Errors> {
    let cam = engine_render::gpu::pick_camera(frame, camera)?;
    let view = cam.view(size.0 as f32 / size.1 as f32);
    let req = engine_render::debug_draw::DebugRequest {
        layers: layers.to_vec(),
        labels,
    };
    engine_render::debug_draw::apply(frame, world, &view, size, &req).map_err(|m| {
        Diagnostic::error("observe.debug_layer", m)
            .fix("name layers from the list in the message")
            .into()
    })
}

/// The page of `report.labels` that starts at `cursor`.
pub(crate) fn label_page(
    report: &engine_render::debug_draw::DebugReport,
    cursor: usize,
    limit: Option<usize>,
) -> LabelPage {
    let limit = limit.unwrap_or(12).clamp(1, 100);
    let items: Vec<LabelOut> = report
        .labels
        .iter()
        .skip(cursor)
        .take(limit)
        .map(|l| LabelOut {
            id: l.id,
            name: l.name.as_ref().map(|n| n.chars().take(LABEL_NAME).collect()),
            rect: [
                l.rect[0] as i32,
                l.rect[1] as i32,
                l.rect[2].ceil() as i32,
                l.rect[3].ceil() as i32,
            ],
        })
        .collect();
    let end = cursor + items.len();
    LabelPage {
        total: report.labels.len(),
        skipped: report.skipped,
        items,
        next_cursor: (end < report.labels.len()).then_some(end),
    }
}

/// Runs `f` with the player's UI scale `scale` in the world (decision 0522), then puts back
/// what was there. The resource is never hashed, so this leaves the state hash alone.
pub(crate) fn with_player_scale<T>(sim: &mut Sim, scale: Option<f32>, f: impl FnOnce(&mut Sim) -> T) -> T {
    use engine_core::ui::UiPlayerScale;
    let Some(scale) = scale else {
        return f(sim);
    };
    let before = sim.world.remove_resource::<UiPlayerScale>();
    sim.world.insert_resource(UiPlayerScale { scale });
    let out = f(sim);
    sim.world.remove_resource::<UiPlayerScale>();
    if let Some(b) = before {
        sim.world.insert_resource(b);
    }
    out
}

pub(crate) fn parse_size(size: &str) -> Result<(u32, u32), Errors> {
    size.split_once(['x', 'X'])
        .and_then(|(w, h)| Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?)))
        .filter(|&(w, h)| (1..=8192).contains(&w) && (1..=8192).contains(&h))
        .ok_or_else(|| {
            Diagnostic::error("cli.bad_size", format!("invalid size `{size}`"))
                .fix("use WIDTHxHEIGHT with each side 1..8192, e.g. 1280x720")
                .into()
        })
}

/// Renders `sim` and returns RGBA pixels and the render time.
pub(crate) fn render_pixels(
    agent: &mut Agent,
    sim: &Sim,
    scene: &str,
    camera: Option<u64>,
    (w, h): (u32, u32),
    msaa: u32,
) -> Result<(Vec<u8>, f64, String), Errors> {
    render_kept(agent, sim, scene, camera, (w, h), msaa, &mut None)
}

/// [`render_pixels`] through `kept`, the renderer a live session keeps between screenshots
/// (decision 0540): reused when the sample count matches (resized when the size differs),
/// made otherwise, and left in `kept` afterwards.
pub(crate) fn render_kept(
    agent: &mut Agent,
    sim: &Sim,
    scene: &str,
    camera: Option<u64>,
    size: (u32, u32),
    msaa: u32,
    kept: &mut Option<Offscreen>,
) -> Result<(Vec<u8>, f64, String), Errors> {
    let draw = |gpu: &Gpu, off: &mut Offscreen, frame: FrameData| {
        off.render(gpu, &frame, camera).map_err(|e| e.with_file(scene))?;
        off.read_pixels(gpu)
    };
    with_kept(agent, sim, scene, camera, (size, msaa), kept, draw)
}

/// Runs `draw` with the offscreen renderer in `kept` (as [`render_kept`] reuses it) and the
/// world's frame. Returns what `draw` returned, the milliseconds it took and the GPU's name.
/// `kept` holds the renderer afterwards, also when `draw` failed.
pub(crate) fn with_kept<T>(
    agent: &mut Agent,
    sim: &Sim,
    scene: &str,
    // The camera `draw` renders from, which draw hooks need to know (decision 1002).
    camera: Option<u64>,
    ((w, h), msaa): ((u32, u32), u32),
    kept: &mut Option<Offscreen>,
    draw: impl FnOnce(&Gpu, &mut Offscreen, FrameData) -> Result<T, Errors>,
) -> Result<(T, f64, String), Errors> {
    if !matches!(msaa, 1 | 4) {
        return Err(
            Diagnostic::error("cli.bad_msaa", format!("unsupported MSAA sample count {msaa}"))
                .fix("use 1 or 4")
                .into(),
        );
    }
    let base = agent
        .resolve(scene)?
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let gpu = agent.gpu()?;
    let start = Instant::now();
    let mut off = match kept.take() {
        Some(o) if o.sample_count() == msaa => o.resized(gpu, w, h),
        _ => Offscreen::new(gpu, w, h, msaa, base),
    };
    let out = draw(gpu, &mut off, extract_for(&sim.world, camera));
    *kept = Some(off);
    Ok((out?, start.elapsed().as_secs_f64() * 1000.0, gpu.describe()))
}

/// What `observe_screenshot` draws (decision 0420): the lit picture, or one debug view.
#[derive(Deserialize, JsonSchema, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotView {
    #[default]
    Lit,
    BaseColour,
    Normals,
    Depth,
    RoughnessMetallic,
    LightCount,
    ShadowCascade,
    Lod,
    Overdraw,
    Wireframe,
}

impl ScreenshotView {
    pub(crate) fn debug(self) -> Option<DebugView> {
        match self {
            Self::Lit => None,
            Self::BaseColour => Some(DebugView::BaseColour),
            Self::Normals => Some(DebugView::Normals),
            Self::Depth => Some(DebugView::Depth),
            Self::RoughnessMetallic => Some(DebugView::RoughnessMetallic),
            Self::LightCount => Some(DebugView::LightCount),
            Self::ShadowCascade => Some(DebugView::ShadowCascade),
            Self::Lod => Some(DebugView::LevelOfDetail),
            Self::Overdraw => Some(DebugView::Overdraw),
            Self::Wireframe => Some(DebugView::Wireframe),
        }
    }
}

/// Draws `frame` with `view` (decision 0420) from `camera`, then puts the renderer back to the
/// lit picture so a kept renderer's next screenshot is lit.
pub(crate) fn render_debug(
    gpu: &Gpu,
    off: &mut Offscreen,
    mut frame: FrameData,
    (camera, view): (Option<u64>, Option<DebugView>),
) -> Result<engine_render::RenderStats, Errors> {
    let Some(view) = view else {
        return off.render(gpu, &frame, camera);
    };
    DebugView::strip(&mut frame);
    off.renderer.set_debug_view(Some(view)).map_err(|e| {
        Errors::from(
            Diagnostic::error(
                engine_render::renderer::codes::UNSUPPORTED,
                format!("view `{}`: {e}", view.name()),
            )
            .fix("pick another view; `overdraw` also shows how dense the mesh is"),
        )
    })?;
    let drawn = off.render(gpu, &frame, camera);
    // Never fails for `None`.
    let _ = off.renderer.set_debug_view(None);
    drawn
}

/// The name a picture of `target` is saved under by default: the session id, or the scene
/// file's name without `.scene.json`.
pub(crate) fn shot_label(target: &WorldTarget) -> String {
    match (&target.session, &target.scene) {
        (Some(s), _) => s.clone(),
        (None, Some(scene)) => Path::new(scene)
            .file_name()
            .map_or("scene".into(), |n| n.to_string_lossy().replace(".scene.json", "")),
        _ => String::new(),
    }
}

/// In read-only mode a picture may only be written under `.sproutyard/`.
pub(crate) fn check_out(read_only: bool, out: &str) -> Result<(), Errors> {
    if read_only && (Path::new(out).is_absolute() || !out.replace('\\', "/").starts_with(".sproutyard/")) {
        return Err(Diagnostic::error(
            crate::codes::READ_ONLY,
            "in read-only mode screenshots may only be written under .sproutyard/",
        )
        .fix("omit `out` to use the default location")
        .into());
    }
    Ok(())
}

pub(crate) fn screenshot(agent: &mut Agent, input: ScreenshotInput) -> Result<ScreenshotOutput, Errors> {
    if !input.views.is_empty() {
        return crate::observe_look::sheet(agent, input);
    }
    let size = parse_size(input.size.as_deref().unwrap_or("640x360"))?;
    let msaa = input.msaa.unwrap_or(4);
    let label = shot_label(&input.target);
    let read_only = agent.read_only();
    // A session keeps its renderer between screenshots (decision 0540).
    let mut kept = match &input.target.session {
        Some(id) => crate::session::get_mut(agent, id)?.view.take(),
        None => None,
    };
    let out = with_world(agent, &input.target, |agent, sim, scene| {
        let out = input
            .out
            .clone()
            .unwrap_or_else(|| format!(".sproutyard/screenshots/{label}-t{}.png", sim.tick()));
        check_out(read_only, &out)?;
        let look = (input.camera, input.view.debug());
        let mut drawn = None;
        let wants_debug = input.labels || !input.debug.is_empty();
        let (pixels, render_ms, gpu) = with_player_scale(sim, input.ui_scale, |sim| {
            let world = &sim.world;
            with_kept(
                agent,
                sim,
                scene,
                input.camera,
                (size, msaa),
                &mut kept,
                |gpu, off, mut frame| {
                    if wants_debug {
                        drawn = Some(
                            add_debug(&mut frame, world, input.camera, size, &input.debug, input.labels)
                                .map_err(|e| e.with_file(scene))?,
                        );
                    }
                    render_debug(gpu, off, frame, look).map_err(|e| e.with_file(scene))?;
                    off.read_pixels(gpu)
                },
            )
        })?;
        let png = encode_png(size.0, size.1, &pixels);
        let path = agent.resolve(&out)?;
        crate::write_atomic(&path, &out, &png)?;
        Ok(ScreenshotOutput {
            path: out,
            width: size.0,
            height: size.1,
            tick: sim.tick(),
            sha256: sha256_hex(&png),
            state_hash: sim.state_hash(),
            gpu,
            render_ms: (render_ms * 1000.0).round() / 1000.0,
            labels: input
                .labels
                .then(|| {
                    drawn
                        .as_ref()
                        .map(|r| label_page(r, input.labels_cursor, input.labels_limit))
                })
                .flatten(),
            debug: drawn
                .as_ref()
                .filter(|_| !input.debug.is_empty())
                .map(|r| DebugInfo {
                    shapes: r.shapes,
                    dropped: r.dropped,
                    skipped: r.skipped,
                }),
            tiles: Vec::new(),
        })
    });
    if let Some(id) = &input.target.session
        && let Ok(s) = crate::session::get_mut(agent, id)
    {
        s.view = kept.take();
    }
    let out = out?;
    if let Some(id) = &input.target.session
        && let Ok(s) = crate::session::get_mut(agent, id)
    {
        s.stats.last_render_ms = Some(out.render_ms);
        s.log("screenshot", format!("wrote {}", out.path));
        // While a profile records (decision 0633), later screenshots time their passes.
        if s.sim.profile().is_some_and(engine_core::profile::Profiler::is_on)
            && let Some(view) = s.view.as_mut()
            && !view.pass_timing()
        {
            view.set_pass_timing(true);
        }
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogsInput {
    pub session: String,
    /// Return entries with `seq >= cursor` (default 0).
    #[serde(default)]
    pub cursor: usize,
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct LogsOutput {
    pub entries: Vec<LogEntry>,
    /// Pass this as `cursor` next time to get only newer entries.
    pub next_cursor: usize,
}

fn logs(agent: &mut Agent, input: LogsInput) -> Result<LogsOutput, Errors> {
    let s = crate::session::get_mut(agent, &input.session)?;
    // `seq` is absolute; old entries may have been dropped (session::LOG_KEEP).
    let skip = s.logs.partition_point(|e| e.seq < input.cursor);
    let (entries, _) = page(s.logs.make_contiguous(), skip, input.limit);
    let next_cursor = entries.last().map_or(input.cursor, |e| e.seq + 1);
    Ok(LogsOutput { entries, next_cursor })
}

#[derive(Serialize, JsonSchema)]
pub struct StatsOutput {
    pub session: String,
    pub tick: u64,
    pub entities: usize,
    pub steps: u64,
    pub step_ms_avg: f64,
    pub step_ms_max: f64,
    pub step_ms_last: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_ms_last: Option<f64>,
    /// Pipelines the session's screenshot renderer made after its first frame (decision
    /// 0412); each one stopped a frame. Absent until the session drew a screenshot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub late_pipelines: Option<u32>,
    /// Bytes of models and images the session's screenshot renderer holds on the GPU
    /// (decision 0553). Absent until the session drew a screenshot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_bytes: Option<u64>,
    /// What each view of the session's last screenshot cost, when it drew several cameras,
    /// camera images or render layers (decision 0413); at most 8. Absent for one camera.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub views: Option<Vec<ViewCostOut>>,
    /// Bytes the session's script heap uses (QuickJS's count); absent without scripts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_heap_bytes: Option<u64>,
    /// Events held in the bounded event log.
    pub events_held: usize,
    /// Live Rust heap bytes of the whole process, when the binary counts allocations (the
    /// `sproutyard` CLI and MCP server do); absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process_heap_bytes: Option<u64>,
    /// Per script file, with `scripts: true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scripts: Option<ScriptStatsPage>,
    /// Slow systems, at most 16 (0355).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow_systems: Option<Vec<SlowSystemOut>>,
}

// One slow system: its pass and last slice; `cost_us` is wall time, never used to plan.
#[derive(Serialize, JsonSchema)]
pub struct SlowSystemOut {
    pub name: String,
    pub period: u64,
    pub count: u64,
    pub done: u64,
    pub waited: u64,
    pub units_last: u64,
    pub cost_us: f64,
}

/// One view of a frame of several cameras (decision 0413).
#[derive(Serialize, JsonSchema)]
pub struct ViewCostOut {
    /// Scene id of its camera; 0 for the window view that places the camera views.
    pub camera: u64,
    pub width: u32,
    pub height: u32,
    /// Draw calls of its own passes (shadow maps are shared and not counted).
    pub draw_calls: u32,
    /// Mesh instances inside the frame's views that its render layers let it see.
    pub instances: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatsInput {
    pub session: String,
    /// Also report time and turns per script file (`scripts`), slowest first.
    #[serde(default)]
    pub scripts: bool,
    /// First script file of the page (with `scripts`).
    #[serde(default)]
    pub offset: usize,
    /// Script files per page (default: what fits in about 1.4 KB, at most 50; max 500).
    pub limit: Option<usize>,
}

/// Cost of one script file since its world's scripts were loaded (decision 0364). Time is
/// wall time of this machine; turns are one per entity per tick plus `onDestroy` calls.
#[derive(Serialize, JsonSchema, Clone)]
pub struct ScriptFileStats {
    /// `Script.path` as the scene names it. Time in files it imports counts here.
    pub file: String,
    pub turns: u64,
    pub ms_total: f64,
    pub ms_per_turn: f64,
    pub ms_max: f64,
    /// Turns that threw (`script_error`).
    pub errors: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct ScriptStatsPage {
    /// Script files loaded.
    pub total: usize,
    pub files: Vec<ScriptFileStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

#[cfg(feature = "script")]
fn script_stats(world: &bevy_ecs::world::World, offset: usize, limit: Option<usize>) -> ScriptStatsPage {
    let ms = |nanos: u64| (nanos as f64 / 1e3).round() / 1e3;
    let mut all: Vec<ScriptFileStats> = engine_script::costs(world)
        .into_iter()
        .flatten()
        .map(|(file, c)| ScriptFileStats {
            file: file.clone(),
            turns: c.turns,
            ms_total: ms(c.nanos),
            ms_per_turn: ms(c.nanos.checked_div(c.turns).unwrap_or(0)),
            ms_max: ms(c.max_nanos),
            errors: c.errors,
        })
        .collect();
    // Slowest first; the file name keeps the order fixed between equal times.
    all.sort_by(|a, b| {
        b.ms_total
            .total_cmp(&a.ms_total)
            .then_with(|| a.file.cmp(&b.file))
    });
    let (files, next_offset) = crate::page(&all, offset, limit);
    ScriptStatsPage {
        total: all.len(),
        files,
        next_offset,
    }
}

#[cfg(not(feature = "script"))]
fn script_stats(_: &bevy_ecs::world::World, _: usize, _: Option<usize>) -> ScriptStatsPage {
    ScriptStatsPage {
        total: 0,
        files: Vec::new(),
        next_offset: None,
    }
}

fn stats(agent: &mut Agent, input: StatsInput) -> Result<StatsOutput, Errors> {
    let s = crate::session::get_mut(agent, &input.session)?;
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    let st = s.stats;
    Ok(StatsOutput {
        session: input.session,
        tick: s.sim.tick(),
        entities: s.sim.snapshot().entities.len(),
        steps: st.steps,
        step_ms_avg: r(if st.steps > 0 {
            st.total_ms / st.steps as f64
        } else {
            0.0
        }),
        step_ms_max: r(st.max_ms),
        step_ms_last: r(st.last_ms),
        render_ms_last: st.last_render_ms,
        late_pipelines: s.view.as_ref().map(engine_render::Offscreen::late_pipelines),
        asset_bytes: s.view.as_ref().map(engine_render::Offscreen::asset_bytes),
        views: s
            .view
            .as_ref()
            .map(|v| {
                v.view_costs()
                    .iter()
                    .map(|c| ViewCostOut {
                        camera: c.camera,
                        width: c.width,
                        height: c.height,
                        draw_calls: c.draw_calls,
                        instances: c.instances,
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty()),
        #[cfg(feature = "script")]
        script_heap_bytes: engine_script::heap_bytes(&s.sim.world),
        #[cfg(not(feature = "script"))]
        script_heap_bytes: None,
        events_held: s.sim.events().events.len(),
        process_heap_bytes: Some(engine_host::alloc::stats().live_bytes).filter(|b| *b > 0),
        scripts: input
            .scripts
            .then(|| script_stats(&s.sim.world, input.offset, input.limit)),
        slow_systems: slow_systems(&s.sim.world),
    })
}

/// The first 16 slow systems by name (decision 0355), or `None` without any.
fn slow_systems(world: &bevy_ecs::world::World) -> Option<Vec<SlowSystemOut>> {
    let rows = engine_core::slow::report(world);
    (!rows.is_empty()).then(|| {
        rows.into_iter()
            .take(16)
            .map(|r| SlowSystemOut {
                name: r.name,
                period: r.period,
                count: r.count,
                done: r.done,
                waited: r.waited,
                units_last: r.units_last,
                cost_us: (r.cost_us_last * 10.0).round() / 10.0,
            })
            .collect()
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct RaycastInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    /// Default 1000.
    pub max_distance: Option<f32>,
    /// The cell `origin` is in, for a world with `CellPosition` (decision 0379); the hit
    /// point is then in that cell too. Default cell zero.
    pub cell: Option<[i32; 3]>,
}

#[derive(Serialize, JsonSchema)]
pub struct RaycastOutput {
    pub tick: u64,
    /// The hit, or null when the ray hits nothing (or the scene has no physics).
    pub hit: Option<RaycastHit>,
}

#[derive(Serialize, JsonSchema)]
pub struct RaycastHit {
    pub entity: u64,
    pub distance: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

#[cfg(feature = "physics")]
fn raycast(agent: &mut Agent, input: RaycastInput) -> Result<RaycastOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let hit = engine_core::frame::raycast(
            &sim.world,
            engine_core::frame::CellPoint::new(input.cell.unwrap_or([0; 3]), input.origin),
            input.direction,
            input.max_distance.unwrap_or(1000.0),
            Default::default(),
        )
        .map(|h| RaycastHit {
            entity: h.entity,
            distance: h.distance,
            point: h.point,
            normal: h.normal,
        });
        Ok(RaycastOutput {
            tick: sim.tick(),
            hit,
        })
    })
}

/// Metres; capsules and cylinders along Y. `ConvexParts` as in `Collider`.
#[derive(Deserialize, JsonSchema, Clone)]
pub enum QueryShape {
    Ball { radius: f32 },
    Cuboid { half_extents: [f32; 3] },
    Capsule { half_height: f32, radius: f32 },
    Cylinder { half_height: f32, radius: f32 },
    ConvexParts { model: String, max_parts: u32 },
}

#[derive(Deserialize, JsonSchema)]
pub struct ShapeQueryInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub shape: QueryShape,
    pub position: [f32; 3],
    /// Quaternion x, y, z, w; default none.
    pub rotation: Option<[f32; 4]>,
    /// `CollisionLayers.member` bits to see; default all.
    pub layers: Option<u32>,
    /// Shape cast only: direction and distance (default 1000).
    pub direction: Option<[f32; 3]>,
    pub max_distance: Option<f32>,
}

#[derive(Serialize, JsonSchema)]
pub struct QueryTarget {
    /// Scene id, when the hit is an entity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<u64>,
    /// Game body key (decision 0311), when the hit is a body a game module owns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct OverlapOutput {
    pub tick: u64,
    pub hits: Vec<QueryTarget>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShapeCastOutput {
    pub tick: u64,
    pub hit: Option<ShapeCastHit>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShapeCastHit {
    #[serde(flatten)]
    pub target: QueryTarget,
    pub distance: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

#[cfg(feature = "physics")]
fn query_target(t: engine_physics::Target) -> QueryTarget {
    match t {
        engine_physics::Target::Entity(e) => QueryTarget {
            entity: Some(e),
            body: None,
        },
        engine_physics::Target::Body(b) => QueryTarget {
            entity: None,
            body: Some(b),
        },
    }
}

#[cfg(feature = "physics")]
fn query_shape(input: &ShapeQueryInput) -> engine_physics::components::ColliderShape {
    use engine_physics::components::ColliderShape as C;
    match &input.shape {
        QueryShape::Ball { radius } => C::Ball { radius: *radius },
        QueryShape::Cuboid { half_extents: h } => C::Cuboid {
            half_extents: engine_core::spatial::Vec3::new(h[0], h[1], h[2]),
        },
        QueryShape::Capsule { half_height, radius } => C::Capsule {
            half_height: *half_height,
            radius: *radius,
        },
        QueryShape::Cylinder { half_height, radius } => C::Cylinder {
            half_height: *half_height,
            radius: *radius,
        },
        // The input is borrowed and the physics shape owns its strings: one copy per query.
        QueryShape::ConvexParts { model, max_parts } => C::ConvexParts {
            model: model.clone(),
            max_parts: *max_parts,
        },
    }
}

#[cfg(feature = "physics")]
fn query_options(input: &ShapeQueryInput) -> engine_physics::QueryOptions {
    engine_physics::QueryOptions {
        layers: input.layers.unwrap_or(0),
        ..Default::default()
    }
}

#[cfg(feature = "physics")]
fn overlap(agent: &mut Agent, input: ShapeQueryInput) -> Result<OverlapOutput, Errors> {
    let shape = query_shape(&input);
    with_world(agent, &input.target, |_, sim, _| {
        let hits = engine_physics::overlap(
            &sim.world,
            &shape,
            input.position,
            input.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]),
            query_options(&input),
        )
        .map_err(|m| Errors::from(engine_core::Diagnostic::error("observe.shape", m)))?;
        Ok(OverlapOutput {
            tick: sim.tick(),
            hits: hits.into_iter().map(query_target).collect(),
        })
    })
}

#[cfg(feature = "physics")]
fn shape_cast(agent: &mut Agent, input: ShapeQueryInput) -> Result<ShapeCastOutput, Errors> {
    let shape = query_shape(&input);
    with_world(agent, &input.target, |_, sim, _| {
        let hit = engine_physics::shape_cast(
            &sim.world,
            &shape,
            input.position,
            input.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]),
            input.direction.unwrap_or([0.0, -1.0, 0.0]),
            input.max_distance.unwrap_or(1000.0),
            query_options(&input),
        )
        .map_err(|m| Errors::from(engine_core::Diagnostic::error("observe.shape", m)))?
        .map(|h| ShapeCastHit {
            target: query_target(h.target),
            distance: h.distance,
            point: h.point,
            normal: h.normal,
        });
        Ok(ShapeCastOutput {
            tick: sim.tick(),
            hit,
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct EventsInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Only this kind (e.g. `sound`).
    pub kind: Option<String>,
    /// Only events at or after this tick.
    pub since_tick: Option<u64>,
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct EventsOutput {
    pub tick: u64,
    pub total: usize,
    /// Older events already dropped from the bounded event log (it keeps the most recent
    /// ones, at least 16,384); 0 in short runs.
    pub dropped: u64,
    #[schemars(with = "Vec<Value>")]
    pub events: Vec<engine_core::EngineEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

fn events(agent: &mut Agent, input: EventsInput) -> Result<EventsOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let all: Vec<engine_core::EngineEvent> = sim
            .events()
            .events
            .iter()
            .filter(|e| input.kind.as_ref().is_none_or(|k| &e.kind == k))
            .filter(|e| input.since_tick.is_none_or(|t| e.tick >= t))
            .cloned()
            .collect();
        let (events, next_offset) = page(&all, input.offset, input.limit);
        Ok(EventsOutput {
            tick: sim.tick(),
            total: all.len(),
            dropped: sim.events().dropped,
            events,
            next_offset,
        })
    })
}
