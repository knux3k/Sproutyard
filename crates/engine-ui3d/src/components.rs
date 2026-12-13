//! Scene components of world-space UI. A panel is ONE entity: [`UiPanel`] (where and how big,
//! colors) plus [`UiContent`] (its items). One entity per panel, not one per button, keeps
//! scenes small, layout cached and large amounts of text cheap.
//!
//! Conventions: sizes are meters. A panel's front faces its local +Z; its local x is right and
//! y is up; the entity's `Transform` (or `Position`) places its centre. Items flow left to
//! right, top to bottom, across `columns` equal columns.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::builtin::SceneRef;
use engine_core::spatial::{Color, Vec2, Vec3};

/// How a panel turns toward the viewer (the first camera). Done in the simulation each tick, so
/// pointer hits agree with what is drawn.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiFace {
    /// Keep the entity's own rotation.
    #[default]
    Fixed,
    /// Turn around the world's up axis only (stays upright).
    Yaw,
    /// Face the camera fully.
    Camera,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// A panel placed in the world.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiPanel {
    /// Width and height in meters.
    pub size: Vec2,
    /// Equal columns across the panel (at least 1).
    pub columns: u32,
    /// Space between the edge and the items, and between items, in meters.
    pub padding: f32,
    pub gap: f32,
    /// Text height (the "em") in meters for labels that give no size. 0.04 is readable at arm's
    /// length (0.6 m), about 3.8 degrees.
    pub text_size: f32,
    pub face: UiFace,
    /// Beyond this distance from the viewer the panel is not drawn (0: always drawn).
    pub max_distance: f32,
    /// Pointers can use it.
    pub interactive: bool,
    pub background: Color,
    pub text_color: Color,
    /// Fill of widgets (buttons, slider tracks, list rows) and their highlight colors.
    pub widget: Color,
    pub hover: Color,
    pub accent: Color,
}

impl Default for UiPanel {
    fn default() -> Self {
        Self {
            size: Vec2 { x: 0.5, y: 0.3 },
            columns: 1,
            padding: 0.015,
            gap: 0.008,
            text_size: 0.03,
            face: UiFace::Fixed,
            max_distance: 0.0,
            interactive: true,
            background: Color {
                r: 0.02,
                g: 0.03,
                b: 0.05,
                a: 0.85,
            },
            text_color: Color {
                r: 0.92,
                g: 0.95,
                b: 1.0,
                a: 1.0,
            },
            widget: Color {
                r: 0.12,
                g: 0.17,
                b: 0.24,
                a: 1.0,
            },
            hover: Color {
                r: 0.2,
                g: 0.3,
                b: 0.42,
                a: 1.0,
            },
            accent: Color {
                r: 0.1,
                g: 0.55,
                b: 0.95,
                a: 1.0,
            },
        }
    }
}

/// What an item is. Values live in the item, so they are part of the scene state: a slider
/// the pointer moved is saved, hashed and replayed like any other component data.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum UiWidget {
    /// Text, wrapped to the item's width. `size` 0 uses the panel's `text_size`.
    Label { text: String, size: f32, align: UiAlign },
    /// A button. Clicking sets input action `action` (when not empty) for the tick.
    Button { text: String, action: String },
    /// A switch: `on` flips on click.
    Toggle { text: String, on: bool },
    /// A slider from `min` to `max`, dragged along its track.
    Slider {
        text: String,
        min: f32,
        max: f32,
        value: f32,
    },
    /// A bar filled `value` (0..1).
    Progress { text: String, value: f32 },
    /// Rows of text, `visible` of them at a time from row `scroll`; clicking a row selects it
    /// (`selected`, -1 for none); a pointer's scroll axis moves `scroll`.
    List {
        rows: Vec<String>,
        visible: u32,
        scroll: f32,
        selected: i32,
    },
    /// A grid of inventory slots (decision 0536): `slots[i]` is the name of what slot `i` holds,
    /// empty for an empty slot, laid out `columns` across in square cells. Dragging a held
    /// slot onto another slot of any panel moves it there, or swaps the two when the target
    /// holds something; a click selects (`selected`, -1 for none).
    Slots {
        slots: Vec<String>,
        columns: u32,
        selected: i32,
    },
    /// A text field (decision 0513): while it is the edited field (`UiTextEdit`), typed text
    /// goes in at the caret. `hint` shows dimmed while it is empty; it holds at most
    /// `max_chars` characters (0: 4096); `lines` 1 scrolls sideways, more wrap at its width and
    /// scroll down to the caret. `caret` and `anchor` are the two ends of the selection in
    /// characters (equal: none). Enter in a one-line field sends a `Submit` event.
    TextField {
        text: String,
        hint: String,
        max_chars: u32,
        lines: u32,
        caret: u32,
        anchor: u32,
    },
    /// Empty space. In a `Row` it is flexible space: with `span` 1 on both sides of a button
    /// it centres it.
    Spacer,
    /// A container (decision 0532): the next `children` items (each with everything inside it)
    /// side by side, `gap` apart, `padding` in from its edges. A child's `span` is its share of
    /// the width; span 0 takes the width its content needs. `align` places children shorter
    /// than the row.
    Row {
        children: u32,
        gap: f32,
        padding: f32,
        align: UiCross,
    },
    /// A container: the next `children` items stacked top to bottom. `align` gives every child
    /// the full width (`Stretch`) or the width its content needs, placed at the start, centre
    /// or end.
    Column {
        children: u32,
        gap: f32,
        padding: f32,
        align: UiCross,
    },
    /// A container: the next `children` items in `columns` equal columns, flowing left to
    /// right and top to bottom; a child's `span` is the columns it takes.
    Grid {
        children: u32,
        columns: u32,
        gap: f32,
        padding: f32,
    },
    /// A container: the next `children` items stacked as in a `Column`, shown in the item's
    /// height and moved up by `scroll` meters (wheel, stick, and focus moving onto a child
    /// scroll it). Children outside it are cut at its edges and only visible ones are drawn.
    /// Give the item a `height`; 0 shows all children.
    Scroll {
        children: u32,
        gap: f32,
        padding: f32,
        scroll: f32,
    },
    /// Tab pages: a bar of `tabs` above the next `children` items, one page each; only page
    /// `selected` is laid out and drawn. Clicking a tab, left and right on the focused bar, and
    /// next and previous tab while focus is inside it change `selected`.
    Tabs {
        tabs: Vec<String>,
        selected: i32,
        children: u32,
    },
    /// One choice of `options` shown as a box; pressing it opens the list over the widgets
    /// below it (`open`), and choosing a row sets `selected` and closes it. With focus, accept
    /// opens and closes it and up and down change the choice while it is open.
    Dropdown {
        options: Vec<String>,
        selected: i32,
        open: bool,
    },
    /// One choice of `options`, all shown, `columns` across (1: a column); clicking one, or
    /// left and right with focus, selects it.
    Radio {
        options: Vec<String>,
        selected: i32,
        columns: u32,
    },
    /// An image file (relative to the scene) or `builtin:<name>`, stretched to the item and
    /// tinted by `color`. Without a `height` it is square.
    Image { image: String, color: Color },
    /// A small image `size` meters square (0: the text size), centred in its item, tinted by
    /// `color`; in a `Row` with span 0 it takes only its own width.
    Icon { image: String, size: f32, color: Color },
}

/// How a container places a child across its direction (decision 0532): the height of a
/// `Row`'s children, the width of a `Column`'s.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiCross {
    /// The child fills the container across.
    #[default]
    Stretch,
    Start,
    Center,
    End,
}

/// One item of a panel.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct UiItem {
    /// Name given in events (empty for items nobody listens to).
    pub id: String,
    /// Columns taken (at least 1).
    pub span: u32,
    /// Height in meters; 0 picks one from the content.
    pub height: f32,
    pub widget: UiWidget,
}

impl UiItem {
    pub fn new(id: &str, widget: UiWidget) -> Self {
        Self {
            id: id.to_string(),
            span: 1,
            height: 0.0,
            widget,
        }
    }
}

/// The items of a panel, in flow order.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiContent {
    /// Each item's `widget` is one of: `Label {text, size, align}`, `Button {text, action}`,
    /// `Toggle {text, on}`, `Slider {text, min, max, value}`, `Progress {text, value}`,
    /// `List {rows, visible, scroll, selected}`, `Slots {slots, columns, selected}`,
    /// `TextField {text, hint, max_chars, lines, caret, anchor}`, `Spacer`, the containers
    /// `Row {children, gap, padding, align}`, `Column {children, gap, padding, align}`,
    /// `Grid {children, columns, gap, padding}`, `Scroll {children, gap, padding, scroll}`,
    /// `Tabs {tabs, selected, children}`, and `Dropdown {options, selected, open}`,
    /// `Radio {options, selected, columns}`, `Image {image, color}`, `Icon {image, size, color}`.
    /// A container holds the `children` items that follow it, each with its own contents.
    pub items: Vec<UiItem>,
}

/// A world canvas (decision 0202): a flat rectangle in the world that screen UI nodes are drawn
/// on instead of the screen. Nodes join it with `engine_core::ui::UiOnCanvas`; their
/// anchors and offsets are measured in `pixels`, so a menu built for a screen of that size is
/// drawn here unchanged. A world pointer on the canvas presses the top-most `UiButton` under it.
/// The entity's `Transform` (or `Position`) places the centre; the front faces local +Z.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiCanvas {
    /// Width and height in meters.
    pub size: Vec2,
    /// The screen size its nodes are laid out for, in pixels.
    pub pixels: Vec2,
    /// Beyond this distance from the viewer it is not drawn (0: always drawn).
    pub max_distance: f32,
    /// Pointers can press its buttons.
    pub interactive: bool,
}

impl Default for UiCanvas {
    fn default() -> Self {
        Self {
            size: Vec2 { x: 1.6, y: 0.9 },
            pixels: Vec2 { x: 1280.0, y: 720.0 },
            max_distance: 0.0,
            interactive: true,
        }
    }
}

/// Places the panel relative to another entity each tick (a wrist panel, a panel that
/// follows the head). `offset` is in the target's own axes when `relative`, else in world
/// axes. `smoothing` is a time constant in seconds (0: no lag).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiAnchor {
    pub target: SceneRef,
    pub offset: Vec3,
    pub relative: bool,
    pub smoothing: f32,
}

/// Makes this entity a pointing ray for panels and canvases (decision 0729): from its place
/// along its local -Z axis (the way an OpenXR aim pose and a camera look), pressed while the
/// input action `press` is held, scrolled by the action `scroll` (rows per tick; empty: none).
/// Put it on a tracked aim entity (`XrTracked` with `LeftAim` or `RightAim`) for controller
/// lasers. The module writes it into `UiPointers` under id `pointer` each tick, before the
/// panels read them; other pointer ids there (a test, an operation) are left alone.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiRay {
    pub pointer: u32,
    pub press: String,
    pub scroll: String,
}

/// Tooltips of a panel's items and slots (decision 0537): the text shows next to an item once
/// a pointer has rested on it for `delay` ticks, and goes when the pointer moves to another
/// item or presses. Drawn by the panel, over everything of it.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiTooltips {
    /// Ticks the pointer rests on an item before its tip shows.
    pub delay: u32,
    pub tips: Vec<UiTip>,
}

/// One tooltip of [`UiTooltips`].
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiTip {
    /// The item's `id`.
    pub item: String,
    /// For a `Slots` item, the slot the tip belongs to; -1 for the whole item (a slot with no
    /// tip of its own shows the item's).
    pub slot: i32,
    pub text: String,
}

/// Scrolling a list with a stick or any axis action (decision 0537), beside the pointer's
/// wheel: the list player 0's focus is on, else the list a pointer is over, moves `rows_per_second`
/// rows a second at full deflection. The action is recorded input like every action.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct UiScrollStick {
    /// The axis action, -1 to 1 (positive scrolls down).
    pub action: String,
    pub rows_per_second: f32,
    /// Deflection below this does nothing; above it the rate grows from zero.
    pub deadzone: f32,
}

impl Default for UiScrollStick {
    fn default() -> Self {
        Self {
            action: "ui.scroll".into(),
            rows_per_second: 12.0,
            deadzone: 0.2,
        }
    }
}

/// Turns a `Yaw` or `Camera` panel about another up axis than the world's (decision 0538): a
/// panel on a round world faces the viewer upright by its local up. `axis` is the up
/// direction in world axes, or, when `from` names an entity, in that entity's own axes (a
/// character whose up follows its place on the planet). Without it the world's +Y is up.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiFaceAxis {
    pub axis: Vec3,
    /// Scene id of the entity `axis` is relative to; 0 for the world.
    pub from: u64,
}

/// Names of the input actions that move one player's focus (decision 0526). Bind them in the
/// action map like any action (pad and keys); empty names are never pressed.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct UiNavActions {
    pub up: String,
    pub down: String,
    pub left: String,
    pub right: String,
    /// Presses the focused button, flips a toggle, selects a list row.
    pub accept: String,
    /// Presses the open dialog's `UiFocusTrap::cancel_action`.
    pub cancel: String,
    /// Move focus to the next or previous panel (tab pages), in scene id order.
    pub next_tab: String,
    pub prev_tab: String,
}

impl UiNavActions {
    /// `ui.up`, `ui.down`, ... `ui.next_tab`, `ui.prev_tab` with `prefix` in front (`p2.`
    /// gives `p2.ui.up`).
    pub fn named(prefix: &str) -> Self {
        let n = |s: &str| format!("{prefix}ui.{s}");
        Self {
            up: n("up"),
            down: n("down"),
            left: n("left"),
            right: n("right"),
            accept: n("accept"),
            cancel: n("cancel"),
            next_tab: n("next_tab"),
            prev_tab: n("prev_tab"),
        }
    }
}

/// Turns on focus and navigation without a mouse for widget panels (decision 0526): one
/// focused widget per player, moved by named actions, drawn with a ring in the panel's
/// `accent` colour. Neighbours come from the item rectangles of the focused panel, or from a
/// panel's `UiFocusLinks`; `next_tab` and `prev_tab` move between panels. The pointer moves
/// player 0's focus to the item it comes onto. Focus itself is the `UiFocus` resource.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct UiNavigation {
    /// One entry per player slot; slot 0 also follows the pointer.
    pub players: Vec<UiNavActions>,
    /// A held direction repeats after this many seconds...
    pub repeat_delay: f32,
    /// ...then every this many seconds.
    pub repeat_interval: f32,
    /// Left and right move a focused slider by (max - min) / `slider_steps`.
    pub slider_steps: u32,
}

impl Default for UiNavigation {
    fn default() -> Self {
        Self {
            players: vec![UiNavActions::named("")],
            repeat_delay: 0.4,
            repeat_interval: 0.1,
            slider_steps: 20,
        }
    }
}

/// A direction of a navigation action.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiNavDir {
    #[default]
    None,
    Up,
    Down,
    Left,
    Right,
}

/// Where focus goes back to when a dialog closes (decision 0527).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiFocusReturn {
    /// Scene id of the dialog panel (`UiFocusTrap`).
    pub dialog: u64,
    /// Focus before it opened: panel scene id and item index.
    pub panel: u64,
    pub item: i32,
}

/// One player's focus (decision 0526). Simulation state: saved, hashed and replayed.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFocusSlot {
    /// Scene id of the focused panel (0: nothing focused).
    pub panel: u64,
    /// Index of the focused item in its `UiContent` (-1: none).
    pub item: i32,
    /// The direction held down, and for how long (seconds), for repeats.
    pub held: UiNavDir,
    pub held_time: f32,
    /// The item the pointer was on last tick (panel 0: none); focus follows it only when it
    /// changes, so a resting mouse does not undo pad moves.
    pub hover_panel: u64,
    pub hover_item: i32,
    /// Open dialogs, oldest first, with the focus to restore when each closes.
    pub returns: Vec<UiFocusReturn>,
}

/// Focus of every player slot of `UiNavigation`, filled by the widget module. A scene may set
/// it to start focus on a given item.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFocus {
    pub players: Vec<UiFocusSlot>,
}

/// Makes a panel a dialog (decision 0527): while it is shown (no `Off`), every player's focus
/// stays inside it, and when it is hidden or removed focus goes back to where it was. The
/// newest dialog (highest scene id among those opened together) holds focus.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFocusTrap {
    /// Action pressed for one tick when a player presses cancel inside the dialog (a script
    /// closes it); empty for none.
    pub cancel_action: String,
}

/// Explicit focus neighbours of one item, by item `id`. An empty name keeps the neighbour
/// found from geometry. A name is looked for in the same panel first, then in other panels by
/// scene id.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFocusLink {
    pub item: String,
    pub up: String,
    pub down: String,
    pub left: String,
    pub right: String,
}

/// Focus overrides of a panel (decision 0526): which item takes focus first, and explicit
/// neighbours where the layout's geometry picks the wrong one (or to cross to another panel).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFocusLinks {
    /// Item `id` focused when focus enters the panel; empty for the first focusable item.
    pub first: String,
    pub links: Vec<UiFocusLink>,
}

/// The text field being edited (decision 0513): typed text and edit events go to it. Set by a
/// press on a field, by player 0's focus coming onto one (with `UiNavigation`), or by a scene
/// or script; a press elsewhere or focus moving off ends it (panel 0). Simulation state:
/// saved, hashed and replayed. A scene without text fields never gets it.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiTextEdit {
    /// Scene id of the panel (0: no field is edited).
    pub panel: u64,
    /// Index of the `TextField` item in its `UiContent`.
    pub item: i32,
}

/// Which font draws panel text. A scene resource; without it the small built-in font is used
/// (capital letters only). `font` is a TrueType or OpenType file relative to the scene, or
/// `builtin:sans` / `builtin:mono`, the embedded fonts of screen text.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFontConfig {
    pub font: String,
}

/// The look of every widget panel in one place (decision 0533). With this resource, each panel
/// draws with these colours instead of its own, its text is `text_scale` times its
/// `text_size`, fills have rounded corners, and the panel and widget fills can come from
/// nine-slice images. Without it every panel looks as it did. Part of the scene: saved and
/// hashed, because text size moves what a pointer lands on.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct UiTheme {
    pub background: Color,
    pub text: Color,
    /// Fills of buttons, tracks, rows and boxes, and their colour under a pointer.
    pub widget: Color,
    pub hover: Color,
    /// Pressed and chosen things, filled bars.
    pub accent: Color,
    /// The focus ring and its thickness, as a share of the text size.
    pub focus: Color,
    pub focus_width: f32,
    /// Corner radius of fills, as a share of the text size (0: square; a fill is never more
    /// round than half its height).
    pub radius: f32,
    /// Multiplies every panel's `text_size` (larger text for reading at a distance).
    pub text_scale: f32,
    /// Font of panel text, as `UiFontConfig::font`; empty keeps `UiFontConfig`.
    pub font: String,
    /// Nine-slice images under panels and under widget fills (empty image: plain colour).
    pub panel_image: UiSkin,
    pub widget_image: UiSkin,
}

impl Default for UiTheme {
    fn default() -> Self {
        let p = UiPanel::default();
        Self {
            background: p.background,
            text: p.text_color,
            widget: p.widget,
            hover: p.hover,
            accent: p.accent,
            focus: p.accent,
            focus_width: 0.12,
            radius: 0.0,
            text_scale: 1.0,
            font: String::new(),
            panel_image: UiSkin::default(),
            widget_image: UiSkin::default(),
        }
    }
}

impl UiTheme {
    /// `theme` (or the default look) in the high-contrast colours of the player's options
    /// (decision 0688). Only colours change: sizes, fonts and images stay, so every layout and
    /// every click lands where it did and no hash moves.
    pub fn high_contrast(theme: Option<&UiTheme>) -> UiTheme {
        let h = &engine_core::access::HIGH_CONTRAST;
        UiTheme {
            background: h.background,
            text: h.text,
            widget: h.widget,
            hover: h.hover,
            accent: h.accent,
            focus: h.focus,
            focus_width: h.focus_width,
            // Plain fills: an image under a widget would hide the contrast.
            panel_image: UiSkin::default(),
            widget_image: UiSkin::default(),
            ..theme.cloned().unwrap_or_default()
        }
    }
}

/// A nine-slice image of a [`UiTheme`] (decision 0533): its four corners keep their size, its
/// edges stretch along and its middle both ways. Colour images are tinted by the fill colour.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiSkin {
    /// An image file relative to the scene, or `builtin:<name>`; empty for none.
    pub image: String,
    /// Width of the corners in the image, as a share of its width and height (below 0.5).
    pub border: f32,
    /// Width of the corners as drawn, as a share of the text size.
    pub thickness: f32,
}

#[cfg(test)]
mod tests {
    use super::UiWidget;
    use engine_core::spatial::Color;

    /// The generated reference docs list the widget types through the doc comment of
    /// `UiContent::items` (decision 0524). A new widget fails this match until it is named.
    #[test]
    fn the_items_doc_names_every_widget() {
        let name = |w: &UiWidget| match w {
            UiWidget::Label { .. } => "Label",
            UiWidget::Button { .. } => "Button",
            UiWidget::Toggle { .. } => "Toggle",
            UiWidget::Slider { .. } => "Slider",
            UiWidget::Progress { .. } => "Progress",
            UiWidget::List { .. } => "List",
            UiWidget::Slots { .. } => "Slots",
            UiWidget::TextField { .. } => "TextField",
            UiWidget::Spacer => "Spacer",
            UiWidget::Row { .. } => "Row",
            UiWidget::Column { .. } => "Column",
            UiWidget::Grid { .. } => "Grid",
            UiWidget::Scroll { .. } => "Scroll",
            UiWidget::Tabs { .. } => "Tabs",
            UiWidget::Dropdown { .. } => "Dropdown",
            UiWidget::Radio { .. } => "Radio",
            UiWidget::Image { .. } => "Image",
            UiWidget::Icon { .. } => "Icon",
        };
        let source = include_str!("components.rs");
        let doc = &source[source.find("Each item's `widget`").unwrap()..];
        let doc = &doc[..doc.find("pub items").unwrap()];
        let all = [
            UiWidget::Label {
                text: String::new(),
                size: 0.0,
                align: super::UiAlign::Left,
            },
            UiWidget::Button {
                text: String::new(),
                action: String::new(),
            },
            UiWidget::Toggle {
                text: String::new(),
                on: false,
            },
            UiWidget::Slider {
                text: String::new(),
                min: 0.0,
                max: 1.0,
                value: 0.0,
            },
            UiWidget::Progress {
                text: String::new(),
                value: 0.0,
            },
            UiWidget::List {
                rows: Vec::new(),
                visible: 1,
                scroll: 0.0,
                selected: -1,
            },
            UiWidget::Slots {
                slots: Vec::new(),
                columns: 1,
                selected: -1,
            },
            UiWidget::TextField {
                text: String::new(),
                hint: String::new(),
                max_chars: 0,
                lines: 1,
                caret: 0,
                anchor: 0,
            },
            UiWidget::Spacer,
            UiWidget::Row {
                children: 0,
                gap: 0.0,
                padding: 0.0,
                align: super::UiCross::Stretch,
            },
            UiWidget::Column {
                children: 0,
                gap: 0.0,
                padding: 0.0,
                align: super::UiCross::Stretch,
            },
            UiWidget::Grid {
                children: 0,
                columns: 1,
                gap: 0.0,
                padding: 0.0,
            },
            UiWidget::Scroll {
                children: 0,
                gap: 0.0,
                padding: 0.0,
                scroll: 0.0,
            },
            UiWidget::Tabs {
                tabs: Vec::new(),
                selected: 0,
                children: 0,
            },
            UiWidget::Dropdown {
                options: Vec::new(),
                selected: 0,
                open: false,
            },
            UiWidget::Radio {
                options: Vec::new(),
                selected: 0,
                columns: 1,
            },
            UiWidget::Image {
                image: String::new(),
                color: Color::default(),
            },
            UiWidget::Icon {
                image: String::new(),
                size: 0.0,
                color: Color::default(),
            },
        ];
        for w in &all {
            assert!(doc.contains(&format!("`{}", name(w))), "{} is not named", name(w));
        }
    }
}

/// Ties widgets of this panel to a value, both ways (decision 0529). A binding names the item by
/// its `id` and a source `to`: `state:<key>` (a `GameState` value), `c:<entity>.<Component>.<field>`
/// (a number or switch of a component; `<entity>` is a scene id or a name) or `setting:<key>`
/// (a player setting, widget to setting only). The widget is a `Slider`, `Toggle`, `Progress`
/// or `List` (its selected row). A switch is 0 or 1.
///
/// The first tick takes the source's value into the widget (the widget's own value goes to the
/// source when the source has none). Afterwards a widget the player moved writes to the source,
/// and a source that changed moves the widget; the widget wins when both changed in one tick.
/// `seen` and `live` are the sync's own memory and are saved and hashed with the rest.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiBind {
    pub binds: Vec<UiBinding>,
}

/// One binding of [`UiBind`].
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiBinding {
    /// The item's `id` in this panel's `UiContent`.
    pub item: String,
    /// The source: `state:<key>`, `c:<entity>.<Component>.<field>` or `setting:<key>`.
    pub to: String,
    /// The value both sides last agreed on. Leave at 0.
    pub seen: f32,
    /// True once the first tick has synced it. Leave false.
    pub live: bool,
}
