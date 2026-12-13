//! Focus and navigation without a mouse (decisions 0526, 0527).
//!
//! With a `UiNavigation` resource, each player slot has one focused widget, kept in the
//! `UiFocus` resource: simulation state, so it is saved, hashed and replayed like widget
//! values. It is moved by named actions (recorded input), by the pointer coming onto an item
//! (slot 0) and by dialogs (`UiFocusTrap`) opening and closing. Runs inside the widget tick,
//! after the pointers, so a press and a pad move in one tick act in a fixed order.
//!
//! Ownership: [`step`] borrows the world and the runtime (taken out of the world by the tick)
//! for one call. The focus resource is copied out, changed and written back once; panel
//! contents are written back only when a value changed. Nothing here outlives the call.

use crate::components::*;
use crate::layout::{Layout, Rect};
use crate::module::{PanelInfo, TickOut};
use crate::runtime::{MAX_EVENTS, UiEvent, UiEventKind, UiRuntime};
use bevy_ecs::prelude::*;
use engine_core::actions::ActionState;

/// Pointer id that focus actions of player `slot` give in `UiEvent::pointer` (the screen
/// pointer is `u32::MAX`; world pointers count up from 0).
pub const fn focus_pointer(slot: u32) -> u32 {
    u32::MAX - 1 - slot
}

/// A panel focus can visit this tick. `trap` and `links` are copied because the world is
/// written to while the list is in use (value changes); both are rare and small.
pub(crate) struct Target {
    pub(crate) entity: Entity,
    pub(crate) id: u64,
    pub(crate) panel: UiPanel,
    pub(crate) trap: Option<String>,
    pub(crate) links: Option<UiFocusLinks>,
}

/// One tick of focus for every player slot. `panels` is every panel pointers could use this
/// tick (world and screen), in any order.
pub(crate) fn step(world: &mut World, rt: &UiRuntime, out: &mut TickOut, panels: &[&PanelInfo], dt: f32) {
    let Some(nav) = world.get_resource::<UiNavigation>().cloned() else {
        return;
    };
    let mut targets: Vec<Target> = panels
        .iter()
        .filter(|p| p.panel.interactive)
        .map(|p| Target {
            entity: p.entity,
            id: p.id,
            panel: p.panel.clone(),
            trap: world
                .get::<UiFocusTrap>(p.entity)
                .map(|t| t.cancel_action.clone()),
            links: world.get::<UiFocusLinks>(p.entity).cloned(),
        })
        .collect();
    targets.sort_by_key(|t| t.id);
    let mut focus = world.get_resource::<UiFocus>().cloned().unwrap_or_default();
    let before = focus.clone();
    focus.players.resize_with(nav.players.len(), UiFocusSlot::default);
    let keys: Vec<Keys> = nav
        .players
        .iter()
        .map(|names| Keys::read(world.get_resource::<ActionState>(), names))
        .collect();
    let dialogs: Vec<u64> = targets
        .iter()
        .filter(|t| t.trap.is_some())
        .map(|t| t.id)
        .collect();

    for (n, (slot, keys)) in focus.players.iter_mut().zip(keys.iter()).enumerate() {
        let pointer = focus_pointer(n as u32);
        let was = (slot.panel, slot.item);

        // Dialogs that closed give focus back (newest first, so the oldest return wins when
        // several close together); dialogs that opened take it.
        for k in (0..slot.returns.len()).rev() {
            let r = slot.returns[k];
            if dialogs.contains(&r.dialog) {
                continue;
            }
            slot.returns.remove(k);
            if slot.panel == r.dialog || slot.panel == 0 {
                (slot.panel, slot.item) = (r.panel, r.item);
            }
        }
        for &d in &dialogs {
            if slot.returns.iter().any(|r| r.dialog == d) {
                continue;
            }
            slot.returns.push(UiFocusReturn {
                dialog: d,
                panel: slot.panel,
                item: slot.item,
            });
            (slot.panel, slot.item) = first_in(world, rt, &targets, d);
        }
        let top = slot.returns.last().map(|r| r.dialog);
        let allowed = |panel: u64| top.is_none_or(|d| d == panel);

        // Focus on something that went away (or outside the open dialog) moves to the first
        // item that can take it.
        if !allowed(slot.panel) || !can_focus(world, rt, &targets, slot.panel, slot.item) {
            (slot.panel, slot.item) = match top {
                Some(d) => first_in(world, rt, &targets, d),
                None => targets
                    .iter()
                    .map(|t| first_in(world, rt, &targets, t.id))
                    .find(|f| f.0 != 0)
                    .unwrap_or((0, -1)),
            };
        }

        // The pointer coming onto an item moves player 0's focus there.
        if n == 0 {
            let hover = targets
                .iter()
                .filter_map(|t| {
                    let i = out.states.get(&t.id)?.hover?;
                    let i = i32::try_from(i).ok()?;
                    can_focus(world, rt, &targets, t.id, i).then_some((t.id, i))
                })
                .next()
                .unwrap_or((0, -1));
            if hover != (slot.hover_panel, slot.hover_item) && hover.0 != 0 && allowed(hover.0) {
                (slot.panel, slot.item) = hover;
            }
            (slot.hover_panel, slot.hover_item) = hover;
        }

        // Directions: one move on the press, repeats while held.
        let dir = keys.dir;
        let mut go = false;
        if dir == UiNavDir::None {
            slot.held = UiNavDir::None;
            slot.held_time = 0.0;
        } else if dir != slot.held {
            slot.held = dir;
            slot.held_time = 0.0;
            go = true;
        } else {
            slot.held_time += dt;
            if slot.held_time >= nav.repeat_delay {
                go = true;
                slot.held_time -= nav.repeat_interval.max(dt);
            }
        }
        if go && slot.panel != 0 {
            let moved = adjust(world, out, &targets, slot, dir, nav.slider_steps, pointer);
            if !moved
                && let Some(to) = neighbour(world, rt, &targets, slot.panel, slot.item, dir)
                && allowed(to.0)
            {
                (slot.panel, slot.item) = to;
            }
        }

        // Tabs: a `Tabs` item holding focus changes page (decision 0532); otherwise the next
        // or previous panel that has something to focus.
        let mut tab = keys.tab;
        if tab != 0
            && slot.panel != 0
            && let Some(bar) = turn_page(world, rt, out, &targets, slot, tab, pointer)
        {
            slot.item = bar;
            tab = 0;
        }
        if tab != 0 && top.is_none() {
            let pages: Vec<(u64, i32)> = targets
                .iter()
                .map(|t| first_in(world, rt, &targets, t.id))
                .filter(|f| f.0 != 0)
                .collect();
            if !pages.is_empty() {
                let at = pages.iter().position(|p| p.0 == slot.panel).unwrap_or(0) as i64;
                let k = (at + tab).rem_euclid(pages.len() as i64) as usize;
                (slot.panel, slot.item) = pages[k];
            }
        }

        if slot.panel != 0 && keys.accept {
            accept(world, out, &targets, slot, pointer);
        }
        if let Some(d) = top
            && keys.cancel
            && let Some(a) = targets.iter().find(|t| t.id == d).and_then(|t| t.trap.as_ref())
            && !a.is_empty()
        {
            out.clicks.push(a.clone());
        }

        if (slot.panel, slot.item) != was && slot.panel != 0 {
            reveal(world, rt, out, &targets, slot.panel, slot.item, pointer);
        }
        if (slot.panel, slot.item) != was
            && slot.panel != 0
            && let Some(item) = item_id(world, &targets, slot.panel, slot.item)
        {
            out.events.push(UiEvent {
                panel: slot.panel,
                item,
                kind: UiEventKind::Focus,
                value: slot.item as f32,
                pointer,
            });
        }
        // Drawn: one ring per panel, the lowest slot's.
        if slot.panel != 0 && slot.item >= 0 {
            let st = out.states.entry(slot.panel).or_default();
            if st.focus.is_none() {
                st.focus = Some(slot.item as usize);
                if keys.accept_held {
                    st.pressed = Some(slot.item as usize);
                }
            }
        }
    }
    out.events.truncate(MAX_EVENTS);
    if focus != before {
        world.insert_resource(focus);
    }
}

/// What one player's navigation actions do this tick, read before the world is written to.
struct Keys {
    dir: UiNavDir,
    accept: bool,
    accept_held: bool,
    cancel: bool,
    /// 1 next tab, -1 previous, 0 neither.
    tab: i64,
}

impl Keys {
    fn read(actions: Option<&ActionState>, names: &UiNavActions) -> Self {
        let pressed = |a: &str| !a.is_empty() && actions.is_some_and(|s| s.pressed(a));
        let just = |a: &str| !a.is_empty() && actions.is_some_and(|s| s.just_pressed(a));
        // The first held direction in this order wins when several are held.
        let dir = [
            (UiNavDir::Up, &names.up),
            (UiNavDir::Down, &names.down),
            (UiNavDir::Left, &names.left),
            (UiNavDir::Right, &names.right),
        ]
        .into_iter()
        .find(|(_, a)| pressed(a))
        .map_or(UiNavDir::None, |(d, _)| d);
        Self {
            dir,
            accept: just(&names.accept),
            accept_held: pressed(&names.accept),
            cancel: just(&names.cancel),
            tab: if just(&names.next_tab) {
                1
            } else if just(&names.prev_tab) {
                -1
            } else {
                0
            },
        }
    }
}

fn target(targets: &[Target], panel: u64) -> Option<&Target> {
    targets.iter().find(|t| t.id == panel)
}

/// Widgets that take focus: buttons, toggles, sliders, lists, text fields, tab bars, dropdowns
/// and radio groups that are laid out inside the panel's bottom padding (decision 0532: also
/// those a `Scroll` has moved out of view, which focus scrolls back in).
pub(crate) fn focusable(_t: &Target, content: &UiContent, lay: &Layout, i: usize) -> bool {
    let Some(item) = content.items.get(i) else {
        return false;
    };
    matches!(
        item.widget,
        UiWidget::Button { .. }
            | UiWidget::Toggle { .. }
            | UiWidget::Slider { .. }
            | UiWidget::List { .. }
            | UiWidget::TextField { .. }
            | UiWidget::Tabs { .. }
            | UiWidget::Dropdown { .. }
            | UiWidget::Radio { .. }
    ) && lay.live.get(i).copied().unwrap_or(false)
}

fn can_focus(world: &World, rt: &UiRuntime, targets: &[Target], panel: u64, item: i32) -> bool {
    let (Some(t), Ok(i)) = (target(targets, panel), usize::try_from(item)) else {
        return false;
    };
    let Some(content) = world.get::<UiContent>(t.entity) else {
        return false;
    };
    let lay = rt.layout(t.id, &t.panel, content);
    focusable(t, content, &lay, i)
}

/// The item focus takes when it enters `panel`: `UiFocusLinks::first`, else the first
/// focusable item; `(0, -1)` when it has none.
pub(crate) fn first_in(world: &World, rt: &UiRuntime, targets: &[Target], panel: u64) -> (u64, i32) {
    let Some(t) = target(targets, panel) else {
        return (0, -1);
    };
    let Some(content) = world.get::<UiContent>(t.entity) else {
        return (0, -1);
    };
    let lay = rt.layout(t.id, &t.panel, content);
    let named = t
        .links
        .as_ref()
        .filter(|l| !l.first.is_empty())
        .and_then(|l| content.items.iter().position(|it| it.id == l.first))
        .filter(|&i| focusable(t, content, &lay, i));
    named
        .or_else(|| (0..content.items.len()).find(|&i| focusable(t, content, &lay, i)))
        .map_or((0, -1), |i| (panel, i as i32))
}

fn item_id(world: &World, targets: &[Target], panel: u64, item: i32) -> Option<String> {
    let t = target(targets, panel)?;
    let content = world.get::<UiContent>(t.entity)?;
    Some(content.items.get(usize::try_from(item).ok()?)?.id.clone())
}

fn centre(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// Where `dir` goes from `item` of `panel`: the panel's explicit link if it names a focusable
/// item (same panel first, then others by scene id), else the nearest focusable item of the
/// same panel in that direction, weighing sideways distance twice.
pub(crate) fn neighbour(
    world: &World,
    rt: &UiRuntime,
    targets: &[Target],
    panel: u64,
    item: i32,
    dir: UiNavDir,
) -> Option<(u64, i32)> {
    let t = target(targets, panel)?;
    let content = world.get::<UiContent>(t.entity)?;
    let from = usize::try_from(item).ok()?;
    let from_id = &content.items.get(from)?.id;
    let link = t
        .links
        .as_ref()
        .and_then(|l| l.links.iter().find(|k| !from_id.is_empty() && k.item == *from_id))
        .map(|k| match dir {
            UiNavDir::Up => k.up.as_str(),
            UiNavDir::Down => k.down.as_str(),
            UiNavDir::Left => k.left.as_str(),
            UiNavDir::Right => k.right.as_str(),
            UiNavDir::None => "",
        })
        .filter(|name| !name.is_empty());
    if let Some(name) = link {
        let order = std::iter::once(t).chain(targets.iter().filter(|o| o.id != panel));
        for o in order {
            let Some(c) = world.get::<UiContent>(o.entity) else {
                continue;
            };
            if let Some(i) = c.items.iter().position(|it| it.id == name)
                && can_focus(world, rt, targets, o.id, i as i32)
            {
                return Some((o.id, i as i32));
            }
        }
    }
    let lay = rt.layout(t.id, &t.panel, content);
    let (dx, dy) = match dir {
        UiNavDir::Up => (0.0, -1.0),
        UiNavDir::Down => (0.0, 1.0),
        UiNavDir::Left => (-1.0, 0.0),
        UiNavDir::Right => (1.0, 0.0),
        UiNavDir::None => return None,
    };
    // A tab bar is reached and left from its bar, not from its pages below (decision 0532).
    let s = rt.text_size(&t.panel);
    let spot = |i: usize| crate::layout::focus_rect(&content.items[i].widget, lay.rects[i], s);
    let (cx, cy) = centre(spot(from));
    let mut best: Option<(f32, usize)> = None;
    for i in 0..content.items.len() {
        if i == from || !focusable(t, content, &lay, i) {
            continue;
        }
        let (x, y) = centre(spot(i));
        let (ex, ey) = (x - cx, y - cy);
        let along = ex * dx + ey * dy;
        if along <= 1e-4 {
            continue;
        }
        let score = along + 2.0 * (ex * dy - ey * dx).abs();
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, i));
        }
    }
    best.map(|(_, i)| (panel, i as i32))
}

/// A direction used inside the focused widget: left and right move a slider, up and down move
/// a list's selection. False when the widget does not use it (focus moves instead).
fn adjust(
    world: &mut World,
    out: &mut TickOut,
    targets: &[Target],
    slot: &UiFocusSlot,
    dir: UiNavDir,
    steps: u32,
    pointer: u32,
) -> bool {
    let (Some(t), Ok(i)) = (target(targets, slot.panel), usize::try_from(slot.item)) else {
        return false;
    };
    let Some(mut content) = world.get::<UiContent>(t.entity).cloned() else {
        return false;
    };
    let Some(item) = content.items.get_mut(i) else {
        return false;
    };
    let mut events: Vec<(UiEventKind, f32)> = Vec::new();
    match (&mut item.widget, dir) {
        (UiWidget::Slider { min, max, value, .. }, UiNavDir::Left | UiNavDir::Right) => {
            let (lo, hi) = (min.min(*max), min.max(*max));
            let step = (*max - *min) / steps.max(1) as f32;
            let v = if dir == UiNavDir::Right {
                *value + step
            } else {
                *value - step
            }
            .clamp(lo, hi);
            if v != *value {
                *value = v;
                events.push((UiEventKind::Slide, v));
            }
        }
        (
            UiWidget::List {
                rows,
                visible,
                scroll,
                selected,
            },
            UiNavDir::Up | UiNavDir::Down,
        ) => {
            let n = rows.len() as i32;
            let next = match dir {
                UiNavDir::Down if *selected + 1 < n => (*selected + 1).max(0),
                UiNavDir::Up if *selected > 0 => *selected - 1,
                _ => return false,
            };
            *selected = next;
            events.push((UiEventKind::Select, next as f32));
            let vis = (*visible).max(1) as f32;
            let s = next as f32;
            let keep = if s < *scroll {
                s
            } else if s >= *scroll + vis {
                s - vis + 1.0
            } else {
                *scroll
            };
            if keep != *scroll {
                *scroll = keep;
                events.push((UiEventKind::Scroll, keep));
            }
        }
        // An open dropdown keeps up and down for its choice, even at the ends (decision 0532).
        (
            UiWidget::Dropdown {
                options,
                selected,
                open: true,
            },
            UiNavDir::Up | UiNavDir::Down,
        ) => {
            let n = options.len() as i32;
            let next = if dir == UiNavDir::Down {
                (*selected + 1).min(n - 1)
            } else {
                (*selected - 1).max(0)
            };
            if next != *selected && n > 0 {
                *selected = next;
                events.push((UiEventKind::Select, next as f32));
            }
        }
        // A radio group moves its choice along its rows (one column: up and down) or across
        // them (left and right); at an end focus moves on.
        (
            UiWidget::Radio {
                options,
                selected,
                columns,
            },
            _,
        ) => {
            let across = (*columns).max(1) as i32;
            let step = match dir {
                UiNavDir::Left if across > 1 => -1,
                UiNavDir::Right if across > 1 => 1,
                UiNavDir::Up if across == 1 => -1,
                UiNavDir::Down if across == 1 => 1,
                _ => return false,
            };
            let next = *selected + step;
            if next < 0 || next >= options.len() as i32 {
                return false;
            }
            *selected = next;
            events.push((UiEventKind::Select, next as f32));
        }
        // A focused tab bar: left and right change the page.
        (UiWidget::Tabs { tabs, selected, .. }, UiNavDir::Left | UiNavDir::Right) => {
            let next = *selected + if dir == UiNavDir::Right { 1 } else { -1 };
            if next < 0 || next >= tabs.len() as i32 {
                return false;
            }
            *selected = next;
            events.push((UiEventKind::Select, next as f32));
        }
        _ => return false,
    }
    let id = item.id.clone();
    for (kind, value) in events {
        out.events.push(UiEvent {
            panel: t.id,
            item: id.clone(),
            kind,
            value,
            pointer,
        });
    }
    if let Some(mut c) = world.get_mut::<UiContent>(t.entity) {
        *c = content;
    }
    true
}

/// Accept on the focused widget: a button clicks (its event and action), a toggle flips, a
/// list selects its row (the first visible one when none is selected).
fn accept(world: &mut World, out: &mut TickOut, targets: &[Target], slot: &UiFocusSlot, pointer: u32) {
    let (Some(t), Ok(i)) = (target(targets, slot.panel), usize::try_from(slot.item)) else {
        return;
    };
    let Some(mut content) = world.get::<UiContent>(t.entity).cloned() else {
        return;
    };
    let Some(item) = content.items.get_mut(i) else {
        return;
    };
    let (kind, value, write) = match &mut item.widget {
        UiWidget::Button { action, .. } => {
            if !action.is_empty() {
                out.clicks.push(action.clone());
            }
            (UiEventKind::Click, 1.0, false)
        }
        UiWidget::Toggle { on, .. } => {
            *on = !*on;
            (UiEventKind::Toggle, f32::from(u8::from(*on)), true)
        }
        UiWidget::Dropdown { open, .. } => {
            *open = !*open;
            (UiEventKind::Open, f32::from(u8::from(*open)), true)
        }
        UiWidget::List {
            rows,
            scroll,
            selected,
            ..
        } => {
            if rows.is_empty() {
                return;
            }
            let write = *selected < 0;
            if write {
                *selected = (scroll.max(0.0) as i32).min(rows.len() as i32 - 1);
            }
            (UiEventKind::Select, *selected as f32, write)
        }
        _ => return,
    };
    out.events.push(UiEvent {
        panel: t.id,
        item: item.id.clone(),
        kind,
        value,
        pointer,
    });
    if write && let Some(mut c) = world.get_mut::<UiContent>(t.entity) {
        *c = content;
    }
}

/// Next or previous tab on the `Tabs` item that is focused or holds the focused item (decision
/// 0532). Returns the bar's index (focus goes to it, as the page it was on is hidden), or
/// `None` when no `Tabs` holds focus or it has no page that way.
fn turn_page(
    world: &mut World,
    rt: &UiRuntime,
    out: &mut TickOut,
    targets: &[Target],
    slot: &UiFocusSlot,
    tab: i64,
    pointer: u32,
) -> Option<i32> {
    let t = target(targets, slot.panel)?;
    let mut content = world.get::<UiContent>(t.entity)?.clone();
    let lay = rt.layout(t.id, &t.panel, &content);
    let mut at = usize::try_from(slot.item).ok();
    while let Some(i) = at {
        if matches!(content.items.get(i)?.widget, UiWidget::Tabs { .. }) {
            break;
        }
        at = lay.tree.parent.get(i).copied().flatten();
    }
    let bar = at?;
    let item = content.items.get_mut(bar)?;
    let UiWidget::Tabs { tabs, selected, .. } = &mut item.widget else {
        return None;
    };
    let next = i64::from(*selected) + tab;
    if next < 0 || next >= tabs.len() as i64 {
        return None;
    }
    *selected = next as i32;
    out.events.push(UiEvent {
        panel: t.id,
        item: item.id.clone(),
        kind: UiEventKind::Select,
        value: next as f32,
        pointer,
    });
    if let Some(mut c) = world.get_mut::<UiContent>(t.entity) {
        *c = content;
    }
    Some(bar as i32)
}

/// Scrolls every `Scroll` around item `item` of `panel` so the item is in view (decision 0532):
/// focus moving onto a child that is cut off brings it in.
fn reveal(
    world: &mut World,
    rt: &UiRuntime,
    out: &mut TickOut,
    targets: &[Target],
    panel: u64,
    item: i32,
    pointer: u32,
) {
    let (Some(t), Ok(i)) = (target(targets, panel), usize::try_from(item)) else {
        return;
    };
    let Some(content) = world.get::<UiContent>(t.entity) else {
        return;
    };
    let lay = rt.layout(t.id, &t.panel, content);
    let Some(r) = lay.rects.get(i).copied() else {
        return;
    };
    let mut changed: Option<UiContent> = None;
    let mut at = lay.tree.parent.get(i).copied().flatten();
    while let Some(k) = at {
        if let UiWidget::Scroll { scroll, .. } = content.items[k].widget {
            let v = lay.rects[k];
            let max = (lay.content[k] - v.h).max(0.0);
            let shift = scroll.clamp(0.0, max);
            // How far the item sits outside the view, up (negative) or down.
            let off = if r.y < v.y {
                r.y - v.y
            } else if r.y + r.h > v.y + v.h {
                (r.y + r.h - (v.y + v.h)).min(r.y - v.y)
            } else {
                0.0
            };
            let next = (shift + off).clamp(0.0, max);
            if next != scroll {
                let c = changed.get_or_insert_with(|| content.clone());
                if let UiWidget::Scroll { scroll: s, .. } = &mut c.items[k].widget {
                    *s = next;
                }
                out.events.push(UiEvent {
                    panel: t.id,
                    item: content.items[k].id.clone(),
                    kind: UiEventKind::Scroll,
                    value: next,
                    pointer,
                });
            }
            // Only the innermost scroll moves this tick; an outer one follows on the next.
            break;
        }
        at = lay.tree.parent.get(k).copied().flatten();
    }
    if let Some(c) = changed
        && let Some(mut slot) = world.get_mut::<UiContent>(t.entity)
    {
        *slot = c;
    }
}
