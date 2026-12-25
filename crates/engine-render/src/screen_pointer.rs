//! The window's mouse on screen widget panels (decision 0525): a left press on a panel, the
//! drag while it is held, its release and wheel turns over a panel become the directly set
//! `ui.screen.*` actions of `engine_core::ui_screen`. Actions are recorded, so a replay or
//! a lockstep peer sees the same presses; the position is a fraction of the node, so the same
//! recording gives the same values in a window of another size.
//!
//! Plain functions over the world that return the actions to set, so the window only queues
//! them and the logic is tested without a window.
//!
//! [`PointerFeed`] adds the pointer itself (decision 0512): the `pointer.*` and `window.aspect`
//! actions of `engine_core::pointer`, the hovered `UiButton`, and hover over screen panels
//! through the same `ui.screen.*` actions with no press held. Only changed values are sent.

use bevy_ecs::world::World;
use engine_core::pointer::{self, POINTER_HOVER, POINTER_INSIDE, window_actions};
use engine_core::ui_screen::{
    POINTER_DOWN, POINTER_ITEM, POINTER_NODE, POINTER_SCROLL, POINTER_X, POINTER_Y, ScreenItemAt, item_at,
    pointer_at, pointer_on,
};
use std::collections::BTreeMap;

/// Actions to set at one tick: name and value.
pub type Actions = Vec<(&'static str, f32)>;

/// The panel the left button went down on, while it is held.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ScreenPress {
    pub node: Option<u64>,
}

impl ScreenPress {
    /// A left press at (`x`, `y`) on a `w` x `h` window. `button` is the layer and scene id of
    /// the top-most `UiButton` there, if any: a panel above it takes the press instead. Returns
    /// the actions to set, or None when no panel took it (the button may).
    pub fn press(
        &mut self,
        world: &World,
        (x, y, w, h): (f32, f32, f32, f32),
        button: Option<(i32, u64)>,
    ) -> Option<Actions> {
        let (node, u, v, layer) = pointer_at(world, x, y, w, h)?;
        if button.is_some_and(|b| b > (layer, node)) {
            return None;
        }
        self.node = Some(node);
        let mut out = vec![
            (POINTER_NODE, node as f32),
            (POINTER_X, u),
            (POINTER_Y, v),
            (POINTER_DOWN, 1.0),
        ];
        // The item it hit, so a replay presses the same one (decision 0888); 0 for none, so
        // an earlier press's item does not carry over.
        if world.contains_resource::<ScreenItemAt>() {
            let item = item_at(world, node, u, v).map_or(0.0, |i| (i + 1) as f32);
            out.insert(3, (POINTER_ITEM, item));
        }
        Some(out)
    }

    /// The cursor moved while the button is held: the new place on the pressed node.
    pub fn moved(&self, world: &World, (x, y, w, h): (f32, f32, f32, f32)) -> Actions {
        let Some(node) = self.node else {
            return Vec::new();
        };
        match pointer_on(world, node, x, y, w, h) {
            Some((u, v)) => vec![(POINTER_X, u), (POINTER_Y, v)],
            None => Vec::new(),
        }
    }

    /// The button went up (or the window lost focus while it was held).
    pub fn release(&mut self) -> Actions {
        match self.node.take() {
            Some(_) => vec![(POINTER_DOWN, 0.0)],
            None => Vec::new(),
        }
    }

    /// Wheel `notches` (up positive) at (`x`, `y`): the actions for this tick and those that
    /// end the scroll on the next. Empty when no panel is there or a press is held elsewhere.
    pub fn wheel(
        &self,
        world: &World,
        (x, y, w, h): (f32, f32, f32, f32),
        notches: f32,
    ) -> (Actions, Actions) {
        if notches == 0.0 {
            return (Vec::new(), Vec::new());
        }
        let Some((node, u, v, _)) = pointer_at(world, x, y, w, h) else {
            return (Vec::new(), Vec::new());
        };
        if self.node.is_some_and(|n| n != node) {
            return (Vec::new(), Vec::new());
        }
        (
            vec![
                (POINTER_NODE, node as f32),
                (POINTER_X, u),
                (POINTER_Y, v),
                // Wheel up shows earlier rows.
                (POINTER_SCROLL, -notches),
            ],
            vec![(POINTER_SCROLL, 0.0)],
        )
    }
}

/// The pointer values last sent, so the window sends only changes (decision 0512).
#[derive(Debug, Clone, PartialEq)]
pub struct PointerFeed {
    sent: BTreeMap<&'static str, f32>,
}

impl Default for PointerFeed {
    /// Starts from what the simulation reads before any action is set (`pointer::read`). A
    /// directly set action whose first value is 0 is not recorded (the recording holds changes
    /// from 0), so a replay would lack it; sending only changes from these values keeps the
    /// replay's actions equal to the run's. Scenes without screen panels never get a
    /// `ui.screen.*` action from hovering.
    fn default() -> Self {
        Self {
            sent: BTreeMap::from([
                (POINTER_NODE, 0.0),
                (POINTER_HOVER, 0.0),
                (POINTER_INSIDE, 0.0),
                (pointer::POINTER_X, 0.5),
                (pointer::POINTER_Y, 0.5),
                (pointer::WINDOW_ASPECT, pointer::DEFAULT_ASPECT),
            ]),
        }
    }
}

impl PointerFeed {
    /// Remembers actions the window sent by another path (presses, drags, wheel turns).
    pub fn note(&mut self, actions: &[(&'static str, f32)]) {
        for (name, value) in actions {
            self.sent.insert(name, *value);
        }
    }

    /// The pointer actions for cursor (`x`, `y`) on a `w` x `h` window that changed since they
    /// were last sent. `button` is the layer and scene id of the top-most `UiButton` under the
    /// cursor; a screen panel above it takes the hover. While a press is held on a panel, its
    /// own actions move the pointer there and no hover is sent.
    pub fn frame(
        &mut self,
        world: &World,
        press: &ScreenPress,
        (x, y, w, h): (f32, f32, f32, f32),
        inside: bool,
        button: Option<(i32, u64)>,
    ) -> Actions {
        let mut want = window_actions(x, y, w, h, inside);
        let panel = if inside {
            pointer_at(world, x, y, w, h)
                .filter(|&(node, _, _, layer)| button.is_none_or(|b| b < (layer, node)))
        } else {
            None
        };
        let hover = match (panel, button) {
            (None, Some((_, id))) if inside => id as f32,
            _ => 0.0,
        };
        want.push((POINTER_HOVER, hover));
        if press.node.is_none() {
            match panel {
                Some((node, u, v, _)) => {
                    want.extend([(POINTER_NODE, node as f32), (POINTER_X, u), (POINTER_Y, v)])
                }
                None => want.push((POINTER_NODE, 0.0)),
            }
        }
        want.retain(|(name, value)| self.sent.get(name) != Some(value));
        self.note(&want);
        want
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::spatial::Vec2;
    use engine_core::ui::{Anchor, UiNode};
    use engine_core::ui_screen::{ScreenDrawHooks, ScreenQuads};

    fn panel(_: &World, _: bool, out: &mut Vec<ScreenQuads>) {
        out.push(ScreenQuads {
            entity: 9,
            node: UiNode {
                anchor: Anchor::TopLeft,
                offset: Vec2 { x: 0.0, y: 0.0 },
                size: Vec2 { x: 100.0, y: 100.0 },
                layer: 1,
            },
            clip: None,
            rotate: None,
            image: String::new(),
            units: Vec2 { x: 1.0, y: 1.0 },
            quads: Vec::new(),
            pointer: true,
        });
    }

    #[test]
    fn a_press_drag_and_release_become_screen_actions() {
        let mut world = World::new();
        ScreenDrawHooks::add(&mut world, panel);
        let mut press = ScreenPress::default();
        let win = |x, y| (x, y, 800.0, 600.0);
        // A button on a higher layer keeps the press.
        assert_eq!(press.press(&world, win(50.0, 50.0), Some((2, 1))), None);
        let got = press.press(&world, win(50.0, 25.0), Some((1, 3))).unwrap();
        assert_eq!(
            got,
            vec![
                (POINTER_NODE, 9.0),
                (POINTER_X, 0.5),
                (POINTER_Y, 0.25),
                (POINTER_DOWN, 1.0)
            ]
        );
        // Dragged off the node: the fractions go past 1.
        assert_eq!(
            press.moved(&world, win(150.0, 50.0)),
            vec![(POINTER_X, 1.5), (POINTER_Y, 0.5)]
        );
        assert_eq!(press.release(), vec![(POINTER_DOWN, 0.0)]);
        assert!(press.release().is_empty());
        assert!(press.moved(&world, win(10.0, 10.0)).is_empty());
        let (now, next) = press.wheel(&world, win(10.0, 10.0), 1.0);
        assert_eq!(now[3], (POINTER_SCROLL, -1.0));
        assert_eq!(next, vec![(POINTER_SCROLL, 0.0)]);
        assert!(press.wheel(&world, win(500.0, 500.0), 1.0).0.is_empty());
    }

    #[test]
    fn the_feed_sends_changes_and_hover_over_panels_and_buttons() {
        use engine_core::pointer::WINDOW_ASPECT;
        let mut world = World::new();
        let mut feed = PointerFeed::default();
        let press = ScreenPress::default();
        let win = |x, y| (x, y, 800.0, 400.0);
        // No panels: no `ui.screen.*` action at all.
        let first = feed.frame(&world, &press, win(400.0, 100.0), true, None);
        // The centre and no hover are what the simulation reads before any action: not sent.
        assert_eq!(
            first,
            vec![(WINDOW_ASPECT, 2.0), ("pointer.y", 0.25), (POINTER_INSIDE, 1.0)]
        );
        // Nothing moved: nothing sent.
        assert!(
            feed.frame(&world, &press, win(400.0, 100.0), true, None)
                .is_empty()
        );
        // Over a button.
        assert_eq!(
            feed.frame(&world, &press, win(400.0, 100.0), true, Some((0, 4))),
            vec![(POINTER_HOVER, 4.0)]
        );
        // Over a panel on a higher layer than the button: the panel hovers, the button not.
        ScreenDrawHooks::add(&mut world, panel);
        let got = feed.frame(&world, &press, win(50.0, 25.0), true, Some((0, 4)));
        assert!(got.contains(&(POINTER_HOVER, 0.0)));
        assert!(got.contains(&(POINTER_NODE, 9.0)) && got.contains(&(POINTER_Y, 0.25)));
        // Leaving the window: inside goes to 0 and the hover ends; the position stays.
        let got = feed.frame(&world, &press, win(50.0, 25.0), false, None);
        assert_eq!(got, vec![(POINTER_INSIDE, 0.0), (POINTER_NODE, 0.0)]);
    }
}
