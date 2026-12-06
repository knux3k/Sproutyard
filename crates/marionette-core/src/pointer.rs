//! The pointer in the simulation (decision 0512): where the cursor is over the game view, the
//! window's shape and the `UiButton` under the cursor arrive as directly set actions, which are
//! recorded and hashed like every other input. A replay sets the same actions, so it gives the
//! same hash in a window of any size, or headless.
//!
//! Rays from the pointer into the world ([`screen_ray`]) and points of the world on the screen
//! ([`world_to_screen`]) are computed here from those values and the camera's components only,
//! with `+ - * /`, `sqrt` and `libm` (determinism rules in ARCHITECTURE.md). Scripts reach them
//! as `engine.pointer`, `engine.screenRay` and `engine.worldToScreen`.

use crate::actions::ActionState;
use crate::active::Off;
use crate::builtin::Position;
use crate::scene::SceneId;
use crate::spatial::{Camera, CameraTarget, CameraView, LookAt, Projection, Transform, ViewRect};
use crate::vmath::{add, cross, dot, norm, qnorm, qrot, scale, sub};
use bevy_ecs::prelude::*;

/// Across the game view: 0 at its left edge, 1 at its right edge.
pub const POINTER_X: &str = "pointer.x";
/// Down the game view: 0 at its top edge, 1 at its bottom edge.
pub const POINTER_Y: &str = "pointer.y";
/// 1 while the cursor is over the focused window and not locked, else 0.
pub const POINTER_INSIDE: &str = "pointer.inside";
/// Scene id of the top-most `UiButton` under the cursor, 0 for none. The window's hit test
/// decides it, because button rectangles depend on pixels and the player's UI scale.
pub const POINTER_HOVER: &str = "pointer.hover";
/// The game view's width over its height.
pub const WINDOW_ASPECT: &str = "window.aspect";

/// The aspect used until a window sets one (headless runs without scripted values).
pub const DEFAULT_ASPECT: f32 = 16.0 / 9.0;

/// The pointer of this tick, read from the recorded actions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pointer {
    pub x: f32,
    pub y: f32,
    pub inside: bool,
    /// Scene id of the hovered `UiButton`, 0 for none.
    pub hover: u64,
    /// Width over height of the game view.
    pub aspect: f32,
}

/// The pointer from the actions; the view's centre, outside and [`DEFAULT_ASPECT`] where an
/// action was never set.
pub fn read(actions: Option<&ActionState>) -> Pointer {
    let v = |name: &str| actions.and_then(|a| a.values.get(name).copied());
    let hover = v(POINTER_HOVER).unwrap_or(0.0);
    let aspect = v(WINDOW_ASPECT).unwrap_or(DEFAULT_ASPECT);
    Pointer {
        x: v(POINTER_X).unwrap_or(0.5),
        y: v(POINTER_Y).unwrap_or(0.5),
        inside: v(POINTER_INSIDE).unwrap_or(0.0) > 0.5,
        hover: if hover.is_finite() && hover >= 1.0 {
            hover as u64
        } else {
            0
        },
        aspect: if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            DEFAULT_ASPECT
        },
    }
}

/// The actions a window sets for cursor (`x`, `y`) in pixels on a `w` x `h` view. While the
/// cursor is not `inside` (left the window, lost focus, locked), only `pointer.inside` and the
/// aspect change: the last position stays.
pub fn window_actions(x: f32, y: f32, w: f32, h: f32, inside: bool) -> Vec<(&'static str, f32)> {
    let mut out = Vec::with_capacity(4);
    if w > 0.0 && h > 0.0 {
        out.push((WINDOW_ASPECT, w / h));
        if inside {
            out.push((POINTER_X, (x / w).clamp(0.0, 1.0)));
            out.push((POINTER_Y, (y / h).clamp(0.0, 1.0)));
        }
    }
    out.push((POINTER_INSIDE, if inside { 1.0 } else { 0.0 }));
    out
}

/// A ray in world space; `direction` has length 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
}

/// A world point on the screen: `x` and `y` across the game view as the pointer counts them,
/// `depth` along the camera's view direction, `in_front` when the point is before the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenPoint {
    pub x: f32,
    pub y: f32,
    pub depth: f32,
    pub in_front: bool,
}

/// What a camera needs for rays and projections: its axes, projection, aspect and the part
/// of the game view it draws into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFrame {
    pub eye: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    pub projection: Projection,
    /// Width over height of what the camera draws.
    pub aspect: f32,
    /// The part of the game view, `{0, 0, 1, 1}` for the whole view or a camera image.
    pub rect: ViewRect,
}

const WHOLE: ViewRect = ViewRect {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

impl CameraFrame {
    /// A camera at `eye`, turned by unit quaternion `rotation` or toward a `LookAt`, drawing
    /// into `rect` of a view of aspect `view_aspect` (the renderer's placement, without scale).
    pub fn new(
        eye: [f32; 3],
        rotation: [f32; 4],
        look: Option<&LookAt>,
        camera: &Camera,
        rect: ViewRect,
        view_aspect: f32,
    ) -> Self {
        let turned = || {
            let q = qnorm(rotation);
            (
                qrot(q, [1.0, 0.0, 0.0]),
                qrot(q, [0.0, 1.0, 0.0]),
                qrot(q, [0.0, 0.0, -1.0]),
            )
        };
        // As the renderer's look-at: the view direction is exact, up only as close as it can be.
        let looked = look.and_then(|l| {
            let f = norm(sub([l.target.x, l.target.y, l.target.z], eye))?;
            let up = norm([l.up.x, l.up.y, l.up.z]).unwrap_or([0.0, 1.0, 0.0]);
            let r = norm(cross(f, up))?;
            Some((r, cross(r, f), f))
        });
        let (right, up, forward) = looked.unwrap_or_else(turned);
        let aspect = view_aspect * rect.width / rect.height;
        Self {
            eye,
            right,
            up,
            forward,
            projection: camera.projection,
            aspect: if aspect.is_finite() && aspect > 0.0 {
                aspect
            } else {
                DEFAULT_ASPECT
            },
            rect,
        }
    }

    /// Half the view's size at distance 1 (perspective) or in world units (orthographic).
    fn half(&self) -> (f32, f32) {
        let hh = match self.projection {
            Projection::Perspective { fov_y_degrees, .. } => libm::tanf(fov_y_degrees.to_radians() * 0.5),
            Projection::Orthographic { height, .. } => height * 0.5,
        };
        (hh * self.aspect, hh)
    }
}

/// The ray through point (`x`, `y`) of the game view (pointer fractions). A perspective ray
/// starts at the camera, an orthographic one on the camera's plane.
pub fn screen_ray(cam: &CameraFrame, x: f32, y: f32) -> Ray {
    let r = cam.rect;
    let nx = (x - r.x) / r.width * 2.0 - 1.0;
    let ny = 1.0 - (y - r.y) / r.height * 2.0;
    let (hw, hh) = cam.half();
    let side = add(scale(cam.right, nx * hw), scale(cam.up, ny * hh));
    match cam.projection {
        Projection::Perspective { .. } => Ray {
            origin: cam.eye,
            direction: norm(add(cam.forward, side)).unwrap_or(cam.forward),
        },
        Projection::Orthographic { .. } => Ray {
            origin: add(cam.eye, side),
            direction: cam.forward,
        },
    }
}

/// Where `point` shows in the game view (pointer fractions), the inverse of [`screen_ray`].
pub fn world_to_screen(cam: &CameraFrame, point: [f32; 3]) -> ScreenPoint {
    let d = sub(point, cam.eye);
    let (cx, cy, depth) = (dot(d, cam.right), dot(d, cam.up), dot(d, cam.forward));
    let (hw, hh) = cam.half();
    let (nx, ny, in_front) = match cam.projection {
        Projection::Perspective { near, .. } => {
            // Behind the camera the division flips the point; keep the sign of the side.
            let z = if depth.abs() > 1e-6 { depth.abs() } else { 1e-6 };
            (cx / (z * hw), cy / (z * hh), depth >= near)
        }
        Projection::Orthographic { near, .. } => (cx / hw, cy / hh, depth >= near),
    };
    let r = cam.rect;
    ScreenPoint {
        x: r.x + (nx + 1.0) * 0.5 * r.width,
        y: r.y + (1.0 - ny) * 0.5 * r.height,
        depth,
        in_front,
    }
}

type CameraRow<'a> = (
    Entity,
    &'a SceneId,
    &'a Camera,
    Option<&'a Transform>,
    Option<&'a Position>,
    Option<&'a LookAt>,
    Option<&'a CameraView>,
    Option<&'a CameraTarget>,
);

/// The frame of camera `id` (scene id) for a game view of aspect `view_aspect`. Without an id:
/// the top-most `CameraView` whose rectangle holds (`x`, `y`), else the first camera (lowest
/// scene id) that draws into the whole window, else the first that draws into the window,
/// else the first camera. Switched-off cameras are skipped.
pub fn camera_frame(world: &World, id: Option<u64>, x: f32, y: f32, view_aspect: f32) -> Option<CameraFrame> {
    let mut q = world.try_query::<CameraRow>()?;
    let offs = world.components().component_id::<Off>().is_some();
    let mut rows: Vec<CameraRow> = q
        .iter(world)
        .filter(|row| !(offs && world.get::<Off>(row.0).is_some()))
        .collect();
    rows.sort_by_key(|row| row.1.0);
    let row = match id {
        Some(id) => rows.iter().find(|row| row.1.0 == id),
        None => {
            let holds = |r: &ViewRect| x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height;
            rows.iter()
                .filter(|row| row.7.is_none() && row.6.is_some_and(|v| holds(&v.rect)))
                .max_by_key(|row| (row.6.map_or(0, |v| v.order), row.1.0))
                .or_else(|| rows.iter().find(|row| row.7.is_none() && row.6.is_none()))
                .or_else(|| rows.iter().find(|row| row.7.is_none()))
                .or_else(|| rows.first())
        }
    }?;
    let (_, _, camera, t, p, look, view, target) = *row;
    let t = t.copied().unwrap_or_default();
    let eye = p.map_or([t.translation.x, t.translation.y, t.translation.z], |p| {
        [p.x, p.y, p.z]
    });
    let r = t.rotation;
    let (rect, aspect) = match (target, view) {
        (Some(img), _) if img.height > 0 => (WHOLE, img.width as f32 / img.height as f32),
        (_, Some(v)) if v.rect.width > 0.0 && v.rect.height > 0.0 => (v.rect, view_aspect),
        _ => (WHOLE, view_aspect),
    };
    Some(CameraFrame::new(
        eye,
        [r.x, r.y, r.z, r.w],
        look,
        camera,
        rect,
        aspect,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::Vec3;

    fn persp() -> Camera {
        Camera {
            projection: Projection::Perspective {
                fov_y_degrees: 90.0,
                near: 0.1,
                far: 100.0,
            },
            clear_color: Default::default(),
        }
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn the_centre_ray_follows_the_view_direction() {
        let cam = CameraFrame::new([0.0, 1.0, 5.0], [0.0, 0.0, 0.0, 1.0], None, &persp(), WHOLE, 2.0);
        let ray = screen_ray(&cam, 0.5, 0.5);
        assert!(close(ray.origin, [0.0, 1.0, 5.0]));
        assert!(close(ray.direction, [0.0, 0.0, -1.0]));
        // 90 degrees up and down: the top edge is 45 degrees up, the right edge twice as far out.
        let top = screen_ray(&cam, 0.5, 0.0).direction;
        assert!((top[1] - top[2].abs()).abs() < 1e-5, "{top:?}");
        let right = screen_ray(&cam, 1.0, 0.5).direction;
        assert!((right[0] / right[2].abs() - 2.0).abs() < 1e-5, "{right:?}");
    }

    #[test]
    fn world_to_screen_undoes_the_ray() {
        let look = LookAt {
            target: Vec3::new(1.0, 0.0, -2.0),
            up: Vec3::new(0.0, 1.0, 0.0),
        };
        for camera in [
            persp(),
            Camera {
                projection: Projection::Orthographic {
                    height: 6.0,
                    near: 0.1,
                    far: 100.0,
                },
                clear_color: Default::default(),
            },
        ] {
            let cam = CameraFrame::new(
                [3.0, 4.0, 5.0],
                [0.0, 0.0, 0.0, 1.0],
                Some(&look),
                &camera,
                WHOLE,
                1.5,
            );
            for (x, y) in [(0.5, 0.5), (0.1, 0.8), (0.9, 0.2)] {
                let ray = screen_ray(&cam, x, y);
                let p = add(ray.origin, scale(ray.direction, 7.0));
                let s = world_to_screen(&cam, p);
                assert!(
                    (s.x - x).abs() < 1e-4 && (s.y - y).abs() < 1e-4,
                    "{s:?} for {x},{y}"
                );
                assert!(s.in_front);
            }
            let behind = world_to_screen(&cam, sub(cam.eye, cam.forward));
            assert!(!behind.in_front);
        }
    }

    #[test]
    fn a_view_rectangle_takes_its_part_of_the_pointer() {
        let rect = ViewRect {
            x: 0.5,
            y: 0.0,
            width: 0.5,
            height: 1.0,
        };
        let cam = CameraFrame::new([0.0; 3], [0.0, 0.0, 0.0, 1.0], None, &persp(), rect, 2.0);
        assert_eq!(cam.aspect, 1.0);
        assert!(close(screen_ray(&cam, 0.75, 0.5).direction, [0.0, 0.0, -1.0]));
        let s = world_to_screen(&cam, [0.0, 0.0, -3.0]);
        assert!((s.x - 0.75).abs() < 1e-6 && (s.y - 0.5).abs() < 1e-6);
    }

    #[test]
    fn unset_actions_give_the_defaults_and_set_ones_are_read() {
        let p = read(None);
        assert_eq!(
            (p.x, p.y, p.inside, p.hover, p.aspect),
            (0.5, 0.5, false, 0, DEFAULT_ASPECT)
        );
        let mut a = ActionState::default();
        for (name, v) in window_actions(160.0, 90.0, 640.0, 360.0, true) {
            a.values.insert(name.into(), v);
        }
        a.values.insert(POINTER_HOVER.into(), 7.0);
        let p = read(Some(&a));
        assert_eq!((p.x, p.y, p.inside, p.hover), (0.25, 0.25, true, 7));
        assert!((p.aspect - 16.0 / 9.0).abs() < 1e-6);
        // Outside the window only `inside` and the aspect are sent.
        let names: Vec<&str> = window_actions(9.0, 9.0, 640.0, 360.0, false)
            .iter()
            .map(|a| a.0)
            .collect();
        assert_eq!(names, [WINDOW_ASPECT, POINTER_INSIDE]);
    }
}
