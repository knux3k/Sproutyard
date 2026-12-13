//! What a pad meets in a game's widget panels (A11Y-2, decision 0688): controls it cannot
//! reach, and explicit focus links that go the wrong way. It walks with the same
//! [`neighbour`](crate::focus) rule the focus tick uses, so what it reports is what a player
//! would find. Nothing here changes the world; the answer is a plain list owned by the caller.

use crate::components::{UiContent, UiFocusLinks, UiFocusTrap, UiNavDir, UiNavigation, UiPanel};
use crate::focus::{Target, first_in, focusable, neighbour};
use crate::layout::{Rect, focus_rect};
use crate::runtime::UiRuntime;
use bevy_ecs::prelude::*;
use engine_core::scene::SceneId;
use std::collections::BTreeSet;

/// A control no pad reaches (code `a11y.pad_unreachable`).
pub const UNREACHABLE: &str = "a11y.pad_unreachable";
/// An explicit focus link that moves against its direction (`a11y.pad_order`).
pub const ORDER: &str = "a11y.pad_order";

/// One problem, in a panel of scene id `panel`.
#[derive(Debug, Clone, PartialEq)]
pub struct PadIssue {
    pub code: &'static str,
    pub panel: u64,
    /// The item's id (or `#index` when it has none); empty for a whole panel.
    pub item: String,
    pub message: String,
}

/// How far (in panel meters) a link may point against its direction before it is a fault:
/// items of one row sit at slightly different heights.
const SLACK: f32 = 0.002;

fn name(content: &UiContent, i: usize) -> String {
    content
        .items
        .get(i)
        .filter(|it| !it.id.is_empty())
        .map_or_else(|| format!("#{i}"), |it| it.id.clone())
}

/// The pad problems of every interactive panel of `world` (screen and world panels, pages
/// switched off too, in scene id order). A panel is walked from the item focus enters it at; a dialog (`UiFocusTrap`)
/// the same, since focus is put there when it opens.
pub fn pad_issues(world: &mut World) -> Vec<PadIssue> {
    let mut found: Vec<(Entity, u64, UiPanel)> = Vec::new();
    if let Some(mut q) = world.try_query_filtered::<(Entity, &SceneId, &UiPanel, &UiContent), ()>() {
        found.extend(
            q.iter(world)
                .filter(|(_, _, p, _)| p.interactive)
                .map(|(e, id, p, _)| (e, id.0, p.clone())),
        );
    }
    found.sort_by_key(|f| f.1);
    let has_nav = world.contains_resource::<UiNavigation>();
    let Some(rt) = world.get_resource::<UiRuntime>() else {
        return Vec::new();
    };
    let targets: Vec<Target> = found
        .into_iter()
        .map(|(entity, id, panel)| Target {
            entity,
            id,
            panel,
            trap: world.get::<UiFocusTrap>(entity).map(|t| t.cancel_action.clone()),
            links: world.get::<UiFocusLinks>(entity).cloned(),
        })
        .collect();
    let mut out = Vec::new();
    for t in &targets {
        let Some(content) = world.get::<UiContent>(t.entity) else {
            continue;
        };
        let lay = rt.layout(t.id, &t.panel, content);
        let items: Vec<usize> = (0..content.items.len())
            .filter(|&i| focusable(t, content, &lay, i))
            .collect();
        if items.is_empty() {
            continue;
        }
        if !has_nav {
            out.push(PadIssue {
                code: UNREACHABLE,
                panel: t.id,
                item: String::new(),
                message: format!(
                    "panel {} has {} controls and the scene has no UiNavigation, so a pad reaches none",
                    t.id,
                    items.len()
                ),
            });
            continue;
        }
        let mut seen: BTreeSet<(u64, i32)> = BTreeSet::new();
        let mut todo = vec![first_in(world, rt, &targets, t.id)];
        while let Some((p, i)) = todo.pop() {
            if i < 0 || !seen.insert((p, i)) {
                continue;
            }
            for dir in [UiNavDir::Up, UiNavDir::Down, UiNavDir::Left, UiNavDir::Right] {
                todo.extend(neighbour(world, rt, &targets, p, i, dir));
            }
        }
        for &i in &items {
            if !seen.contains(&(t.id, i as i32)) {
                let item = name(content, i);
                out.push(PadIssue {
                    code: UNREACHABLE,
                    panel: t.id,
                    message: format!("a pad cannot reach `{item}` in panel {}", t.id),
                    item,
                });
            }
        }
        links_against_direction(t, content, &lay.rects, rt, &mut out);
    }
    out
}

/// Explicit links (`UiFocusLinks`) whose target lies the wrong way: down to an item above,
/// right to an item on the left, and so on.
fn links_against_direction(
    t: &Target,
    content: &UiContent,
    rects: &[Rect],
    rt: &UiRuntime,
    out: &mut Vec<PadIssue>,
) {
    let Some(links) = &t.links else { return };
    let s = rt.text_size(&t.panel);
    let at = |item: &str| -> Option<(usize, (f32, f32))> {
        let i = content
            .items
            .iter()
            .position(|it| !item.is_empty() && it.id == item)?;
        let r = focus_rect(&content.items[i].widget, *rects.get(i)?, s);
        Some((i, (r.x + r.w / 2.0, r.y + r.h / 2.0)))
    };
    for k in &links.links {
        let Some((_, (fx, fy))) = at(&k.item) else {
            continue;
        };
        for (dir, to) in [
            ("down", &k.down),
            ("up", &k.up),
            ("right", &k.right),
            ("left", &k.left),
        ] {
            let Some((_, (x, y))) = at(to) else { continue };
            let wrong = match dir {
                "down" => y < fy - SLACK,
                "up" => y > fy + SLACK,
                "right" => x < fx - SLACK,
                _ => x > fx + SLACK,
            };
            if wrong {
                out.push(PadIssue {
                    code: ORDER,
                    panel: t.id,
                    item: k.item.clone(),
                    message: format!(
                        "in panel {}, {dir} from `{}` goes to `{to}`, which is not {dir}",
                        t.id, k.item
                    ),
                });
            }
        }
    }
}

/// Indexes of the items of a panel that take focus (and pointer presses), for checks of
/// their size.
pub fn controls(t_panel: &UiPanel, content: &UiContent, rt: &UiRuntime, id: u64) -> Vec<usize> {
    let lay = rt.layout(id, t_panel, content);
    let t = Target {
        entity: Entity::PLACEHOLDER,
        id,
        panel: t_panel.clone(),
        trap: None,
        links: None,
    };
    (0..content.items.len())
        .filter(|&i| focusable(&t, content, &lay, i))
        .collect()
}
