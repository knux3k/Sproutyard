//! The development console (package TLS-6, decision 0638): a line of commands that drops down
//! over a running game. It is built only into development builds (cargo feature `console`);
//! a release package leaves the module out.
//!
//! Ownership: [`Console`] (an unregistered resource) owns the output rows and the scene id of
//! the panel while it is open. The panel is an ordinary screen `UiPanel` entity that exists
//! only while the console is open, so a scene that never opens it computes and hashes exactly
//! as before. Everything typed reaches the console as recorded `text` and `edit` input events
//! through the text field of that panel (decision 0513), and opening is the recorded action
//! `console`. A recording with console use therefore replays to the same hash: commands are
//! applied in `Stage::Input`, from the field's `Submit` event, to the same world.
//!
//! Commands change the simulation only through state the simulation already has (resources,
//! `Transform`, prefab spawns), the way a script does. Debug layers are presentation: they go
//! into [`ConsoleLayers`], which only the window reads.

mod commands;

use bevy_ecs::prelude::*;
use engine_core::actions::ActionState;
use engine_core::console::ConsoleLayers;
use engine_core::copy::spawn_scene_entity;
use engine_core::module::{Module, Stage};
use engine_core::spatial::{Color, Vec2};
use engine_core::ui::{Anchor, UiNode};
use engine_core::{Registry, Result};
use engine_ui3d::{UiContent, UiEventKind, UiEvents, UiInputSet, UiItem, UiPanel, UiTextEdit, UiWidget};
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

/// The action that opens (and closes) the console. A scene's action map that has no action of
/// this name gets `key:Backquote` bound to it when the scene loads.
pub const OPEN_ACTION: &str = "console";
/// The action that closes it: Escape stays a device key while a text field is edited.
pub const CLOSE_ACTION: &str = "console_close";
/// Name of the panel entity; a scene restored while the console was open drops it.
pub const PANEL_NAME: &str = "__console";

/// Output rows kept, and the longest row in characters.
pub const MAX_ROWS: usize = 64;
pub const MAX_ROW_CHARS: usize = 110;
/// Rows the panel shows at once.
const VISIBLE_ROWS: u32 = 12;
/// Item positions in the panel.
const ROWS_ITEM: usize = 0;
const LINE_ITEM: usize = 1;
const LINE_ID: &str = "line";

/// The console's own state. Not registered: never saved or hashed, rebuilt from the recorded
/// input on a replay.
#[derive(Resource, Debug, Default)]
pub struct Console {
    /// Scene id of the open panel; 0 while closed.
    pub panel: u64,
    /// What the commands printed, oldest first, `MAX_ROWS` at most.
    pub rows: VecDeque<String>,
}

/// The type registry the commands read and write resources with (made once per engine, like
/// the script module's).
#[derive(Resource, Clone)]
pub(crate) struct Host(pub Arc<Registry>);

pub struct ConsoleModule {
    registry: Box<dyn Fn() -> Registry + Send + Sync>,
    cache: OnceLock<Arc<Registry>>,
}

impl ConsoleModule {
    /// `registry` builds the engine-wide type registry (`set` and `res` reach any resource by
    /// name, a game's too).
    pub fn new(registry: impl Fn() -> Registry + Send + Sync + 'static) -> Self {
        Self {
            registry: Box::new(registry),
            cache: OnceLock::new(),
        }
    }

    fn registry(&self) -> Arc<Registry> {
        Arc::clone(self.cache.get_or_init(|| Arc::new((self.registry)())))
    }
}

impl Module for ConsoleModule {
    fn name(&self) -> &'static str {
        "console"
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // After the widget systems, so this tick's `Submit` is seen the tick it happens, and
        // in `Stage::Input`, which runs while the game is paused too (pausing is a command).
        schedule.add_systems(
            console_step
                .in_set(Stage::Input)
                .after(engine_input::InputApplied)
                .after(UiInputSet),
        );
    }

    fn init(&self, world: &mut World) -> Result<()> {
        // A scene saved with the console open holds its panel; the state that knew about it is
        // gone, so the panel goes too.
        let stale: Vec<Entity> = world
            .query::<(Entity, &engine_core::scene::SceneName)>()
            .iter(world)
            .filter(|(_, n)| n.0 == PANEL_NAME)
            .map(|(e, _)| e)
            .collect();
        for e in stale {
            world.despawn(e);
        }
        world.insert_resource(Console::default());
        world.insert_resource(Host(self.registry()));
        world.insert_resource(ConsoleLayers::default());
        // The layers the `layer` command offers (idempotent: hosts that observe install them).
        engine_core::debug::install(world);
        bind_keys(world);
        Ok(())
    }
}

/// Gives the scene's action map the two console actions when it has none of that name, so a
/// game needs no setup (a game that binds them itself keeps its own keys).
fn bind_keys(world: &mut World) {
    use engine_input::{ActionDef, ActionMap, Binding};
    let Some(mut map) = world.get_resource_mut::<ActionMap>() else {
        return;
    };
    for (action, key) in [(OPEN_ACTION, "key:Backquote"), (CLOSE_ACTION, "key:Escape")] {
        map.actions
            .entry(action.to_string())
            .or_insert_with(|| ActionDef {
                bindings: vec![Binding::new(key)],
                set: String::new(),
            });
    }
}

fn console_step(world: &mut World) {
    let Some(host) = world.get_resource::<Host>().map(|h| Arc::clone(&h.0)) else {
        return;
    };
    let (open_pressed, close_pressed) = world.get_resource::<ActionState>().map_or((false, false), |a| {
        (a.just_pressed(OPEN_ACTION), a.just_pressed(CLOSE_ACTION))
    });
    let panel = world.get_resource::<Console>().map_or(0, |c| c.panel);
    if panel == 0 {
        if open_pressed {
            open(world);
        }
        return;
    }
    if open_pressed || close_pressed {
        close(world);
        return;
    }
    let Some(line) = submitted(world, panel) else {
        return;
    };
    let rows = commands::run(world, &host, &line);
    show(world, panel, &line, rows);
}

/// The text of the console's field when Enter was pressed in it this tick.
fn submitted(world: &mut World, panel: u64) -> Option<String> {
    let hit = world
        .get_resource::<UiEvents>()?
        .0
        .iter()
        .any(|e| e.panel == panel && e.kind == UiEventKind::Submit && e.item == LINE_ID);
    if !hit {
        return None;
    }
    let e = panel_entity(world, panel)?;
    let mut content = world.get_mut::<UiContent>(e)?;
    let UiWidget::TextField {
        text, caret, anchor, ..
    } = &mut content.items.get_mut(LINE_ITEM)?.widget
    else {
        return None;
    };
    (*caret, *anchor) = (0, 0);
    Some(std::mem::take(text))
}

fn panel_entity(world: &mut World, panel: u64) -> Option<Entity> {
    world
        .query::<(Entity, &engine_core::scene::SceneId)>()
        .iter(world)
        .find(|(_, id)| id.0 == panel)
        .map(|(e, _)| e)
}

/// Prints the typed line and what it gave, and scrolls the list to the end.
fn show(world: &mut World, panel: u64, line: &str, result: Vec<String>) {
    let Some(mut console) = world.get_resource_mut::<Console>() else {
        return;
    };
    if !line.trim().is_empty() {
        console.rows.push_back(clip(&format!("> {}", line.trim())));
    }
    for r in result {
        console.rows.push_back(clip(&r));
    }
    while console.rows.len() > MAX_ROWS {
        console.rows.pop_front();
    }
    // A copy of the rows for the widget: the console keeps its own list, the panel's is
    // rebuilt from it each time.
    let rows: Vec<String> = console.rows.iter().cloned().collect();
    let Some(e) = panel_entity(world, panel) else {
        return;
    };
    if let Some(mut content) = world.get_mut::<UiContent>(e)
        && let Some(UiItem {
            widget: UiWidget::List {
                rows: shown, scroll, ..
            },
            ..
        }) = content.items.get_mut(ROWS_ITEM)
    {
        *scroll = rows.len().saturating_sub(VISIBLE_ROWS as usize) as f32;
        *shown = rows;
    }
}

/// One row cut to [`MAX_ROW_CHARS`] characters (on a character boundary).
pub(crate) fn clip(s: &str) -> String {
    match s.char_indices().nth(MAX_ROW_CHARS) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s.to_string(),
    }
}

fn open(world: &mut World) {
    let (e, id) = spawn_scene_entity(world, Some(PANEL_NAME));
    let rows: Vec<String> = world
        .get_resource::<Console>()
        .map(|c| c.rows.iter().cloned().collect())
        .unwrap_or_default();
    let scroll = rows.len().saturating_sub(VISIBLE_ROWS as usize) as f32;
    let color = |r, g, b, a| Color { r, g, b, a };
    world.entity_mut(e).insert((
        UiPanel {
            size: Vec2 { x: 1.6, y: 0.62 },
            padding: 0.02,
            gap: 0.012,
            text_size: 0.036,
            background: color(0.02, 0.03, 0.05, 0.92),
            ..UiPanel::default()
        },
        UiContent {
            items: vec![
                UiItem::new(
                    "rows",
                    UiWidget::List {
                        rows,
                        visible: VISIBLE_ROWS,
                        scroll,
                        selected: -1,
                    },
                ),
                UiItem::new(
                    LINE_ID,
                    UiWidget::TextField {
                        text: String::new(),
                        hint: "help".to_string(),
                        max_chars: 200,
                        lines: 1,
                        caret: 0,
                        anchor: 0,
                    },
                ),
            ],
        },
        UiNode {
            anchor: Anchor::Top,
            offset: Vec2 { x: 0.0, y: 8.0 },
            size: Vec2 { x: 960.0, y: 372.0 },
            layer: 10_000,
        },
    ));
    world.insert_resource(UiTextEdit {
        panel: id.0,
        item: LINE_ITEM as i32,
    });
    if let Some(mut c) = world.get_resource_mut::<Console>() {
        c.panel = id.0;
    }
}

fn close(world: &mut World) {
    let panel = world.get_resource::<Console>().map_or(0, |c| c.panel);
    if let Some(e) = panel_entity(world, panel) {
        world.despawn(e);
    }
    if let Some(mut c) = world.get_resource_mut::<Console>() {
        c.panel = 0;
    }
    // The widget system ends editing on its own once the field is gone; saying so here keeps
    // the hashed resource right in the same tick.
    world.insert_resource(UiTextEdit { panel: 0, item: -1 });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_cut_on_a_character_boundary() {
        let long: String = "é".repeat(MAX_ROW_CHARS + 20);
        let c = clip(&long);
        assert_eq!(c.chars().count(), MAX_ROW_CHARS + 3);
        assert!(c.ends_with("..."));
        assert_eq!(clip("short"), "short");
    }
}
