//! Runtime (not scene) state of world-space UI: the font, a cache of layouts and meshes per
//! panel, what each pointer is doing, and the events produced. None of it is saved or hashed;
//! the scene's components hold everything that matters.

use crate::components::{UiBind, UiContent, UiPanel, UiTheme};
use crate::font::FontData;
use crate::layout::{self, Layout, Mesh, PanelState};
use crate::shown::{self, Shown};
use bevy_ecs::prelude::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerKind {
    /// A ray (a controller laser, a gaze or mouse ray): `pressed` is the trigger.
    Ray,
    /// A fingertip or hand-held point at `origin`: it presses by pushing into the panel.
    Touch,
}

/// One pointing source. Whoever owns the input (an XR module, the mouse, a script, a test)
/// writes these into [`UiPointers`] each tick; panels never depend on where they come from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiPointer {
    /// Stable number per source (left hand 0, right hand 1, ...).
    pub id: u32,
    pub kind: PointerKind,
    /// World position of the ray start or the fingertip.
    pub origin: [f32; 3],
    /// World direction of the ray (need not be normalized; unused by touch).
    pub direction: [f32; 3],
    /// Trigger or click held (rays only).
    pub pressed: bool,
    /// Scroll amount this tick in list rows (positive moves down).
    pub scroll: f32,
}

/// The current pointers. Level state: whatever is here when a tick runs is used.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct UiPointers(pub Vec<UiPointer>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEventKind {
    Click,
    Toggle,
    Slide,
    Select,
    Scroll,
    /// A slot was picked up by a drag that ended on another slot (decision 0536): the event of
    /// the slot it left, `value` its index. The `Drop` event follows it in the same tick.
    Drag,
    /// The dragged slot's contents landed in this slot, `value` its index (the two swapped
    /// when this one held something).
    Drop,
    /// Focus moved onto the item (decision 0526); `value` is its index.
    Focus,
    /// A pointer came onto a `UiButton` node of a world canvas (decision 0534): `panel` is the
    /// canvas, `item` the button's action, `value` its scene id.
    Hover,
    /// The edited text field's text changed this tick (decision 0513); `value` is its length
    /// in characters. The text is in the field.
    Text,
    /// Enter in a one-line text field; `value` is its length in characters.
    Submit,
    /// A dropdown opened (`value` 1) or closed (0) (decision 0532).
    Open,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UiEvent {
    /// Scene id of the panel entity.
    pub panel: u64,
    /// The item's `id`.
    pub item: String,
    pub kind: UiEventKind,
    /// New value (slider value, 1/0 toggle, selected row, scroll row).
    pub value: f32,
    pub pointer: u32,
}

/// Events of the last tick (at most [`MAX_EVENTS`]), replaced every tick.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct UiEvents(pub Vec<UiEvent>);

pub const MAX_EVENTS: usize = 256;

pub(crate) struct Grab {
    pub panel: u64,
    pub item: usize,
}

/// A slot held by a pointer (decision 0536): where it came from and what it holds.
#[derive(Clone)]
pub(crate) struct Drag {
    pub panel: u64,
    pub item: usize,
    pub slot: usize,
    /// What the slot holds (empty: a click only).
    pub name: String,
}

/// A pointer resting on an item: which one and for how many ticks (decision 0537).
pub(crate) struct Rest {
    pub panel: u64,
    pub item: usize,
    pub slot: i32,
    pub ticks: u32,
}

struct Cached {
    /// The panel as the scene has it (compared to see a change) and as drawn under the theme.
    panel: UiPanel,
    drawn: UiPanel,
    content: UiContent,
    layout: Arc<Layout>,
    mesh: Option<(PanelState, Arc<Mesh>)>,
}

#[derive(Resource)]
pub struct UiRuntime {
    pub font: Arc<FontData>,
    pub(crate) states: BTreeMap<u64, PanelState>,
    pub(crate) grabs: BTreeMap<u32, Grab>,
    pub(crate) down: BTreeMap<u32, bool>,
    /// Canvas button clicks of this tick, pressed at the start of the next one.
    pub(crate) taps: Vec<String>,
    /// The canvas button each world pointer was on last tick, by pointer id (decision 0534).
    pub(crate) hovers: BTreeMap<u32, u64>,
    /// Pointer ids `UiRay` entities wrote last tick, taken out again when the entity goes.
    pub(crate) rays: Vec<u32>,
    cache: Mutex<BTreeMap<u64, Cached>>,
    /// What each panel with tokens or a setting-bound widget shows now, by panel id (see
    /// [`UiRuntime::sync_labels`]). Behind a lock because the draw hooks only borrow the world.
    shown: Mutex<BTreeMap<u64, Arc<Shown>>>,
    /// Slots being dragged, by pointer id.
    pub(crate) drags: BTreeMap<u32, Drag>,
    /// How long each pointer has rested on an item, by pointer id.
    pub(crate) rests: BTreeMap<u32, Rest>,
    /// What each panel draws over its items this tick (tooltip, drag ghost).
    pub(crate) overlays: BTreeMap<u64, layout::Overlay>,
    /// The scene's `UiTheme` as last seen (decision 0533); layouts and meshes are made under it.
    theme: Option<UiTheme>,
    /// How far the screen pointer is moved onto the item its press named, from the press to
    /// the release (decision 0888).
    pub(crate) screen_shift: Option<(f32, f32)>,
}

impl UiRuntime {
    pub fn new(font: FontData) -> Self {
        Self {
            font: Arc::new(font),
            states: BTreeMap::new(),
            grabs: BTreeMap::new(),
            down: BTreeMap::new(),
            taps: Vec::new(),
            hovers: BTreeMap::new(),
            rays: Vec::new(),
            cache: Mutex::new(BTreeMap::new()),
            shown: Mutex::new(BTreeMap::new()),
            drags: BTreeMap::new(),
            rests: BTreeMap::new(),
            overlays: BTreeMap::new(),
            theme: None,
            screen_shift: None,
        }
    }

    /// Draws under `theme` from now on (decision 0533); a changed theme drops cached layouts,
    /// because its text scale moves items. Called by the widget tick and at start.
    pub fn set_theme(&mut self, theme: Option<&UiTheme>) {
        if self.theme.as_ref() != theme {
            self.theme = theme.cloned();
            self.cache.get_mut().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }

    /// The theme in use.
    pub fn theme(&self) -> Option<&UiTheme> {
        self.theme.as_ref()
    }

    /// The text size panel `panel` is laid out with: its own, times the theme's text scale.
    pub fn text_size(&self, panel: &UiPanel) -> f32 {
        layout::themed(panel, self.theme.as_ref()).text_size
    }

    /// `panel` as drawn under the theme.
    pub fn drawn(&self, panel: &UiPanel) -> UiPanel {
        layout::themed(panel, self.theme.as_ref())
    }

    /// Uses `font` from now on (asset hot reload, decision 0540); cached layouts are dropped
    /// so every panel is laid out again with it. Panel states, grabs and taps are kept.
    pub fn set_font(&mut self, font: FontData) {
        self.font = Arc::new(font);
        self.cache.get_mut().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn entry<R>(
        &self,
        id: u64,
        panel: &UiPanel,
        content: &UiContent,
        f: impl FnOnce(&mut Cached, &FontData) -> R,
    ) -> R {
        // The panel as drawn: texts with their tokens resolved and setting-bound values
        // (`sync_labels`). A panel with neither is used as it is, with no copy.
        let shown = self
            .shown
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned();
        let laid;
        let content = match shown {
            Some(s) => {
                laid = shown::apply(content, &s);
                &laid
            }
            None => content,
        };
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = cache
            .get(&id)
            .is_none_or(|c| c.panel != *panel || c.content != *content);
        if fresh {
            cache.remove(&id);
        }
        let cached = cache.entry(id).or_insert_with(|| {
            let drawn = layout::themed(panel, self.theme.as_ref());
            Cached {
                panel: panel.clone(),
                layout: Arc::new(layout::compute(&drawn, content, &self.font)),
                drawn,
                content: content.clone(),
                mesh: None,
            }
        });
        f(cached, &self.font)
    }

    /// Works out what every panel shows now: its texts with `{t:..}`, `{state:..}` and the other
    /// tokens resolved, and the value of each widget bound to a player setting. Called by the
    /// widget tick and before every draw or measure, because these differ per machine and per
    /// frame and are never written to the scene (decisions 0528 and 0529). A panel with no token
    /// and no such binding costs one scan of its texts.
    pub fn sync_labels(&self, world: &World) {
        let mut next: BTreeMap<u64, Arc<Shown>> = BTreeMap::new();
        if let Some(mut q) = world.try_query_filtered::<(
            &engine_core::scene::SceneId,
            &UiContent,
            Option<&UiBind>,
        ), Without<engine_core::active::Off>>() {
            let labels = engine_core::tokens::TextLabels::of(world);
            let settings = world.get_resource::<engine_core::tokens::SettingLabels>();
            let old = self.shown.lock().unwrap_or_else(|e| e.into_inner());
            for (id, content, bind) in q.iter(world) {
                if let Some(s) = shown::compute(content, bind, &labels, settings) {
                    // The same drawing keeps its allocation.
                    let s = match old.get(&id.0) {
                        Some(o) if **o == s => Arc::clone(o),
                        _ => Arc::new(s),
                    };
                    next.insert(id.0, s);
                }
            }
        }
        *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }

    /// `content` of panel `id` as it is drawn after the last [`UiRuntime::sync_labels`]: texts
    /// resolved, setting-bound values shown. For tools and tests; the scene's own content is
    /// what `content` holds.
    pub fn drawn_content(&self, id: u64, content: &UiContent) -> UiContent {
        let shown = self
            .shown
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned();
        shown.map_or_else(|| content.clone(), |s| shown::apply(content, &s))
    }

    /// Layout of a panel, rebuilt only when its components changed.
    pub fn layout(&self, id: u64, panel: &UiPanel, content: &UiContent) -> Arc<Layout> {
        self.entry(id, panel, content, |c, _| Arc::clone(&c.layout))
    }

    /// Mesh of a panel, rebuilt only when its components or pointer state changed.
    pub fn quads(&self, id: u64, panel: &UiPanel, content: &UiContent) -> Arc<Mesh> {
        let mut state = self.states.get(&id).copied().unwrap_or_default();
        let overlay = self.overlays.get(&id);
        state.overlay = overlay.map_or(0, layout::Overlay::key);
        let theme = self.theme.as_ref();
        self.entry(id, panel, content, |c, font| {
            if let Some((s, q)) = &c.mesh
                && *s == state
            {
                return Arc::clone(q);
            }
            let mut mesh = layout::mesh(&c.drawn, &c.content, &c.layout, font, state, theme);
            if let Some(o) = overlay {
                mesh.quads.extend(layout::overlay_quads(&c.drawn, font, o));
            }
            let q = Arc::new(mesh);
            c.mesh = Some((state, Arc::clone(&q)));
            q
        })
    }

    /// Forgets panels that no longer exist.
    pub(crate) fn retain(&mut self, live: &std::collections::BTreeSet<u64>) {
        let cache = self.cache.get_mut().unwrap_or_else(|e| e.into_inner());
        cache.retain(|id, _| live.contains(id));
        self.states.retain(|id, _| live.contains(id));
        self.grabs.retain(|_, g| live.contains(&g.panel));
        self.drags.retain(|_, d| live.contains(&d.panel));
        self.rests.retain(|_, r| live.contains(&r.panel));
        self.overlays.retain(|id, _| live.contains(id));
    }

    /// Panels with a cached layout (for tests and the leak check).
    pub fn cached_panels(&self) -> usize {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}
