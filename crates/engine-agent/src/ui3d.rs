//! World-space UI operations (cargo feature `ui3d`): point at panels from a script or an agent,
//! and read where panels and their items are, without a screenshot.

use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, op};
use engine_core::Errors;
use engine_core::scene::SceneId;
use engine_ui3d::{PointerKind, UiEvents, UiPointer, UiPointers, UiRuntime};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "ui3d_point",
            "Set UI pointers of a live session, run `ticks` ticks (default 1), return the UI events. \
             World pointers: rays or touches; `[]` lifts them. `screen` presses a screen panel at \
             `at` (panel meters). Press, then release, to click.",
            true,
            point,
        ),
        op(
            "ui3d_panels",
            "List widget panels: id, `on_screen`, items (id, kind, rect in panel meters, value), \
             `overflow`; `focus` per player under `UiNavigation`. `session` or `scene`.",
            false,
            panels,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct PointInput {
    pub session: String,
    /// World pointers; absent leaves them as they are.
    #[serde(default)]
    pub pointers: Option<Vec<PointerIn>>,
    /// The screen pointer (decision 0525).
    #[serde(default)]
    pub screen: Option<ScreenIn>,
    #[serde(default = "one")]
    pub ticks: u64,
}

fn one() -> u64 {
    1
}

#[derive(Deserialize, JsonSchema)]
pub struct PointerIn {
    #[serde(default)]
    pub id: u32,
    /// `ray` (default) or `touch`.
    pub kind: Option<String>,
    pub origin: [f32; 3],
    #[serde(default)]
    pub direction: [f32; 3],
    #[serde(default)]
    pub pressed: bool,
    #[serde(default)]
    pub scroll: f32,
}

/// The screen pointer on one screen panel, sent as the recorded `ui.screen.*` actions.
#[derive(Deserialize, JsonSchema)]
pub struct ScreenIn {
    /// Scene id of the screen panel.
    pub node: u64,
    /// Point in panel meters from its top-left corner (y down).
    pub at: [f32; 2],
    #[serde(default)]
    pub pressed: bool,
    /// List rows for the first tick (positive moves down).
    #[serde(default)]
    pub scroll: f32,
}

#[derive(Serialize, JsonSchema)]
pub struct EventOut {
    pub tick: u64,
    pub panel: u64,
    pub item: String,
    /// `click`, `toggle`, `slide`, `select`, `scroll`, `focus` or `hover` (0534).
    pub kind: String,
    pub value: f32,
    pub pointer: u32,
}

#[derive(Serialize, JsonSchema)]
pub struct PointOutput {
    pub tick: u64,
    pub events: Vec<EventOut>,
}

fn point(agent: &mut Agent, input: PointInput) -> Result<PointOutput, Errors> {
    let target = WorldTarget {
        session: Some(input.session),
        ..Default::default()
    };
    with_world(agent, &target, |_, sim, _| {
        if let Some(sp) = &input.screen {
            screen_actions(sim, sp)?;
        }
        if let Some(list) = &input.pointers {
            let pointers = list
                .iter()
                .map(|p| UiPointer {
                    id: p.id,
                    kind: if p.kind.as_deref() == Some("touch") {
                        PointerKind::Touch
                    } else {
                        PointerKind::Ray
                    },
                    origin: p.origin,
                    direction: p.direction,
                    pressed: p.pressed,
                    scroll: p.scroll,
                })
                .collect();
            sim.world.insert_resource(UiPointers(pointers));
        }
        let mut events = Vec::new();
        for _ in 0..input.ticks.clamp(1, 600) {
            sim.step();
            let tick = sim.tick();
            if let Some(e) = sim.world.get_resource::<UiEvents>() {
                events.extend(e.0.iter().map(|e| EventOut {
                    tick,
                    panel: e.panel,
                    item: e.item.clone(),
                    kind: format!("{:?}", e.kind).to_lowercase(),
                    value: e.value,
                    pointer: e.pointer,
                }));
            }
        }
        // A scroll amount applies to one tick only.
        if let Some(mut pointers) = sim.world.get_resource_mut::<UiPointers>() {
            for p in &mut pointers.0 {
                p.scroll = 0.0;
            }
        }
        Ok(PointOutput {
            tick: sim.tick(),
            events,
        })
    })
}

/// Queues the `ui.screen.*` actions for the next tick, as the window does for a mouse press:
/// `at` in panel meters becomes fractions of the panel's node. Recorded like all input.
fn screen_actions(sim: &mut engine_core::Sim, sp: &ScreenIn) -> Result<(), Errors> {
    use engine_core::ui::UiNode;
    use engine_core::ui_screen::{
        MAX_POINTER_NODE, POINTER_DOWN, POINTER_NODE, POINTER_SCROLL, POINTER_X, POINTER_Y, fit,
    };
    let found = sim
        .world
        .query::<(&SceneId, &engine_ui3d::UiPanel, &UiNode)>()
        .iter(&sim.world)
        .find(|(id, ..)| id.0 == sp.node)
        .map(|(_, p, n)| (p.size, n.size));
    let Some((panel, node)) = found.filter(|_| sp.node <= MAX_POINTER_NODE) else {
        return Err(engine_core::Diagnostic::error(
            engine_ui3d::module::codes::NO_SCREEN_PANEL,
            format!("no screen panel with scene id {}", sp.node),
        )
        .fix("give the scene id of an entity with UiPanel and UiNode (see ui3d_panels, on_screen)")
        .into());
    };
    let (s, ox, oy) = fit(panel, node.x, node.y);
    let frac = |v: f32, o: f32, n: f32| if n > 0.0 { (o + v * s) / n } else { 0.0 };
    let tick = sim.tick();
    for (name, value, at) in [
        (POINTER_NODE, sp.node as f32, tick),
        (POINTER_X, frac(sp.at[0], ox, node.x), tick),
        (POINTER_Y, frac(sp.at[1], oy, node.y), tick),
        (POINTER_DOWN, if sp.pressed { 1.0 } else { 0.0 }, tick),
        (POINTER_SCROLL, sp.scroll, tick),
        (POINTER_SCROLL, 0.0, tick + 1),
    ] {
        crate::engine::queue_live(sim, at, name, true, value)?;
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
pub struct PanelsInput {
    #[serde(flatten)]
    pub target: WorldTarget,
}

#[derive(Serialize, JsonSchema)]
pub struct ItemOut {
    pub id: String,
    pub kind: String,
    /// `[x, y, width, height]` in meters from the panel's top-left corner.
    pub rect: [f32; 4],
    /// Slider value, toggle 0/1, progress, list, tab, dropdown or radio choice, scroll offset,
    /// text length.
    pub value: Option<f32>,
    /// A label's or button's words as drawn (tokens and the player's language in), or a text
    /// field's own text: the first 120 bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// At most 120 bytes of `text`, cut at a character boundary, so the answer stays bounded.
fn shorten(text: &str) -> String {
    let mut end = text.len().min(120);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

#[derive(Serialize, JsonSchema)]
pub struct PanelOut {
    pub id: u64,
    /// Placed on the screen by a `UiNode` (decision 0524), not in the world.
    pub on_screen: bool,
    pub size: [f32; 2],
    pub overflow: bool,
    pub items: Vec<ItemOut>,
}

/// One player's focus (decision 0526).
#[derive(Serialize, JsonSchema)]
pub struct FocusOut {
    /// Player slot of `UiNavigation`.
    pub player: u32,
    /// Scene id of the focused panel (0: nothing focused).
    pub panel: u64,
    /// The focused item's `id` (empty when it has none or nothing is focused).
    pub item: String,
    /// Open dialogs (`UiFocusTrap`), oldest first.
    pub dialogs: Vec<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct PanelsOutput {
    pub panels: Vec<PanelOut>,
    /// Empty without `UiNavigation`.
    pub focus: Vec<FocusOut>,
}

fn panels(agent: &mut Agent, input: PanelsInput) -> Result<PanelsOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        use engine_ui3d::{UiContent, UiPanel, UiWidget};
        // Cloned out of the world so the runtime's layout cache can be read beside them.
        let mut found: Vec<(u64, UiPanel, UiContent, bool)> = sim
            .world
            .query::<(&SceneId, &UiPanel, &UiContent, Option<&engine_core::ui::UiNode>)>()
            .iter(&sim.world)
            .map(|(i, p, c, n)| (i.0, p.clone(), c.clone(), n.is_some()))
            .collect();
        found.sort_by_key(|f| f.0);
        let Some(rt) = sim.world.get_resource::<UiRuntime>() else {
            return Ok(PanelsOutput {
                panels: Vec::new(),
                focus: Vec::new(),
            });
        };
        rt.sync_labels(&sim.world);
        let focus = match sim.world.get_resource::<engine_ui3d::UiFocus>() {
            Some(f) if sim.world.contains_resource::<engine_ui3d::UiNavigation>() => f
                .players
                .iter()
                .zip(0u32..)
                .map(|(slot, player)| FocusOut {
                    player,
                    panel: slot.panel,
                    item: found
                        .iter()
                        .find(|p| p.0 == slot.panel)
                        .and_then(|p| p.2.items.get(usize::try_from(slot.item).ok()?))
                        .map(|it| it.id.clone())
                        .unwrap_or_default(),
                    dialogs: slot.returns.iter().map(|r| r.dialog).collect(),
                })
                .collect(),
            _ => Vec::new(),
        };
        let panels = found
            .into_iter()
            .map(|(id, panel, content, on_screen)| {
                let lay = rt.layout(id, &panel, &content);
                // The words as the player sees them: tokens and the player's language in.
                let drawn = rt.drawn_content(id, &content);
                let items = content
                    .items
                    .iter()
                    .zip(drawn.items.iter())
                    .zip(lay.rects.iter())
                    .map(|((item, shown), r)| {
                        let (kind, value) = match &item.widget {
                            UiWidget::Label { .. } => ("label", None),
                            UiWidget::Button { .. } => ("button", None),
                            UiWidget::Toggle { on, .. } => ("toggle", Some(f32::from(u8::from(*on)))),
                            UiWidget::Slider { value, .. } => ("slider", Some(*value)),
                            UiWidget::Progress { value, .. } => ("progress", Some(*value)),
                            UiWidget::List { selected, .. } => ("list", Some(*selected as f32)),
                            UiWidget::Slots { selected, .. } => ("slots", Some(*selected as f32)),
                            UiWidget::TextField { text, .. } => {
                                ("text", Some(engine_ui3d::text_field::count(text) as f32))
                            }
                            UiWidget::Spacer => ("spacer", None),
                            UiWidget::Row { .. } => ("row", None),
                            UiWidget::Column { .. } => ("column", None),
                            UiWidget::Grid { .. } => ("grid", None),
                            UiWidget::Scroll { scroll, .. } => ("scroll", Some(*scroll)),
                            UiWidget::Tabs { selected, .. } => ("tabs", Some(*selected as f32)),
                            UiWidget::Dropdown { selected, .. } => ("dropdown", Some(*selected as f32)),
                            UiWidget::Radio { selected, .. } => ("radio", Some(*selected as f32)),
                            UiWidget::Image { .. } => ("image", None),
                            UiWidget::Icon { .. } => ("icon", None),
                        };
                        ItemOut {
                            id: item.id.clone(),
                            kind: kind.into(),
                            rect: [r.x, r.y, r.w, r.h],
                            value,
                            text: match (&item.widget, &shown.widget) {
                                (UiWidget::TextField { text, .. }, _) => Some(shorten(text)),
                                (
                                    UiWidget::Label { .. } | UiWidget::Button { .. },
                                    UiWidget::Label { text, .. } | UiWidget::Button { text, .. },
                                ) => Some(shorten(text)),
                                _ => None,
                            },
                        }
                    })
                    .collect();
                PanelOut {
                    id,
                    on_screen,
                    size: [panel.size.x, panel.size.y],
                    overflow: lay.overflow,
                    items,
                }
            })
            .collect();
        Ok(PanelsOutput { panels, focus })
    })
}
