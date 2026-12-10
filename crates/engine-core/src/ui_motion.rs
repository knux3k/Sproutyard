//! Motion for screen UI (decision 0531): show and hide transitions and nodes that
//! follow a world entity.
//!
//! - [`UiTransition`] on a screen node or panel: `shown` says where it is going, the fade,
//!   slide and scale it plays on the way follow from one progress number between 0 (hidden)
//!   and 1 (shown). The progress is a pure function of the tick the last flip happened at
//!   ([`crate::tween::ease`], so the easing names are the tweens' own), so nothing accumulates
//!   and a restored world continues exactly. It counts every tick, paused or not, so a pause
//!   menu can fade in while the game stands still.
//! - [`UiFollow`]: the node's centre is put over a world entity when the frame is drawn, so it
//!   follows interpolated motion and a moving camera without a tick of lag. Where it lands is
//!   a drawing detail, not state: it is not in the state hash and clicks do not use it (a
//!   followed node is a HUD mark, not a button).
//!
//! A scene without either component runs one empty query per tick and draws what it did.

use crate::active::Inactive;
use crate::builtin::{SceneRef, SimClock};
use crate::scene::SceneId;
use crate::spatial::{Vec2, Vec3};
use crate::tween::{Easing, ease};
use crate::ui::UiNode;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// A show and hide transition for a screen node or widget panel (decision 0531).
///
/// Set `shown` (a script, an operation, a button's handler); the system notices the change
/// within the tick, remembers where the animation was and turns round from there, so a
/// transition cut short does not jump. While fully hidden and `inactive_when_hidden` is set,
/// the entity carries `Inactive`, so nothing draws it, clicks it or focuses it; it is taken
/// off again the tick `shown` goes true.
///
/// Per progress `p` (0 hidden, 1 shown): `fade` multiplies the alpha by `p`; the node is moved
/// by `slide * (1 - p)` screen pixels; its size is `lerp(scale, 1, p)` times larger, around its
/// centre (`scale` 1 does nothing).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiTransition {
    /// Where it is going.
    pub shown: bool,
    /// Fade alpha with the progress.
    pub fade: bool,
    /// Offset in layout pixels while hidden (+x right, +y down); 0, 0 for none.
    pub slide: Vec2,
    /// Size factor while hidden; 1 for none.
    pub scale: f32,
    /// Length of a full show or hide in ticks; 0 switches at once.
    pub ticks: u32,
    pub easing: Easing,
    /// Put `Inactive` on the entity while it is fully hidden.
    pub inactive_when_hidden: bool,
    /// State, written by the system: the direction the animation runs in now. Author it equal
    /// to `shown` to start there; differing starts the animation at tick 0.
    pub heading: bool,
    /// State: the tick of the last turn, and the progress it turned from.
    pub since: u64,
    pub from: f32,
}

impl Default for UiTransition {
    fn default() -> Self {
        Self {
            shown: true,
            fade: true,
            slide: Vec2 { x: 0.0, y: 0.0 },
            scale: 1.0,
            ticks: 12,
            easing: Easing::CubicOut,
            inactive_when_hidden: true,
            heading: true,
            since: 0,
            from: 1.0,
        }
    }
}

/// What a transition does to a node at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiMotion {
    /// Multiplies every colour's alpha (1 when `fade` is off).
    pub alpha: f32,
    /// Pixels to move the node by.
    pub dx: f32,
    pub dy: f32,
    /// Factor on the node's size, around its centre.
    pub scale: f32,
}

impl UiMotion {
    /// Not moving or fading.
    pub const NONE: UiMotion = UiMotion {
        alpha: 1.0,
        dx: 0.0,
        dy: 0.0,
        scale: 1.0,
    };

    /// `node` moved and scaled (decision 0531): the same centre when only scaled, then moved.
    pub fn node(&self, node: &UiNode) -> UiNode {
        let (fx, fy) = node.anchor.fraction();
        let size = Vec2 {
            x: node.size.x * self.scale,
            y: node.size.y * self.scale,
        };
        UiNode {
            offset: Vec2 {
                x: node.offset.x + (0.5 - fx) * (node.size.x - size.x) + self.dx,
                y: node.offset.y + (0.5 - fy) * (node.size.y - size.y) + self.dy,
            },
            size,
            ..*node
        }
    }

    /// `rgba` with its alpha faded.
    pub fn color(&self, rgba: [f32; 4]) -> [f32; 4] {
        [rgba[0], rgba[1], rgba[2], rgba[3] * self.alpha]
    }

    /// True when nothing of the node is left to draw.
    pub fn gone(&self) -> bool {
        self.alpha <= 0.0 || self.scale <= 0.0
    }
}

impl UiTransition {
    /// The progress at `tick`: 0 hidden, 1 shown; back and elastic easings overshoot.
    pub fn progress(&self, tick: u64) -> f32 {
        let to = if self.heading { 1.0 } else { 0.0 };
        if self.ticks == 0 {
            return to;
        }
        let t = tick.saturating_sub(self.since) as f32 / self.ticks as f32;
        self.from + (to - self.from) * ease(self.easing, t)
    }

    /// True once a hide has finished (nothing is drawn any more).
    pub fn hidden(&self, tick: u64) -> bool {
        !self.heading && (self.ticks == 0 || tick >= self.since.saturating_add(u64::from(self.ticks)))
    }

    /// What the transition does at `tick`.
    pub fn motion(&self, tick: u64) -> UiMotion {
        let p = self.progress(tick);
        let k = 1.0 - p;
        UiMotion {
            alpha: if self.fade { p.clamp(0.0, 1.0) } else { 1.0 },
            dx: self.slide.x * k,
            dy: self.slide.y * k,
            scale: (1.0 + (self.scale - 1.0) * k).max(0.0),
        }
    }

    /// Turns the animation toward `shown` at `tick` when it is not going there yet.
    pub fn turn(&mut self, tick: u64) {
        if self.shown != self.heading {
            self.from = self.progress(tick);
            self.since = tick;
            self.heading = self.shown;
        }
    }
}

/// Keeps a screen node (or widget panel) over a world entity (decision 0531): its centre is the
/// target's point on the screen, then moved by `offset` layout pixels. Worked out when the
/// frame is drawn, from the interpolated place of the target and the view's camera. Not drawn
/// while the target is behind the camera, missing or off. Clicks use the node's own anchor
/// and offset, so put it on a mark, not a button.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiFollow {
    pub target: SceneRef,
    /// Layout pixels from the projected point (+x right, +y down): a health bar sits above a
    /// head with a negative y.
    pub offset: Vec2,
    /// Metres from the target's origin, in world axes, before projecting (a point above the
    /// head).
    pub world_offset: Vec3,
}

/// The transition system: turns each [`UiTransition`] toward its `shown` and keeps `Inactive`.
/// Runs after scripts (they set `shown`) and before the `Off` update that follows them.
pub(crate) fn run(
    clock: Option<Res<SimClock>>,
    mut q: Query<(Entity, &mut UiTransition, Has<Inactive>)>,
    mut commands: Commands,
) {
    let tick = clock.map_or(0, |c| c.tick);
    for (e, mut t, inactive) in &mut q {
        if t.shown != t.heading {
            t.turn(tick);
        }
        if !t.inactive_when_hidden {
            continue;
        }
        let hide = t.hidden(tick);
        if hide && !inactive {
            commands.entity(e).insert(Inactive);
        } else if !hide && inactive {
            commands.entity(e).remove::<Inactive>();
        }
    }
}

/// Transitions of every screen entity by scene id, for drawing and click tests. Empty (and no
/// allocation) in a world without any.
pub fn motions(world: &World) -> Vec<(u64, UiMotion)> {
    let Some(mut q) = world.try_query::<(&SceneId, &UiTransition)>() else {
        return Vec::new();
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    q.iter(world).map(|(id, t)| (id.0, t.motion(tick))).collect()
}

/// The motion of entity `id` in a list from [`motions`].
pub fn motion_of(list: &[(u64, UiMotion)], id: u64) -> UiMotion {
    list.iter()
        .find(|(i, _)| *i == id)
        .map_or(UiMotion::NONE, |(_, m)| *m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::Vec2;
    use crate::ui::Anchor;

    fn node(anchor: Anchor) -> UiNode {
        UiNode {
            anchor,
            offset: Vec2 { x: 10.0, y: 20.0 },
            size: Vec2 { x: 100.0, y: 40.0 },
            layer: 3,
        }
    }

    fn centre(n: &UiNode, w: f32, h: f32) -> (f32, f32) {
        let (x, y, nw, nh) = crate::ui::layout(n, w, h);
        (x + nw / 2.0, y + nh / 2.0)
    }

    #[test]
    fn the_progress_runs_from_hidden_to_shown_and_turns_round_without_a_jump() {
        let mut t = UiTransition {
            shown: false,
            heading: false,
            ticks: 10,
            easing: Easing::Linear,
            from: 0.0,
            ..Default::default()
        };
        assert_eq!(t.progress(5), 0.0);
        t.shown = true;
        t.turn(100);
        assert_eq!(t.progress(100), 0.0);
        assert!((t.progress(104) - 0.4).abs() < 1e-6);
        assert_eq!(t.progress(110), 1.0);
        // Turned round at 0.4: hiding goes down from there, over a full length.
        t.shown = false;
        t.turn(104);
        assert!((t.progress(104) - 0.4).abs() < 1e-6);
        assert!((t.progress(109) - 0.2).abs() < 1e-6);
        assert_eq!(t.progress(114), 0.0);
        assert!(!t.hidden(113));
        assert!(t.hidden(114));
    }

    #[test]
    fn zero_ticks_switch_at_once() {
        let mut t = UiTransition {
            ticks: 0,
            ..Default::default()
        };
        t.shown = false;
        t.turn(7);
        assert_eq!(t.progress(7), 0.0);
        assert!(t.hidden(7));
    }

    #[test]
    fn fade_slide_and_scale_follow_the_progress() {
        let t = UiTransition {
            slide: Vec2 { x: -80.0, y: 0.0 },
            scale: 0.5,
            heading: true,
            ticks: 10,
            easing: Easing::Linear,
            from: 0.0,
            since: 0,
            ..Default::default()
        };
        let m = t.motion(5);
        assert_eq!(m.alpha, 0.5);
        assert_eq!((m.dx, m.dy), (-40.0, 0.0));
        assert_eq!(m.scale, 0.75);
        assert_eq!(t.motion(10), UiMotion::NONE);
    }

    #[test]
    fn scaling_keeps_the_centre_for_every_anchor() {
        let m = UiMotion {
            scale: 0.5,
            ..UiMotion::NONE
        };
        for anchor in [
            Anchor::TopLeft,
            Anchor::Top,
            Anchor::TopRight,
            Anchor::Left,
            Anchor::Center,
            Anchor::Right,
            Anchor::BottomLeft,
            Anchor::Bottom,
            Anchor::BottomRight,
        ] {
            let n = node(anchor);
            let small = m.node(&n);
            assert_eq!(small.size, Vec2 { x: 50.0, y: 20.0 });
            assert_eq!(small.layer, 3);
            let (a, b) = (centre(&n, 640.0, 360.0), centre(&small, 640.0, 360.0));
            assert!(
                (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
                "{anchor:?} {a:?} {b:?}"
            );
        }
    }

    #[test]
    fn a_node_without_motion_is_unchanged() {
        let n = node(Anchor::BottomRight);
        assert_eq!(UiMotion::NONE.node(&n), n);
        assert_eq!(UiMotion::NONE.color([0.1, 0.2, 0.3, 0.4]), [0.1, 0.2, 0.3, 0.4]);
    }
}
