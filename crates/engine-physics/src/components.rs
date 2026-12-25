//! Physics components and resources (plain data, part of the scene and the state hash).
//!
//! Physics owns the placement of entities with a `RigidBody`: it reads `Transform` when the
//! scene loads and writes `Transform` (translation and rotation), `Velocity` and
//! `AngularVelocity` back after every step. Such entities must not also have `Position`.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::spatial::{Quat, Vec3};

/// Turns physics on for the scene and picks 3D or 2D.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct PhysicsSettings {
    pub mode: PhysicsMode,
    /// Acceleration in m/s² (2D uses x and y).
    pub gravity: Vec3,
}

/// Solver and sleep tuning (package PHY-6, decision 0478). Without it physics runs on
/// Rapier's own numbers, which are the defaults below; with it, more `substeps` hold stacks
/// and joints stiffer for more time, and lower sleep numbers let bodies sleep sooner. It is
/// a separate resource, not fields of [`PhysicsSettings`], so every scene without it keeps
/// its hash. Changing it takes effect on the next step and is the same on every machine.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct PhysicsTuning {
    /// Solver substeps per tick (Rapier's `num_solver_iterations`), 1 to 16; default 4.
    pub substeps: u32,
    /// Gauss-Seidel passes inside each substep, 1 to 8; default 1.
    pub pgs_iterations: u32,
    /// A dynamic body slower than this many m/s (its fastest point, spin included) can fall
    /// asleep; 0 or more, default 0.05.
    pub sleep_speed: f32,
    /// For a body without a collider: radians per second below which it can sleep; default 0.5.
    pub sleep_spin: f32,
    /// Seconds a body stays below the sleep numbers before it sleeps; default 0.5.
    pub sleep_time: f32,
}

impl Default for PhysicsTuning {
    fn default() -> Self {
        Self {
            substeps: 4,
            pgs_iterations: 1,
            sleep_speed: 0.05,
            sleep_spin: 0.5,
            sleep_time: 0.5,
        }
    }
}

/// Most substeps and passes a scene may ask for (a tick that costs 16x is already a mistake).
pub const MAX_SUBSTEPS: u32 = 16;
pub const MAX_PGS: u32 = 8;

/// Refuses a `PhysicsTuning` outside the ranges above or with a number that is not finite.
pub fn check_tuning(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(t) = value.downcast_ref::<PhysicsTuning>() else {
        return Err("a value of another type was given for `PhysicsTuning`".to_string());
    };
    if !(1..=MAX_SUBSTEPS).contains(&t.substeps) {
        return Err(format!("`substeps` must be 1 to {MAX_SUBSTEPS}"));
    }
    if !(1..=MAX_PGS).contains(&t.pgs_iterations) {
        return Err(format!("`pgs_iterations` must be 1 to {MAX_PGS}"));
    }
    let sleep = [t.sleep_speed, t.sleep_spin, t.sleep_time];
    if !sleep.iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err("`sleep_speed`, `sleep_spin` and `sleep_time` must be 0 or more".to_string());
    }
    Ok(())
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicsMode {
    /// Rapier 3D.
    Dim3,
    /// Rapier 2D in the XY plane; z is kept as authored.
    Dim2,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// Moved by forces, gravity and contacts.
    Dynamic,
    /// Never moves.
    Fixed,
    /// Moved by setting its Transform (or by a CharacterController); pushes dynamic bodies.
    Kinematic,
}

/// A body simulated by physics. Needs a `Collider` and a `Transform`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct RigidBody {
    pub kind: BodyKind,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub gravity_scale: f32,
    /// Keep the body upright (no rotation from contacts).
    pub lock_rotations: bool,
}

/// Collision shape. Sizes are before `Transform.scale` is applied.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum ColliderShape {
    /// Box with half sizes per axis (2D uses x and y).
    Cuboid {
        half_extents: Vec3,
    },
    /// Box with rounded edges: the same outer half sizes as `Cuboid`, with edges and corners
    /// rounded by `border` metres (after scale). Character controllers slide over flat ground
    /// with it where a sharp `Cuboid` snags; use it for box-shaped characters such as cars.
    RoundCuboid {
        half_extents: Vec3,
        border: f32,
    },
    Ball {
        radius: f32,
    },
    /// Capsule along Y: a cylinder of `half_height` with rounded ends of `radius`.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    /// Cylinder along Y (3D only).
    Cylinder {
        half_height: f32,
        radius: f32,
    },
    /// Convex hull of a model's vertices (`primitive:...`, a glTF path, or `mesh:<name>` for
    /// a game mesh made in code; 3D only).
    ConvexHull {
        model: String,
    },
    /// Exact triangle mesh of a model (for fixed geometry; 3D only). `mesh:<name>` builds it
    /// from a game mesh (`GameMeshes`, decision 0180): the body waits until the mesh exists
    /// and its shape is rebuilt whenever the mesh is stored again (terrain edits).
    TriMesh {
        model: String,
    },
    /// Terrain from a grid of heights (decision 0475; Unity's `TerrainCollider`), centred on
    /// the entity: `size.x` by `size.z` metres, heights 0 to 1 times `size.y`. `heights` is a
    /// greyscale PNG (16-bit keeps 65,536 levels; image rows run along +Z, columns along +X;
    /// `builtin:` and `generated:` images work too) or `mesh:<name>`, a game mesh laid out as
    /// `GameMesh::grid` lays it out (vertex y in metres, times `size.y`), rebuilt whenever
    /// the mesh is stored again. 2D uses the first row along X. Fixed or kinematic bodies.
    HeightField {
        heights: String,
        size: Vec3,
    },
    /// A concave model split into at most `max_parts` convex pieces when the body is built
    /// (decision 0476), so a dynamic body can have the model's shape (`TriMesh` is for fixed
    /// geometry only). Same `model` forms as `ConvexHull`. The split is cached in memory by
    /// the content of the scaled mesh. 3D only.
    ConvexParts {
        model: String,
        max_parts: u32,
    },
}

impl ColliderShape {
    /// The game mesh (`mesh:<name>`) a `ConvexHull` or `TriMesh` is built from, if any.
    pub fn game_mesh(&self) -> Option<&str> {
        match self {
            ColliderShape::ConvexHull { model }
            | ColliderShape::TriMesh { model }
            | ColliderShape::ConvexParts { model, .. }
            | ColliderShape::HeightField { heights: model, .. } => engine_core::mesh::mesh_name(model),
            _ => None,
        }
    }
}

/// The shape and surface of a body. An entity with a `Collider` but no `RigidBody` is fixed,
/// unless its `ChildOf` chain reaches an entity with a `RigidBody` (decision 0475): then the
/// collider is a part of that body (a compound body; Unity's child colliders), placed where
/// the chain puts it, adding its mass by `density`. A `RigidBody` whose entity has no
/// `Collider` of its own is allowed when at least one such part joins it. Queries, rays and
/// collision events name the part's entity. A part follows changes of its `ChildOf` chain
/// at the next tick: it moves, joins another body or, with no body above it any more,
/// follows its parent as a kinematic collider, as a child without a body always has.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Collider {
    pub shape: ColliderShape,
    pub friction: f32,
    pub restitution: f32,
    pub density: f32,
    /// Detects overlaps (collision events) without pushing.
    pub sensor: bool,
}

/// The most pieces a `ConvexParts` shape may ask for. Each piece is a convex shape the broad
/// phase and every contact test visit, so a prop needs a handful, not hundreds.
pub const MAX_CONVEX_PARTS: u32 = 64;

/// Moves an entity's collider away from the entity's origin (decision 0475; Unity's collider
/// `center`): `translation` in the entity's own space, scaled by its `Transform.scale` like
/// the shape's sizes, and `rotation` turning the shape there. A dynamic body's centre of mass
/// moves with it. Read when the body is built, like `CollisionLayers`. Without it the collider
/// is centred on the entity, as before.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ColliderOffset {
    pub translation: Vec3,
    pub rotation: Quat,
}

/// The value rule of components and resources whose numbers go to the solver as they are
/// (`Velocity`, forces, impulses, joints, gravity): every number is finite. Rapier stops a
/// body whose velocity or force is not a number or infinite.
pub fn check_finite(value: &mut dyn Reflect) -> Result<(), String> {
    finite_in(value.as_partial_reflect(), "")
}

fn finite_in(value: &dyn bevy_reflect::PartialReflect, at: &str) -> Result<(), String> {
    use bevy_reflect::ReflectRef;
    let bad = |n: f64| {
        (!n.is_finite()).then(|| {
            format!(
                "`{}` must be a finite number, got {n}",
                at.trim_start_matches('.')
            )
        })
    };
    if let Some(&n) = value.try_downcast_ref::<f32>() {
        return bad(f64::from(n)).map_or(Ok(()), Err);
    }
    if let Some(&n) = value.try_downcast_ref::<f64>() {
        return bad(n).map_or(Ok(()), Err);
    }
    match value.reflect_ref() {
        ReflectRef::Struct(s) => {
            for i in 0..s.field_len() {
                if let (Some(f), Some(name)) = (s.field_at(i), s.name_at(i)) {
                    finite_in(f, &format!("{at}.{name}"))?;
                }
            }
        }
        ReflectRef::TupleStruct(s) => {
            for i in 0..s.field_len() {
                if let Some(f) = s.field(i) {
                    finite_in(f, &format!("{at}.{i}"))?;
                }
            }
        }
        ReflectRef::Enum(e) => {
            for f in e.iter_fields() {
                let name = f.name().map_or_else(String::new, |n| format!(".{n}"));
                finite_in(f.value(), &format!("{at}.{}{name}", e.variant_name()))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The `Collider` value rule (registry check): every size of a shape is a finite number of 0
/// or more. A negative or not-a-number size has no meaning, and the physics library stops
/// the process on some of them (a negative cylinder) instead of returning an error.
pub fn check_collider(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(c) = value.downcast_ref::<Collider>() else {
        return Err("a value of another type was given for `Collider`".to_string());
    };
    let v = |v: &Vec3| [v.x, v.y, v.z];
    let (name, sizes): (&str, Vec<f32>) = match &c.shape {
        ColliderShape::Cuboid { half_extents } => ("half_extents", v(half_extents).to_vec()),
        ColliderShape::RoundCuboid { half_extents, border } => (
            "half_extents and border",
            [v(half_extents).as_slice(), &[*border]].concat(),
        ),
        ColliderShape::Ball { radius } => ("radius", vec![*radius]),
        ColliderShape::Capsule { half_height, radius } | ColliderShape::Cylinder { half_height, radius } => {
            ("half_height and radius", vec![*half_height, *radius])
        }
        ColliderShape::HeightField { size, .. } => ("size", v(size).to_vec()),
        ColliderShape::ConvexParts { max_parts, .. } => {
            return if (1..=MAX_CONVEX_PARTS).contains(max_parts) {
                Ok(())
            } else {
                Err(format!("the shape's max_parts must be 1 to {MAX_CONVEX_PARTS}"))
            };
        }
        ColliderShape::ConvexHull { .. } | ColliderShape::TriMesh { .. } => return Ok(()),
    };
    if sizes.iter().all(|s| s.is_finite() && *s >= 0.0) {
        Ok(())
    } else {
        Err(format!("the shape's {name} must be finite numbers of 0 or more"))
    }
}

/// Rotation speed in radians per second around each axis (2D uses z). Written by physics.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct AngularVelocity {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Walks a kinematic body with input actions: slides along walls, climbs small slopes,
/// stands on ground, jumps, and pushes dynamic bodies. 3D moves in X/Z relative to the
/// entity's facing (`Transform.rotation`; a script turns the character by setting it), 2D in X.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct CharacterController {
    /// Horizontal speed in m/s at full input.
    pub speed: f32,
    /// Upward speed when a jump starts.
    pub jump_speed: f32,
    /// Downward acceleration in m/s².
    pub gravity: f32,
    /// Mass used when pushing dynamic bodies.
    pub mass: f32,
    /// Action for left (-1) / right (+1).
    pub move_x: String,
    /// Action for back (-1) / forward (+1, toward -Z). Ignored in 2D.
    pub move_forward: String,
    pub jump: String,
}

/// Drives a `CharacterController` from a script instead of input actions (AI characters,
/// vehicles): when present, its values replace the controller's actions. Values are like
/// action values (-1..1). `jump` asks for one jump: physics starts it if the character
/// stands on ground and sets `jump` back to false either way.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CharacterInput {
    pub move_x: f32,
    pub move_forward: f32,
    pub jump: bool,
}

/// Game code places this character itself while the component is there (Unity's
/// `CharacterController.enabled = false` while a script moves the transform: a climb, a
/// grapple swing, a cutscene). Each step physics moves the body to the entity's `Transform`
/// (translation and rotation) and does not walk it, apply gravity or look for ground;
/// `CharacterState` and `PlanetState` keep their last values. Remove the component to hand
/// the body back to the controller (set `CharacterState.vertical_velocity` first if the
/// character should keep falling or rising).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CharacterPlaced {}

/// Optional settings for a `CharacterController` (decision 0470): riding moving platforms,
/// climbing steps, slope limits and snapping to the ground (Unity's `stepOffset`,
/// `slopeLimit` and moving-platform handling). Without it a character behaves as it always
/// has (no steps, 45° slopes, snaps within a fifth of its height). Suggested values for a
/// person 1.8 m tall: ride and keep on, steps 0.3 m and 0.2 m wide, climb 45°, slide 50°,
/// snap 0.2 m.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CharacterOptions {
    /// Carried and turned by what it stands on (a lift, a ferry, a turntable, a dynamic box).
    pub ride_platforms: bool,
    /// On leaving the ground (a jump, walking off), keep the ground's horizontal velocity
    /// in the air until landing.
    pub keep_platform_velocity: bool,
    /// Highest step it walks up, in metres (0 = no stepping).
    pub step_height: f32,
    /// Free floor a step needs on top, in metres.
    pub step_min_width: f32,
    /// Steepest slope it can walk up, in degrees from flat.
    pub max_climb_slope: f32,
    /// Slopes steeper than this slide it down, in degrees from flat.
    pub min_slide_slope: f32,
    /// Keeps it on the ground when walking down steps and slopes: the furthest it is pulled
    /// down, in metres (0 = no snapping).
    pub snap_distance: f32,
}

/// What a character with `CharacterOptions` stands on (decision 0470). Written by physics
/// every step. `entity` is the scene id of the ground, 0 in the air or on a game body.
/// `velocity` is the ground's velocity at the character (m/s, turning included); in the
/// air it is the horizontal velocity kept from the platform it left (zero without
/// `keep_platform_velocity`).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CharacterGround {
    pub entity: u64,
    pub velocity: Vec3,
}

/// Runtime state of a character controller. Written by physics.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CharacterState {
    pub vertical_velocity: f32,
    pub grounded: bool,
}

/// Makes the entity's collider one-way (decision 0472; Unity's `PlatformEffector2D`, a
/// jump-through platform): characters and dynamic bodies pass through it from behind and
/// land on it from the front. `direction` points out of the front, in the entity's own space
/// (it turns with the entity; 2D uses x and y), usually up: x 0, y 1, z 0. A character
/// meets the platform only while all of it is in front of the platform's front face; a
/// dynamic body only through contacts whose normal is within 60 degrees of `direction`.
/// Read when the body is built, like `CollisionLayers`. Queries and rays still hit it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct OneWay {
    pub direction: Vec3,
}

/// Lets a character drop through the one-way platform it stands on (decision 0472). Ask
/// with `drop` (a script, like `CharacterInput.jump`) or by pressing `action` (empty: no
/// action). Physics starts the drop if the character stands on a one-way collider and sets
/// `drop` back to false either way. While `dropping` (written by physics) the character
/// meets no one-way collider; it ends once nothing one-way is within 0.1 m under it, or it
/// stands on something else.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct OneWayDrop {
    pub action: String,
    pub drop: bool,
    pub dropping: bool,
}

/// Which collision layers a body is on and which it touches (Unity's layers and collision
/// matrix, PhysX filter groups). Two colliders touch only when each one's `member` shares a
/// bit with the other's `collides_with`. Queries take a layer mask too. Without this
/// component a collider is on layer 1 (bit 0, Unity's Default layer) and touches every layer.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollisionLayers {
    /// Bits of the layers this collider is on (32 layers).
    pub member: u32,
    /// Bits of the layers it touches.
    pub collides_with: u32,
}

/// Continuous collision detection for a fast dynamic body (Unity's `ContinuousDynamic`):
/// it sweeps from its old to its new pose each step, so it cannot pass through a thin wall
/// between two steps. Costs a little per body, so use it for thrown or shot things only.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContinuousCollision {
    pub enabled: bool,
}

/// A force and torque applied to a dynamic body every tick while the component is there
/// (Unity's `AddForce` in `FixedUpdate`, `ForceMode.Force`). World space, newtons and
/// newton-metres (2D uses x and y for the force and z for the torque).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct ExternalForce {
    pub force: Vec3,
    pub torque: Vec3,
}

/// A one-off push (Unity's `ForceMode.Impulse`): applied at the next step, then physics sets
/// both values back to zero. World space, newton-seconds.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct ExternalImpulse {
    pub linear: Vec3,
    pub angular: Vec3,
}

/// What a [`Joint`] allows between its two bodies.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum JointKind {
    /// Welded: no relative motion (Unity's FixedJoint).
    Fixed,
    /// Turns freely about the anchor (CharacterJoint without limits; 2D: same as `Hinge`).
    Ball,
    /// Turns about `axis` (in this body's space; ignored in 2D, which turns about z). Angles
    /// are this body's turn relative to the other body, 0 where they were when the joint was
    /// built. Within
    /// `min` to `max` radians when `min < max`. A motor drives it toward `motor_speed`
    /// radians per second with at most `motor_force` (0 = no motor). Unity's HingeJoint.
    Hinge {
        axis: Vec3,
        min: f32,
        max: f32,
        motor_speed: f32,
        motor_force: f32,
    },
    /// Slides along `axis` (this body's space), within `min` to `max` metres when
    /// `min < max`, with an optional motor as `Hinge` (metres per second, newtons).
    /// Unity's ConfigurableJoint with one free linear axis.
    Slider {
        axis: Vec3,
        min: f32,
        max: f32,
        motor_speed: f32,
        motor_force: f32,
    },
    /// The anchors stay at most `max_length` apart (a rope or chain link).
    Rope { max_length: f32 },
    /// The anchors are pulled toward `rest_length` apart (Unity's SpringJoint).
    Spring {
        rest_length: f32,
        stiffness: f32,
        damping: f32,
    },
    /// A ball joint with limits (decision 0461; Unity's CharacterJoint): `axis` (in this
    /// body's space, a limb's length) may lean at most `swing` radians away from where it
    /// pointed when the joint was built, in any direction (a cone), and turn about itself
    /// between `twist_min` and `twist_max` radians. Shoulders, hips, necks and spines of
    /// ragdolls. 2D: a hinge within -`swing` to `swing`.
    Cone {
        axis: Vec3,
        swing: f32,
        twist_min: f32,
        twist_max: f32,
    },
}

/// Joins this entity's body to another body (or to a fixed point in the world). Both need
/// a `RigidBody` or `Collider`; the joint waits until both bodies exist and goes away with
/// either of them or with this component.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    /// Scene id of the other entity; 0 joins to the world at `other_anchor` (world space).
    pub other: u64,
    pub kind: JointKind,
    /// Where the joint sits, in this body's space (before scale).
    pub anchor: Vec3,
    /// Where it sits in the other body's space (world space when `other` is 0).
    pub other_anchor: Vec3,
    /// Let the two joined bodies collide with each other (Unity's `enableCollision`).
    pub collide_connected: bool,
}
