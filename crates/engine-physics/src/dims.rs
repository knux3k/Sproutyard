//! The two expansions of the backend and their dimension-specific conversions.

/// How hard a joint motor pulls toward its target speed per unit of speed error (Rapier's
/// velocity "factor"); `motor_force` caps it. High enough to reach the speed within a few
/// ticks, as Unity's motors do.
pub(crate) const MOTOR_GAIN: f32 = 100.0;

/// Rapier 3D.
pub mod d3 {
    use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
    use rapier3d::prelude::*;

    pub(crate) mod conv {
        use crate::components::{ColliderShape, JointKind};
        use engine_core::mesh::GameMeshes;
        use rapier3d::prelude::*;
        use std::path::Path;

        pub use rapier3d::parry::query::ShapeCastOptions;

        pub const DIM: u32 = 3;

        /// `c` with its density (or total mass) set, from the steady sums for the shapes
        /// whose Rapier mass would go through the platform's trig (`steady_mass`).
        pub fn weigh(c: ColliderBuilder, density: f32, mass: Option<f32>) -> ColliderBuilder {
            let steady = match mass {
                Some(m) => crate::steady_mass::with_mass(&c.shape, m),
                None => crate::steady_mass::of(&c.shape, density),
            };
            match (steady, mass) {
                (Some(mp), _) => c.mass_properties(mp),
                (None, Some(m)) => c.mass(m),
                (None, None) => c.density(density),
            }
        }

        /// Gives `col` a new shape and weighs it again, as [`weigh`] would have.
        pub fn reshape(col: &mut Collider, shape: SharedShape, density: f32) {
            let steady = crate::steady_mass::of(&shape, density);
            col.set_shape(shape);
            match steady {
                Some(mp) => col.set_mass_properties(mp),
                None => col.set_density(density),
            }
        }

        /// Runs the scene's vehicles before the step (decision 0473).
        pub fn drive_vehicles(
            pw: &mut PhysicsWorld,
            entities: &std::collections::BTreeMap<u64, super::Handles>,
            world: &mut bevy_ecs::world::World,
            ids: &std::collections::BTreeMap<u64, bevy_ecs::entity::Entity>,
            actions: &engine_core::actions::ActionState,
            dt: f32,
            gravity: [f32; 3],
        ) {
            let body_of = |id: u64| entities.get(&id).filter(|h| h.kind == 0).map(|h| h.body);
            crate::vehicle::drive(pw, &body_of, world, ids, actions, dt, gravity);
        }

        pub fn vector(v: [f32; 3]) -> Vector {
            Vector::new(v[0], v[1], v[2])
        }
        pub fn to3(v: Vector) -> [f32; 3] {
            [v.x, v.y, v.z]
        }
        pub fn angular(v: [f32; 3]) -> AngVector {
            Vector::new(v[0], v[1], v[2])
        }
        pub fn angular_to3(b: &RigidBody) -> [f32; 3] {
            to3(b.angvel())
        }
        pub fn pose(t: [f32; 3], q: [f32; 4]) -> Pose {
            Pose::from_parts(vector(t), Rotation::from_xyzw(q[0], q[1], q[2], q[3]).normalize())
        }
        pub fn from_pose(p: &Pose) -> ([f32; 3], [f32; 4]) {
            let r = p.rotation;
            (to3(p.translation), [r.x, r.y, r.z, r.w])
        }
        /// Desired character movement: x sideways, forward toward -Z, dy up.
        pub fn walk(dx: f32, dforward: f32, dy: f32) -> Vector {
            Vector::new(dx, dy, -dforward)
        }
        /// Turns horizontal movement by the character's facing (its rotation, normally a yaw
        /// set by a script), keeping its length; vertical movement is unchanged.
        pub fn face(q: [f32; 4], v: Vector) -> Vector {
            if q == [0.0, 0.0, 0.0, 1.0] {
                return v;
            }
            let h = Rotation::from_xyzw(q[0], q[1], q[2], q[3]).normalize() * Vector::new(v.x, 0.0, v.z);
            let (len_in, len) = ((v.x * v.x + v.z * v.z).sqrt(), (h.x * h.x + h.z * h.z).sqrt());
            if len < 1e-6 {
                return v;
            }
            Vector::new(h.x / len * len_in, v.y, h.z / len * len_in)
        }
        /// A character's body takes its rotation from `Transform` (scripts turn it).
        pub fn turn(body: &mut RigidBody, q: [f32; 4]) {
            body.set_next_kinematic_rotation(Rotation::from_xyzw(q[0], q[1], q[2], q[3]).normalize());
        }
        /// Turns a riding character with its ground (decision 0470): only the part of the
        /// ground's turn this step that is about `up` (a swing-twist split), so a tilting
        /// platform never tips the character over.
        pub fn ride_turn(body: &mut RigidBody, cur: &Pose, next: &Pose, up: Vector) {
            let d = next.rotation * cur.rotation.inverse();
            let p = up * Vector::new(d.x, d.y, d.z).dot(up);
            let t = Rotation::from_xyzw(p.x, p.y, p.z, d.w);
            if t.length() < 1e-6 || (p.length() < 1e-9) {
                return;
            }
            let r = (t.normalize() * body.next_position().rotation).normalize();
            body.set_next_kinematic_rotation(r);
        }

        /// Adds a torque (newton-metres) to the body's accumulated forces.
        pub fn add_torque(b: &mut RigidBody, t: [f32; 3]) {
            b.add_torque(vector(t), true);
        }
        /// Sets the force and torque a body is under without waking it.
        pub fn set_forces(b: &mut RigidBody, f: [f32; 3], t: [f32; 3]) {
            b.reset_forces(false);
            b.reset_torques(false);
            b.add_force(vector(f), false);
            b.add_torque(vector(t), false);
        }
        pub fn forces(b: &RigidBody) -> ([f32; 3], [f32; 3]) {
            (to3(b.user_force()), to3(b.user_torque()))
        }
        pub fn torque_impulse(b: &mut RigidBody, t: [f32; 3]) {
            if t != [0.0; 3] {
                b.apply_torque_impulse(vector(t), true);
            }
        }

        /// A unit axis, or +Y when the given one has no length.
        fn axis(a: [f32; 3]) -> Vector {
            let v = vector(a).normalize_or_zero();
            if v == Vector::ZERO { Vector::Y } else { v }
        }

        /// The Rapier joint of a `JointKind` (decision 0310).
        pub fn joint(
            k: &JointKind,
            a1: [f32; 3],
            a2: [f32; 3],
            contacts: bool,
            rel: Rotation,
        ) -> GenericJoint {
            let (a1, a2) = (vector(a1), vector(a2));
            let mut j: GenericJoint = match *k {
                JointKind::Fixed => FixedJointBuilder::new()
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Ball => SphericalJointBuilder::new()
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Hinge {
                    axis: x,
                    min,
                    max,
                    motor_speed,
                    motor_force,
                } => {
                    let mut b = RevoluteJointBuilder::new(axis([x.x, x.y, x.z]))
                        .local_anchor1(a1)
                        .local_anchor2(a2);
                    if min < max {
                        b = b.limits([min, max]);
                    }
                    if motor_force > 0.0 {
                        b = b
                            .motor_velocity(motor_speed, crate::dims::MOTOR_GAIN)
                            .motor_max_force(motor_force);
                    }
                    b.build().into()
                }
                JointKind::Slider {
                    axis: x,
                    min,
                    max,
                    motor_speed,
                    motor_force,
                } => {
                    let mut b = PrismaticJointBuilder::new(axis([x.x, x.y, x.z]))
                        .local_anchor1(a1)
                        .local_anchor2(a2);
                    if min < max {
                        b = b.limits([min, max]);
                    }
                    if motor_force > 0.0 {
                        b = b
                            .motor_velocity(motor_speed, crate::dims::MOTOR_GAIN)
                            .motor_max_force(motor_force);
                    }
                    b.build().into()
                }
                JointKind::Rope { max_length } => RopeJointBuilder::new(max_length)
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Spring {
                    rest_length,
                    stiffness,
                    damping,
                } => SpringJointBuilder::new(rest_length, stiffness, damping)
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Cone {
                    axis: x,
                    swing,
                    twist_min,
                    twist_max,
                } => {
                    // The joint frame's x is the limb: twist is a limit about x, swing the
                    // angle between the two bodies' x axes (Rapier's coupled y-z limit, a
                    // true cone). The cone's lower bound is below 0, which an angle never
                    // reaches, so a limb at the cone's centre is not held there.
                    let swing = swing.clamp(0.0, std::f32::consts::PI);
                    let x = axis([x.x, x.y, x.z]);
                    let mut b = GenericJointBuilder::new(JointAxesMask::LIN_AXES)
                        .local_axis1(x)
                        .local_axis2(x)
                        .local_anchor1(a1)
                        .local_anchor2(a2)
                        .coupled_axes(JointAxesMask::ANG_Y | JointAxesMask::ANG_Z)
                        .limits(JointAxis::AngY, [-swing, swing]);
                    if twist_min < twist_max {
                        b = b.limits(JointAxis::AngX, [twist_min, twist_max]);
                    }
                    b.build()
                }
            };
            j.set_contacts_enabled(contacts);
            // The kind's frame on the second body is in that body's space; the first body's
            // frame is the same frame seen from the first body at build time.
            let mut f1 = j.local_frame1;
            f1.rotation = rel * j.local_frame2.rotation;
            j.set_local_frame1(f1);
            j
        }

        pub fn shape(
            s: &ColliderShape,
            k: [f32; 3],
            dir: &Path,
            meshes: Option<&GameMeshes>,
        ) -> Result<ColliderBuilder, String> {
            Ok(match s {
                ColliderShape::Cuboid { half_extents: h } => {
                    ColliderBuilder::cuboid(h.x * k[0], h.y * k[1], h.z * k[2])
                }
                ColliderShape::RoundCuboid {
                    half_extents: h,
                    border,
                } => {
                    let b = border.max(0.0);
                    let inner = |v: f32| (v - b).max(0.0);
                    ColliderBuilder::round_cuboid(inner(h.x * k[0]), inner(h.y * k[1]), inner(h.z * k[2]), b)
                }
                ColliderShape::Ball { radius } => ColliderBuilder::ball(radius * k[0].max(k[1]).max(k[2])),
                ColliderShape::Capsule { half_height, radius } => {
                    ColliderBuilder::capsule_y(half_height * k[1], radius * k[0].max(k[2]))
                }
                ColliderShape::Cylinder { half_height, radius } => {
                    // The library stops the process on a size with the sign bit set, so a
                    // mirrored scale (or -0) counts by its size.
                    let k = k.map(f32::abs);
                    ColliderBuilder::cylinder((half_height * k[1]).abs(), (radius * k[0].max(k[2])).abs())
                }
                ColliderShape::ConvexHull { model } => {
                    let (points, _) = mesh(model, k, dir, meshes)?;
                    ColliderBuilder::convex_hull(&points)
                        .ok_or_else(|| format!("cannot build a convex hull of `{model}`"))?
                }
                ColliderShape::TriMesh { model } => {
                    let (points, tris) = mesh(model, k, dir, meshes)?;
                    ColliderBuilder::trimesh(points, tris)
                        .map_err(|e| format!("bad triangle mesh `{model}`: {e:?}"))?
                }
                ColliderShape::HeightField { heights, size } => {
                    let g = crate::shapes::heights(heights, dir, meshes, 2)?;
                    // Rapier keeps heights column-major (row index = z, column index = x).
                    let mut zx = vec![0.0; g.values.len()];
                    for (i, row) in g.values.chunks_exact(g.cols).enumerate() {
                        for (j, v) in row.iter().enumerate() {
                            zx[i + j * g.rows] = *v;
                        }
                    }
                    let scale = Vector::new(size.x * k[0], size.y * k[1], size.z * k[2]);
                    ColliderBuilder::heightfield_with_flags(
                        Array2::new(g.rows, g.cols, zx),
                        scale,
                        HeightFieldFlags::FIX_INTERNAL_EDGES,
                    )
                }
                ColliderShape::ConvexParts { model, max_parts } => {
                    let (points, tris) = mesh(model, k, dir, meshes)?;
                    ColliderBuilder::new(convex_parts(model, &points, &tris, *max_parts)?)
                }
            })
        }

        /// Splits made by `convex_parts`, newest last, at most [`PARTS_LIMIT`] of them, keyed
        /// by `shapes::content_key`. A `SharedShape` is a reference count, so a hit costs one
        /// increment. Process-wide on purpose: a scene reload or a second session of the same
        /// prop skips the split, which takes from milliseconds to seconds.
        static PARTS: std::sync::Mutex<Vec<(u64, SharedShape)>> = std::sync::Mutex::new(Vec::new());
        const PARTS_LIMIT: usize = 16;

        /// The model split into at most `max_parts` convex pieces (decision 0476), from the
        /// cache when the same scaled mesh was split before. V-HACD in parry uses only `+ - *
        /// / sqrt` on `f32`, in a fixed order, so the same mesh splits the same on every
        /// machine (`tests/convex_parts.rs` pins the result).
        fn convex_parts(
            model: &str,
            points: &[Vector],
            tris: &[[u32; 3]],
            max_parts: u32,
        ) -> Result<SharedShape, String> {
            if tris.is_empty() || !points.iter().all(|p| p.is_finite()) {
                return Err(format!(
                    "cannot split `{model}`: it has no triangles or a point that is not finite"
                ));
            }
            let flat: Vec<[f32; 3]> = points.iter().map(|p| to3(*p)).collect();
            let key = crate::shapes::content_key(&flat, tris, max_parts);
            {
                let cache = PARTS.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((_, s)) = cache.iter().find(|(k, _)| *k == key) {
                    return Ok(SharedShape::clone(s));
                }
            }
            use rapier3d::parry::transformation::vhacd::{VHACD, VHACDParameters};
            let params = VHACDParameters {
                max_convex_hulls: max_parts.clamp(1, crate::components::MAX_CONVEX_PARTS),
                ..VHACDParameters::default()
            };
            let split = VHACD::decompose(&params, points, tris, true);
            let parts: Vec<(Pose, SharedShape)> = split
                .compute_exact_convex_hulls(points, tris)
                .into_iter()
                .filter_map(|(v, i)| SharedShape::convex_mesh(v, &i))
                .map(|s| (Pose::IDENTITY, s))
                .collect();
            if parts.is_empty() {
                return Err(format!("cannot split `{model}` into convex pieces (is it flat?)"));
            }
            let shape = SharedShape::compound(parts);
            let mut cache = PARTS.lock().unwrap_or_else(|e| e.into_inner());
            cache.push((key, SharedShape::clone(&shape)));
            if cache.len() > PARTS_LIMIT {
                cache.remove(0);
            }
            Ok(shape)
        }

        /// All triangles of a model or game mesh, scaled, in model space.
        fn mesh(
            model: &str,
            k: [f32; 3],
            dir: &Path,
            meshes: Option<&GameMeshes>,
        ) -> Result<(Vec<Vector>, Vec<[u32; 3]>), String> {
            if let Some(name) = engine_core::mesh::mesh_name(model) {
                // Borrowed from the shared map: Rapier needs its own vertex arrays anyway, so
                // the only copy is the scaled one it keeps.
                let m = meshes
                    .and_then(|g| g.get(name))
                    .ok_or_else(|| format!("no game mesh `{name}` (store it in GameMeshes first)"))?;
                let points = m
                    .positions
                    .iter()
                    .map(|p| Vector::new(p[0] * k[0], p[1] * k[1], p[2] * k[2]))
                    .collect();
                let tris = m.indices.as_chunks::<3>().0.to_vec();
                return Ok((points, tris));
            }
            let m = engine_assets::load_model(model, dir)?;
            let (mut points, mut tris) = (Vec::new(), Vec::new());
            for part in &m.parts {
                let base = points.len() as u32;
                for p in &part.mesh.positions {
                    let q = part
                        .transform
                        .transform_point3(engine_assets::glam::Vec3::from(*p));
                    points.push(Vector::new(q.x * k[0], q.y * k[1], q.z * k[2]));
                }
                for t in part.mesh.indices.as_chunks::<3>().0 {
                    tris.push([base + t[0], base + t[1], base + t[2]]);
                }
            }
            Ok((points, tris))
        }
    }

    crate::backend::backend!();

    /// Every dynamic scene body for readers through `engine_core::bodies` (decision 0483),
    /// in scene id order. The octants are those of the box around all the body's colliders
    /// in its own space; the volume is the colliders' own (a ball's, not its box's).
    pub(crate) fn probe(state: &State, g: [f32; 3], out: &mut Vec<engine_core::bodies::BodyProbe>) {
        for (id, h) in &state.entities {
            if h.kind != 0 {
                continue;
            }
            let Some(body) = state.world.bodies.get(h.body) else {
                continue;
            };
            let mut lo = Vector::splat(f32::MAX);
            let mut hi = Vector::splat(f32::MIN);
            let mut volume = 0.0;
            for ch in body.colliders() {
                let Some(c) = state.world.colliders.get(*ch) else {
                    continue;
                };
                let local = c.position_wrt_parent().copied().unwrap_or_default();
                let b = c.shape().compute_aabb(&local);
                lo = lo.min(b.mins);
                hi = hi.max(b.maxs);
                volume += c.shape().mass_properties(1.0).mass();
            }
            if volume <= 0.0 || lo.x > hi.x {
                continue;
            }
            let pose = body.position();
            let centre = (lo + hi) * 0.5;
            let e = (hi - lo) * 0.25;
            let axes = [
                pose.rotation * Vector::new(1.0, 0.0, 0.0),
                pose.rotation * Vector::new(0.0, 1.0, 0.0),
                pose.rotation * Vector::new(0.0, 0.0, 1.0),
            ];
            // World extent along `w` of a box with half sides `h` in the body's axes.
            let reach = |w: usize, h: Vector| {
                let r = |a: Vector| [a.x, a.y, a.z][w].abs();
                r(axes[0]) * h.x + r(axes[1]) * h.y + r(axes[2]) * h.z
            };
            let mut points = [[0.0; 3]; 8];
            for (i, p) in points.iter_mut().enumerate() {
                let s = |bit: usize| if i & bit == 0 { -1.0 } else { 1.0 };
                let l = centre + Vector::new(s(1) * e.x, s(2) * e.y, s(4) * e.z);
                *p = conv::to3(pose.transform_point(l));
            }
            out.push(engine_core::bodies::BodyProbe {
                id: *id,
                com: conv::to3(body.center_of_mass()),
                velocity: conv::to3(body.linvel()),
                angular: conv::to3(body.angvel()),
                mass: body.mass(),
                gravity: g.map(|c| c * body.gravity_scale()),
                volume,
                points,
                half_height: reach(1, e),
                half_xz: [reach(0, e * 2.0), reach(2, e * 2.0)],
            });
        }
    }
}

/// Rapier 2D in the XY plane.
pub mod d2 {
    use rapier2d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
    use rapier2d::prelude::*;

    pub(crate) mod conv {
        use crate::components::{ColliderShape, JointKind};
        use engine_core::mesh::GameMeshes;
        use rapier2d::prelude::*;
        use std::path::Path;

        pub use rapier2d::parry::query::ShapeCastOptions;

        pub const DIM: u32 = 2;

        /// `c` with its density (or total mass) set. 2D inertia is one number from formulas,
        /// so Rapier's own is the same everywhere.
        pub fn weigh(c: ColliderBuilder, density: f32, mass: Option<f32>) -> ColliderBuilder {
            match mass {
                Some(m) => c.mass(m),
                None => c.density(density),
            }
        }

        /// Gives `col` a new shape at `density`.
        pub fn reshape(col: &mut Collider, shape: SharedShape, density: f32) {
            col.set_shape(shape);
            col.set_density(density);
        }

        /// Vehicles are 3D only (decision 0473): a 2D scene ignores them.
        pub fn drive_vehicles(
            _pw: &mut PhysicsWorld,
            _entities: &std::collections::BTreeMap<u64, super::Handles>,
            _world: &mut bevy_ecs::world::World,
            _ids: &std::collections::BTreeMap<u64, bevy_ecs::entity::Entity>,
            _actions: &engine_core::actions::ActionState,
            _dt: f32,
            _gravity: [f32; 3],
        ) {
        }

        pub fn vector(v: [f32; 3]) -> Vector {
            Vector::new(v[0], v[1])
        }
        pub fn to3(v: Vector) -> [f32; 3] {
            [v.x, v.y, 0.0]
        }
        pub fn angular(v: [f32; 3]) -> AngVector {
            v[2]
        }
        pub fn angular_to3(b: &RigidBody) -> [f32; 3] {
            [0.0, 0.0, b.angvel()]
        }
        /// The rotation about Z of a quaternion (only Z rotation is meaningful in 2D). Runs
        /// every tick for kinematic bodies and queries, so it takes `atan2` from `libm`, the
        /// same on every machine (rapier's `enhanced-determinism` does the same inside).
        pub fn pose(t: [f32; 3], q: [f32; 4]) -> Pose {
            let angle = 2.0 * libm::atan2f(q[2], q[3]);
            Pose::from_parts(vector(t), Rotation::new(angle))
        }
        /// Half-angle quaternion from cos/sin without trigonometry.
        pub fn from_pose(p: &Pose) -> ([f32; 3], [f32; 4]) {
            let (c, s) = (p.rotation.cos(), p.rotation.sin());
            let w = ((1.0 + c) * 0.5).max(0.0).sqrt();
            let z = ((1.0 - c) * 0.5).max(0.0).sqrt();
            let z = if s < 0.0 { -z } else { z };
            (to3(p.translation), [0.0, 0.0, z, w])
        }
        pub fn walk(dx: f32, _dforward: f32, dy: f32) -> Vector {
            Vector::new(dx, dy)
        }
        /// 2D characters move in X only; facing does not turn movement.
        pub fn face(_q: [f32; 4], v: Vector) -> Vector {
            v
        }
        /// 2D character bodies keep their rotation.
        pub fn turn(_body: &mut RigidBody, _q: [f32; 4]) {}
        /// 2D characters stay upright on a turning platform (it still carries them round).
        pub fn ride_turn(_body: &mut RigidBody, _cur: &Pose, _next: &Pose, _up: Vector) {}

        /// Adds a torque about z to the body's accumulated forces.
        pub fn add_torque(b: &mut RigidBody, t: [f32; 3]) {
            b.add_torque(t[2], true);
        }
        /// Sets the force and torque a body is under without waking it.
        pub fn set_forces(b: &mut RigidBody, f: [f32; 3], t: [f32; 3]) {
            b.reset_forces(false);
            b.reset_torques(false);
            b.add_force(vector(f), false);
            b.add_torque(t[2], false);
        }
        pub fn forces(b: &RigidBody) -> ([f32; 3], [f32; 3]) {
            (to3(b.user_force()), [0.0, 0.0, b.user_torque()])
        }
        pub fn torque_impulse(b: &mut RigidBody, t: [f32; 3]) {
            if t[2] != 0.0 {
                b.apply_torque_impulse(t[2], true);
            }
        }

        /// A unit axis in the plane, or +Y when the given one has no length there.
        fn axis(a: [f32; 3]) -> Vector {
            let v = vector(a).normalize_or_zero();
            if v == Vector::ZERO { Vector::Y } else { v }
        }

        /// The Rapier joint of a `JointKind` (decision 0310). Hinges and balls turn about z.
        pub fn joint(
            k: &JointKind,
            a1: [f32; 3],
            a2: [f32; 3],
            contacts: bool,
            rel: Rotation,
        ) -> GenericJoint {
            let (a1, a2) = (vector(a1), vector(a2));
            let mut j: GenericJoint = match *k {
                JointKind::Fixed => FixedJointBuilder::new()
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Ball => RevoluteJointBuilder::new()
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Hinge {
                    min,
                    max,
                    motor_speed,
                    motor_force,
                    ..
                } => {
                    let mut b = RevoluteJointBuilder::new().local_anchor1(a1).local_anchor2(a2);
                    if min < max {
                        b = b.limits([min, max]);
                    }
                    if motor_force > 0.0 {
                        b = b
                            .motor_velocity(motor_speed, crate::dims::MOTOR_GAIN)
                            .motor_max_force(motor_force);
                    }
                    b.build().into()
                }
                JointKind::Slider {
                    axis: x,
                    min,
                    max,
                    motor_speed,
                    motor_force,
                } => {
                    let mut b = PrismaticJointBuilder::new(axis([x.x, x.y, x.z]))
                        .local_anchor1(a1)
                        .local_anchor2(a2);
                    if min < max {
                        b = b.limits([min, max]);
                    }
                    if motor_force > 0.0 {
                        b = b
                            .motor_velocity(motor_speed, crate::dims::MOTOR_GAIN)
                            .motor_max_force(motor_force);
                    }
                    b.build().into()
                }
                JointKind::Rope { max_length } => RopeJointBuilder::new(max_length)
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Spring {
                    rest_length,
                    stiffness,
                    damping,
                } => SpringJointBuilder::new(rest_length, stiffness, damping)
                    .local_anchor1(a1)
                    .local_anchor2(a2)
                    .build()
                    .into(),
                JointKind::Cone { swing, .. } => {
                    let swing = swing.clamp(0.0, std::f32::consts::PI);
                    RevoluteJointBuilder::new()
                        .local_anchor1(a1)
                        .local_anchor2(a2)
                        .limits([-swing, swing])
                        .build()
                        .into()
                }
            };
            j.set_contacts_enabled(contacts);
            // The kind's frame on the second body is in that body's space; the first body's
            // frame is the same frame seen from the first body at build time.
            let mut f1 = j.local_frame1;
            f1.rotation = rel * j.local_frame2.rotation;
            j.set_local_frame1(f1);
            j
        }

        pub fn shape(
            s: &ColliderShape,
            k: [f32; 3],
            dir: &Path,
            meshes: Option<&GameMeshes>,
        ) -> Result<ColliderBuilder, String> {
            Ok(match s {
                ColliderShape::Cuboid { half_extents: h } => ColliderBuilder::cuboid(h.x * k[0], h.y * k[1]),
                ColliderShape::RoundCuboid {
                    half_extents: h,
                    border,
                } => {
                    let b = border.max(0.0);
                    let inner = |v: f32| (v - b).max(0.0);
                    ColliderBuilder::round_cuboid(inner(h.x * k[0]), inner(h.y * k[1]), b)
                }
                ColliderShape::Ball { radius } => ColliderBuilder::ball(radius * k[0].max(k[1])),
                ColliderShape::Capsule { half_height, radius } => {
                    ColliderBuilder::capsule_y(half_height * k[1], radius * k[0])
                }
                ColliderShape::HeightField { heights, size } => {
                    // 2D takes the first row: heights along X (decision 0475).
                    let g = crate::shapes::heights(heights, dir, meshes, 1)?;
                    let row = g.values[..g.cols].to_vec();
                    ColliderBuilder::heightfield(row, Vector::new(size.x * k[0], size.y * k[1]))
                }
                other => {
                    return Err(format!(
                        "{} is not available in 2D physics; use Cuboid, Ball, Capsule or HeightField",
                        match other {
                            ColliderShape::Cylinder { .. } => "Cylinder",
                            ColliderShape::ConvexHull { .. } => "ConvexHull",
                            ColliderShape::ConvexParts { .. } => "ConvexParts",
                            _ => "TriMesh",
                        }
                    ));
                }
            })
        }
    }

    crate::backend::backend!();
}
