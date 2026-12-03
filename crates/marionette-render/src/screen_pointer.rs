//! The window's mouse on screen widget panels (decision 0525): a left press on a panel, the
//! drag while it is held, its release and wheel turns over a panel become the directly set
//! `ui.screen.*` actions of `marionette_core::ui_screen`. Actions are recorded, so a replay or
//! a lockstep peer sees the same presses; the position is a fraction of the node, so the same
//! recording gives the same values in a window of another size.
//!
//! Plain functions over the world that return the actions to set, so the window only queues
//! them and the logic is tested without a window.

use bevy_ecs::world::World;
use marionette_core::ui_screen::{
    POINTER_DOWN, POINTER_NODE, POINTER_SCROLL, POINTER_X, POINTER_Y, pointer_at, pointer_on,
};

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
        Some(vec![
            (POINTER_NODE, node as f32),
            (POINTER_X, u),
            (POINTER_Y, v),
            (POINTER_DOWN, 1.0),
        ])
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

#[cfg(test)]
mod tests {
    use super::*;
    use marionette_core::spatial::Vec2;
    use marionette_core::ui::{Anchor, UiNode};
    use marionette_core::ui_screen::{ScreenDrawHooks, ScreenQuads};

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
}
