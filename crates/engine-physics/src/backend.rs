//! The physics backend, written once and expanded for Rapier 3D (`d3`) and 2D (`d2`). Each
//! expansion site provides a `conv` module with the few functions that differ by dimension.

macro_rules! backend {
    () => {
        use crate::BodyTracking;
        use crate::components::{
            AngularVelocity, BodyKind, CharacterController, CharacterGround, CharacterInput,
            CharacterOptions, CharacterPlaced, CharacterState, Collider as ColliderComp, ColliderOffset, PhysicsTuning,
            ColliderShape, CollisionLayers, ContinuousCollision, Joint, OneWay, OneWayDrop, RigidBody as BodyComp,
        };
        use crate::game::{
            BodyState, Contact, GAME_BIT, GameBody, Hit, ONE_WAY_BIT, QueryOptions, Target, one_way_bits,
            one_way_dir,
        };
        use crate::planet::PlanetCharacter;
        use bevy_ecs::entity::Entity;
        use bevy_ecs::world::World;
        use engine_core::actions::ActionState;
        use engine_core::builtin::MoveIntent;
        use engine_core::builtin::{Position, Velocity};
        use engine_core::mesh::GameMeshes;
        use engine_core::module::EventLog;
        use engine_core::spatial::{Transform, Vec3};
        use engine_core::{Diagnostic, Errors};
        use serde::{Deserialize, Serialize};
        use std::collections::BTreeMap;
        use std::path::Path;

        #[derive(Serialize, Deserialize, Clone, Copy, Debug)]
        pub struct Handles {
            pub body: RigidBodyHandle,
            pub collider: ColliderHandle,
            /// 0 dynamic, 1 fixed, 2 kinematic, 3 character, 4 part: a collider on another
            /// entity's body (decision 0475; `body` is that body's). A body built from parts
            /// alone has an invalid `collider`.
            pub kind: u8,
        }

        /// A part's collider handles name the body it joined: physics writes nothing back to
        /// the part's entity (its `ChildOf` places it) and removes only its collider.
        const PART: u8 = 4;

        /// Everything physics knows. Serialized whole for snapshots (`extra` after the rest,
        /// so snapshots written before it existed still load).
        #[derive(Serialize, Deserialize)]
        pub struct State {
            pub world: PhysicsWorld,
            /// Scene id -> Rapier handles, in id order.
            pub entities: BTreeMap<u64, Handles>,
            #[serde(skip)]
            pub extra: Extra,
        }

        /// The copy made when the world steps while a save still reads it (decision 1006).
        /// The shapes stay shared. The pipelines hold only buffers a step fills again, so the
        /// copy starts with new ones, as a loaded world does.
        impl Clone for State {
            fn clone(&self) -> Self {
                let w = &self.world;
                Self {
                    world: PhysicsWorld {
                        gravity: w.gravity,
                        integration_parameters: w.integration_parameters,
                        physics_pipeline: PhysicsPipeline::new(),
                        collision_pipeline: CollisionPipeline::new(),
                        islands: w.islands.clone(),
                        broad_phase: w.broad_phase.clone(),
                        narrow_phase: w.narrow_phase.clone(),
                        bodies: w.bodies.clone(),
                        colliders: w.colliders.clone(),
                        impulse_joints: w.impulse_joints.clone(),
                        multibody_joints: w.multibody_joints.clone(),
                        soft_bodies: w.soft_bodies.clone(),
                        ccd_solver: CCDSolver::new(),
                    },
                    entities: self.entities.clone(),
                    extra: self.extra.clone(),
                }
            }
        }

        /// Joints, game bodies and forces (decisions 0310, 0311). The joints and bodies
        /// themselves live in `world`; these maps name them.
        #[derive(Serialize, Deserialize, Default, Clone)]
        pub struct Extra {
            /// Scene id of the entity with the `Joint` -> its Rapier joint.
            pub joints: BTreeMap<u64, ImpulseJointHandle>,
            /// A fixed body at the origin that joints to the world attach to.
            pub world_body: Option<RigidBodyHandle>,
            /// Game body key -> Rapier handles, in key order.
            pub game: BTreeMap<u64, Handles>,
            /// Forces were set last step: clear them before this one.
            pub forced: bool,
            /// What game bodies touched in the last step (an output, not state).
            #[serde(skip)]
            pub contacts: Vec<Contact>,
            /// Forces and impulses for the coming step, read from components just before it.
            #[serde(skip)]
            pub pushes: crate::Pushes,
            /// The tuning last applied to the solver (decision 0478).
            #[serde(skip)]
            pub tuned: Option<PhysicsTuning>,
        }

        /// Net force on a body, as a part of its weight, under which steady forces carry it: it
        /// floats or drifts, and is kept awake.
        const AFLOAT: f32 = 0.05;
        /// Change of the steady force on a sleeping body, as a part of its weight, that wakes it.
        const STIRRED: f32 = 0.02;
        /// Speed (metres a second, and radians a second) above which a body under a steady
        /// force is on its way and kept awake. The usual rules let a body slower than
        /// `PhysicsTuning`'s sleep speed fall asleep, which would stop one that a stream drags
        /// slowly along its bed; the solver's own creep in a heap at rest is far below this.
        const UNDER_WAY: f32 = 0.005;

        /// The sum of the steady forces and torques on scene body `id` (`list` in id order).
        fn steady_on(
            list: &[(u64, [f32; 3], [f32; 3])],
            id: Option<u64>,
        ) -> Option<([f32; 3], [f32; 3])> {
            let id = id?;
            let from = list.partition_point(|e| e.0 < id);
            let mut on = list[from..].iter().take_while(|e| e.0 == id);
            let first = on.next()?;
            Some(on.fold((first.1, first.2), |(f, t), e| {
                (
                    std::array::from_fn(|k| f[k] + e.1[k]),
                    std::array::from_fn(|k| t[k] + e.2[k]),
                )
            }))
        }

        /// Puts a body under this step's steady force (`BodyForces::steady`, decision 0895). One
        /// that the force carries or moves is kept awake. One held up by something else may fall asleep,
        /// and then keeps the very force it fell asleep under until the new one is a small part
        /// of its weight away from it, so slow changes add up and wake it too.
        fn rest_under(body: &mut RigidBody, force: [f32; 3], torque: [f32; 3], gravity: [f32; 3]) {
            let square = |v: [f32; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
            let weight = gravity.map(|g| g * body.mass() * body.gravity_scale());
            let within = |v: [f32; 3], part: f32| square(v) <= part * part * square(weight);
            let net = std::array::from_fn(|k| weight[k] + force[k]);
            // A sleeping body has no speed, so this only ever keeps one awake.
            let speed = square(conv::to3(body.linvel())).max(square(conv::angular_to3(body)));
            if within(net, AFLOAT) || speed > UNDER_WAY * UNDER_WAY {
                body.wake_up(true);
            } else if body.is_sleeping() {
                let held = conv::forces(body).0;
                if within(std::array::from_fn(|k| force[k] - held[k]), STIRRED) {
                    return;
                }
                body.wake_up(true);
            }
            conv::set_forces(body, force, torque);
        }

        /// A collider without `CollisionLayers` is on layer 1 and touches every layer
        /// (Unity's Default layer), so a query for other layers leaves it out.
        const DEFAULT_LAYERS: CollisionLayers = CollisionLayers {
            member: 1,
            collides_with: u32::MAX,
        };

        fn groups(l: CollisionLayers) -> InteractionGroups {
            InteractionGroups::new(
                Group::from_bits_truncate(l.member),
                Group::from_bits_truncate(l.collides_with),
                InteractionTestMode::And,
            )
        }

        /// How far below a character's feet physics looks for the ground it stands on
        /// (decision 0470): past Rapier's ground prediction (offset + 5 cm) so a character the
        /// controller calls grounded always finds what it stands on.
        const GROUND_PROBE: f32 = 0.1;

        /// How much deeper (m) a character's grown shape may reach into something its old
        /// shape already touched (decision 0358): float noise, not a real overlap.
        const SHAPE_SLACK: f32 = 1e-4;

        /// What a character stands on at the start of a step and how it moves during the step:
        /// a point at `p` goes to `next * cur⁻¹ * p` (decision 0470).
        struct Ground {
            /// Scene id, 0 for a game body.
            entity: u64,
            body: RigidBodyHandle,
            kinematic: bool,
            cur: Pose,
            next: Pose,
        }

        impl Ground {
            fn carry(&self, p: Vector) -> Vector {
                self.next
                    .transform_point(self.cur.inverse_transform_point(p))
            }
        }

        /// The body under a character, by a short shape cast down from its pose. Kinematic
        /// ground moves to the next pose already set this step; dynamic ground is taken to
        /// keep its velocity at the character for the step; fixed ground does not move.
        fn find_ground(
            pw: &PhysicsWorld,
            filter: QueryFilter,
            shape: &dyn Shape,
            pose: &Pose,
            up: Vector,
            dt: f32,
        ) -> Option<Ground> {
            let opts = conv::ShapeCastOptions {
                max_time_of_impact: GROUND_PROBE,
                target_distance: 0.0,
                stop_at_penetration: true,
                compute_impact_geometry_on_penetration: true,
            };
            let (handle, _) = pw.cast_shape(pose, -up, shape, opts, filter)?;
            let c = pw.colliders.get(handle)?;
            let entity = match crate::game::target(c.user_data) {
                Target::Entity(id) => id,
                Target::Body(_) => 0,
            };
            let body = c.parent()?;
            let b = pw.bodies.get(body)?;
            let cur = *b.position();
            let next = if b.is_kinematic() {
                *b.next_position()
            } else if b.is_dynamic() {
                let v = b.velocity_at_point(pose.translation);
                Pose::from_parts(cur.translation + v * dt, cur.rotation)
            } else {
                cur
            };
            Some(Ground {
                entity,
                body,
                kinematic: b.is_kinematic(),
                cur,
                next,
            })
        }

        /// A dynamic body's contact with a one-way collider counts when its normal is within
        /// this angle (radians) of the collider's front direction (decision 0472): 60 degrees,
        /// so a box landing on an edge is caught and one hitting a side passes.
        const ONE_WAY_ARC: f32 = std::f32::consts::FRAC_PI_3;

        /// How far a character's lowest point may be behind a one-way front face and still
        /// count as in front (metres): float noise, not a feel setting. A character resting
        /// on a platform floats the controller's offset (1 cm) above it.
        const ONE_WAY_SLOP: f32 = 0.005;

        /// The furthest any point of `shape` at `pose` reaches along `d`: exact for convex
        /// shapes, the bounding box's corner for meshes and compounds.
        fn reach(shape: &dyn Shape, pose: &Pose, d: Vector) -> f32 {
            match shape.as_support_map() {
                Some(m) => m.support_point(pose, d).dot(d),
                None => {
                    let b = shape.compute_aabb(pose);
                    (b.mins * d).max(b.maxs * d).element_sum()
                }
            }
        }

        /// A one-way collider's front direction in world space, if it is one-way.
        fn one_way_front(c: &Collider) -> Option<Vector> {
            let d = one_way_dir(c.user_data)?;
            Some(
                c.position()
                    .transform_vector(conv::vector(d))
                    .normalize_or_zero(),
            )
        }

        /// Whether a character (`shape` at `pose`) is wholly in front of a one-way collider,
        /// so it lands on it instead of passing through. Solid colliders always count.
        fn in_front(c: &Collider, shape: &dyn Shape, pose: &Pose) -> bool {
            let Some(d) = one_way_front(c) else {
                return true;
            };
            -reach(shape, pose, -d) >= reach(c.shape(), c.position(), d) - ONE_WAY_SLOP
        }

        /// Rapier's contact hook for one-way colliders (decision 0472). Called only for pairs
        /// where a collider has `MODIFY_SOLVER_CONTACTS`, which only one-way colliders set.
        /// Rapier's `update_as_oneway_platform` keeps a pass-through going until the bodies
        /// separate, in the contact's own user data (saved with the narrow phase).
        struct OneWayHooks;

        impl PhysicsHooks for OneWayHooks {
            fn modify_solver_contacts(&self, ctx: &mut ContactModificationContext) {
                let (Some(c1), Some(c2)) = (
                    ctx.colliders.get(ctx.collider1),
                    ctx.colliders.get(ctx.collider2),
                ) else {
                    return;
                };
                // The manifold's normal is in collider 1's space and points from 1 to 2.
                let allowed = if let Some(d) = one_way_dir(c1.user_data) {
                    conv::vector(d).normalize_or_zero()
                } else if let Some(front) = one_way_front(c2) {
                    c1.position().inverse_transform_vector(-front)
                } else {
                    return;
                };
                ctx.update_as_oneway_platform(allowed, ONE_WAY_ARC);
            }
        }

        /// What a character's queries see: not itself, not sensors, its layers, and the
        /// colliders `pass` accepts (one-way colliders, decision 0472).
        fn char_filter<'a>(
            me: RigidBodyHandle,
            layers: Option<CollisionLayers>,
            pass: &'a dyn Fn(ColliderHandle, &Collider) -> bool,
        ) -> QueryFilter<'a> {
            let filter = QueryFilter {
                predicate: Some(pass),
                ..QueryFilter::default()
            }
            .exclude_rigid_body(me)
            .exclude_sensors();
            match layers {
                Some(l) => filter.groups(groups(l)),
                None => filter,
            }
        }

        /// Whether a collider `filter` lets through is within the ground probe under a
        /// character (decision 0472).
        fn one_way_below(
            pw: &PhysicsWorld,
            filter: QueryFilter,
            shape: &dyn Shape,
            pose: &Pose,
            up: Vector,
        ) -> bool {
            let opts = conv::ShapeCastOptions {
                max_time_of_impact: GROUND_PROBE,
                target_distance: 0.0,
                stop_at_penetration: true,
                compute_impact_geometry_on_penetration: false,
            };
            pw.cast_shape(pose, -up, shape, opts, filter).is_some()
        }

        /// The push that brings a character back to the controller's usual gap from what it
        /// touches (decision 0718). Rapier's `move_shape` keeps that gap only for a character
        /// that starts outside it: one that starts inside it (spawned on the floor, or
        /// resting after a teleport) is let through by every downward step and sinks. Only
        /// fixed ground under it, closer than half of `gap`, counts: a character resting where
        /// the controller left it, or pushed against a wall or a box, gets a zero push, so recorded
        /// runs of such characters stay the same.
        fn lift_to_gap(
            pw: &PhysicsWorld,
            filter: QueryFilter,
            shape: &dyn Shape,
            pose: &Pose,
            up: Vector,
            gap: f32,
        ) -> Vector {
            let queries = pw.broad_phase.as_query_pipeline(
                pw.narrow_phase.query_dispatcher(),
                &pw.bodies,
                &pw.colliders,
                filter,
            );
            let aabb = shape.compute_aabb(pose).loosened(gap);
            let mut push = Vector::ZERO;
            for (_, c) in queries.intersect_aabb_conservative(aabb) {
                let pos12 = pose.inv_mul(c.position());
                let Ok(Some(contact)) = queries.dispatcher.contact(&pos12, shape, c.shape(), gap) else {
                    continue;
                };
                // Half the gap: a character resting where the controller left it sits at the
                // gap itself (within float noise), and must not be moved by this pass.
                if contact.dist < 0.5 * gap {
                    let fixed = c
                        .parent()
                        .and_then(|b| pw.bodies.get(b))
                        .is_some_and(|b| b.is_fixed());
                    // `normal1` is in the character's frame and points at the obstacle.
                    let n = pose.rotation * contact.normal1;
                    if !fixed || n.dot(up) > -0.7 {
                        continue;
                    }
                    // One contact per obstacle; the deepest along each axis wins by the
                    // largest push, so two floors do not add up.
                    let d = n * (gap - contact.dist);
                    if d.length_squared() > push.length_squared() {
                        push = d;
                    }
                }
            }
            -push
        }

        /// Turns the kinematic bodies a character's move can touch into fixed ones for that
        /// move (decision 0737): those at rest, and `rides`, the ground it rides. Characters
        /// (kinematic bodies too) are left as they are: one walking into another meets it as
        /// before. Returns each
        /// with its old type and velocity, for the caller to turn back after the move. The
        /// box searched is the shape's from `pose` to `pose` moved by `desired`, widened by
        /// the controller's ground prediction (its gap, 1 % of the height, plus 5 cm).
        fn still_kinematic(
            pw: &mut PhysicsWorld,
            entities: &BTreeMap<u64, Handles>,
            filter: QueryFilter,
            shape: &dyn Shape,
            pose: &Pose,
            desired: Vector,
            rides: Option<RigidBodyHandle>,
        ) -> Vec<(RigidBodyHandle, RigidBodyType, RigidBodyVelocity<f32>)> {
            let end = Pose::from_translation(desired) * *pose;
            let reach = 0.01 * shape.compute_local_aabb().extents().max_element() + 0.05;
            let aabb = shape
                .compute_aabb(pose)
                .merged(&shape.compute_aabb(&end))
                .loosened(reach);
            let mut found: Vec<RigidBodyHandle> = Vec::new();
            {
                let queries = pw.broad_phase.as_query_pipeline(
                    pw.narrow_phase.query_dispatcher(),
                    &pw.bodies,
                    &pw.colliders,
                    filter,
                );
                for (_, c) in queries.intersect_aabb_conservative(aabb) {
                    let Some(handle) = c.parent() else { continue };
                    let Some(b) = pw.bodies.get(handle) else { continue };
                    let character = match crate::game::target(c.user_data) {
                        Target::Entity(id) => entities.get(&id).is_some_and(|h| h.kind == 3),
                        Target::Body(_) => false,
                    };
                    if !character
                        && b.is_kinematic()
                        && (b.vels().is_zero() || rides == Some(handle))
                        && !found.contains(&handle)
                    {
                        found.push(handle);
                    }
                }
            }
            // The ridden ground is fixed even when no collider of it is in the box.
            if let Some(r) = rides
                && !found.contains(&r)
            {
                found.push(r);
            }
            found
                .into_iter()
                .map(|handle| {
                    let b = &mut pw.bodies[handle];
                    let old = (handle, b.body_type(), *b.vels());
                    b.set_body_type(RigidBodyType::Fixed, false);
                    old
                })
                .collect()
        }

        fn err(code: &'static str, id: u64, msg: String, fix: &str) -> Errors {
            Diagnostic::error(code, msg)
                .entity(id)
                .fix(fix.to_string())
                .into()
        }

        /// Builds the physics world from the scene's components (bodies in id order). Bodies
        /// whose collider names a game mesh that does not exist yet wait for it (`sync`).
        pub fn build(
            world: &mut World,
            ids: &BTreeMap<u64, Entity>,
            scene_dir: &Path,
            track: &mut BodyTracking,
        ) -> Result<State, Errors> {
            let mut state = State {
                world: PhysicsWorld::default(),
                entities: BTreeMap::new(),
                extra: Extra::default(),
            };
            // Parts join bodies, so every body is built first (decision 0475). Colliders that
            // are not parts keep their id order, as before parts existed.
            let mut parts = Vec::new();
            for (&id, &e) in ids {
                if is_part(world, ids, e) {
                    parts.push((id, e));
                    continue;
                }
                add(&mut state, world, ids, id, e, scene_dir, track)?;
            }
            for (id, e) in parts {
                add(&mut state, world, ids, id, e, scene_dir, track)?;
            }
            Ok(state)
        }

        /// A paused tick (decision 0357): every dynamic or kinematic body whose `Transform`
        /// was moved (a live hand carries it) is put there now, turned as well, without a
        /// step and with its velocities kept. Untouched bodies compare equal bit for bit and
        /// are left alone, so a pause that moves nothing changes nothing.
        pub fn place_moved(state: &mut State, world: &World, ids: &BTreeMap<u64, Entity>) {
            for (&id, h) in &state.entities {
                if h.kind != 0 && h.kind != 2 {
                    continue;
                }
                let Some(&e) = ids.get(&id) else { continue };
                let Some(t) = world.get::<Transform>(e) else { continue };
                let want = conv::pose(
                    [t.translation.x, t.translation.y, t.translation.z],
                    [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
                );
                let body = &mut state.world.bodies[h.body];
                let (tr, rot) = conv::from_pose(body.position());
                let now = conv::pose(tr, rot);
                if now != want {
                    body.set_position(want, true);
                }
            }
        }

        /// Follows entities spawned or despawned since the last tick (scripts do this):
        /// bodies of entities that are gone are removed, new entities with a `Collider` get
        /// a body, both in id order, and colliders built from a game mesh that was stored
        /// again get the new shape. Returns the diagnostics of new entities that cannot get
        /// a body; `track.failed` keeps them from being retried every tick.
        pub fn sync(
            state: &mut State,
            world: &World,
            ids: &BTreeMap<u64, Entity>,
            scene_dir: &Path,
            track: &mut BodyTracking,
        ) -> Vec<Errors> {
            let gone: Vec<u64> = state
                .entities
                .keys()
                .filter(|id| !ids.contains_key(id))
                .copied()
                .collect();
            for id in gone {
                if let Some(h) = state.entities.remove(&id) {
                    unbuild(&mut state.world, &h);
                }
                track.meshes.remove(&id);
                track.shapes.remove(&id);
            }
            relink(state, world, ids, track);
            track.failed.retain(|id| ids.contains_key(id));
            let mut errors = Vec::new();
            let mut parts = Vec::new();
            for (&id, &e) in ids {
                if state.entities.contains_key(&id) || track.failed.contains(&id) {
                    continue;
                }
                if world.get::<ColliderComp>(e).is_none() && world.get::<BodyComp>(e).is_none() {
                    continue;
                }
                if is_part(world, ids, e) {
                    parts.push((id, e));
                    continue;
                }
                if let Err(err) = add(state, world, ids, id, e, scene_dir, track) {
                    track.failed.insert(id);
                    errors.push(err);
                }
            }
            for (id, e) in parts {
                if let Err(err) = add(state, world, ids, id, e, scene_dir, track) {
                    track.failed.insert(id);
                    errors.push(err);
                }
            }
            if let Some(meshes) = world.get_resource::<GameMeshes>() {
                remesh(state, world, ids, scene_dir, meshes, track, &mut errors);
            }
            errors
        }

        /// Builds the bodies of `ids` again from their components after a live edit changed
        /// them (decision 0350): their bodies and every joint that touches them go, then each
        /// entity of `found` (the ones not off) gets a body as at load. Joints come back at the
        /// next tick's `sync_joints`. A body that cannot be built is refused, as at load.
        pub fn rebuild(
            state: &mut State,
            world: &World,
            all: &BTreeMap<u64, Entity>,
            found: &BTreeMap<u64, Entity>,
            ids: &[u64],
            scene_dir: &Path,
            track: &mut BodyTracking,
        ) -> Result<(), Errors> {
            let joints: Vec<u64> = state
                .extra
                .joints
                .keys()
                .filter(|j| ids.contains(j) || track.joints.get(j).is_some_and(|t| ids.contains(&t.other)))
                .copied()
                .collect();
            for j in joints {
                if let Some(h) = state.extra.joints.remove(&j) {
                    state.world.remove_impulse_joint(h);
                }
                track.joints.remove(&j);
            }
            for id in ids {
                if let Some(h) = state.entities.remove(id) {
                    unbuild(&mut state.world, &h);
                }
                track.meshes.remove(id);
                track.shapes.remove(id);
                track.failed.remove(id);
            }
            // Parts of a body built again lost their colliders with it: they join again too.
            let mut again: BTreeMap<u64, Entity> = found.clone();
            for id in drop_orphans(state) {
                if let Some(&e) = all.get(&id) {
                    again.insert(id, e);
                }
            }
            let (parts, rest): (Vec<_>, Vec<_>) = again.iter().partition(|(_, e)| is_part(world, all, **e));
            for (&id, &e) in rest.into_iter().chain(parts) {
                add(state, world, all, id, e, scene_dir, track)?;
            }
            Ok(())
        }

        /// Removes what `h` built: a part's collider, or a body with its colliders.
        fn unbuild(pw: &mut PhysicsWorld, h: &Handles) {
            if h.kind == PART {
                pw.remove_collider(h.collider);
            } else {
                pw.remove_body(h.body);
            }
        }

        /// Whether a collider on `e` joins a body above it (decision 0475).
        fn is_part(world: &World, ids: &BTreeMap<u64, Entity>, e: Entity) -> bool {
            world.get::<ColliderComp>(e).is_some()
                && world.get::<CharacterController>(e).is_none()
                && crate::shapes::part_of(world, ids, e).is_some()
        }

        /// Forgets parts whose collider went with their body (the body was removed or built
        /// again); returns their ids in order, so they can join again.
        fn drop_orphans(state: &mut State) -> Vec<u64> {
            let gone: Vec<u64> = state
                .entities
                .iter()
                .filter(|(_, h)| h.kind == PART && state.world.colliders.get(h.collider).is_none())
                .map(|(id, _)| *id)
                .collect();
            for id in &gone {
                state.entities.remove(id);
            }
            gone
        }

        /// Follows `ChildOf` changes made at run time (decision 0475): a part whose chain now
        /// leads to another body or another place, a part with no body above it any more, and
        /// a collider that now has a body above it lose what was built for them, so `sync`
        /// builds them again this tick. Parts of removed bodies are forgotten likewise. A
        /// world without parts and without a child collider under a body changes nothing.
        fn relink(state: &mut State, world: &World, ids: &BTreeMap<u64, Entity>, track: &mut BodyTracking) {
            drop_orphans(state);
            let mut stale = Vec::new();
            for (&id, h) in &state.entities {
                if h.kind == 0 || h.kind == 3 {
                    continue;
                }
                let Some(&e) = ids.get(&id) else { continue };
                if h.kind != PART && world.get::<engine_core::hierarchy::ChildOf>(e).is_none() {
                    continue;
                }
                if world.get::<ColliderComp>(e).is_none() {
                    continue;
                }
                let want = crate::shapes::part_of(world, ids, e);
                let same = match (&want, h.kind == PART) {
                    (None, false) => true,
                    (Some((owner, p)), true) => {
                        let local = conv::pose(p.translation, p.rotation);
                        state.entities.get(owner).is_some_and(|o| o.body == h.body)
                            && state
                                .world
                                .colliders
                                .get(h.collider)
                                .and_then(|c| c.position_wrt_parent())
                                .is_some_and(|at| *at == local)
                    }
                    _ => false,
                };
                if !same {
                    stale.push(id);
                }
            }
            for id in stale {
                if let Some(h) = state.entities.remove(&id) {
                    unbuild(&mut state.world, &h);
                }
                track.meshes.remove(&id);
                track.failed.remove(&id);
            }
        }

        /// Gives colliders built from a game mesh the mesh's current shape when it was stored
        /// again since they were built. A removed mesh leaves the last shape in place.
        fn remesh(
            state: &mut State,
            world: &World,
            ids: &BTreeMap<u64, Entity>,
            scene_dir: &Path,
            meshes: &GameMeshes,
            track: &mut BodyTracking,
            errors: &mut Vec<Errors>,
        ) {
            let current = |id: &u64| {
                let e = *ids.get(id)?;
                let c = world.get::<ColliderComp>(e)?;
                Some((e, c, meshes.version(c.shape.game_mesh()?)?))
            };
            // After a snapshot restore the saved shapes are the built ones: take the versions
            // as they are now instead of rebuilding (a rebuild could reorder contact pairs).
            if track.adopt {
                track.adopt = false;
                for id in state.entities.keys() {
                    if let Some((_, _, v)) = current(id) {
                        track.meshes.insert(*id, v);
                    }
                }
                return;
            }
            let mut changed = false;
            for (id, built) in track.meshes.iter_mut() {
                let (Some((e, c, v)), Some(h)) = (current(id), state.entities.get(id)) else {
                    continue;
                };
                if v == *built {
                    continue;
                }
                *built = v;
                let t = world.get::<Transform>(e).copied().unwrap_or_default();
                match conv::shape(
                    &c.shape,
                    [t.scale.x, t.scale.y, t.scale.z],
                    scene_dir,
                    Some(meshes),
                ) {
                    Ok(b) => {
                        if let Some(col) = state.world.colliders.get_mut(h.collider) {
                            conv::reshape(col, b.shape, c.density);
                            changed = true;
                        }
                    }
                    Err(m) => errors.push(
                        Diagnostic::error(crate::codes::SHAPE, m)
                            .entity(*id)
                            .component("Collider")
                            .into(),
                    ),
                }
            }
            // Bodies asleep on the old surface would float over a dug hole: wake them all
            // once (mesh changes are rare, edits to terrain at most).
            if changed {
                state.world.wake_up_all(true);
            }
        }

        /// Colliders built from a model file that `changed` touches get the file's new shape
        /// (asset hot reload, decision 0540). A file that fails keeps the old shape; the
        /// errors are returned. Bodies wake, as after a game mesh change.
        pub fn reshape(
            state: &mut State,
            world: &World,
            ids: &BTreeMap<u64, Entity>,
            scene_dir: &Path,
            changed: &engine_core::reload::AssetChanges,
        ) -> Vec<Diagnostic> {
            let mut errors = Vec::new();
            let mut done = false;
            for (id, h) in &state.entities {
                let Some(c) = ids.get(id).and_then(|e| world.get::<ColliderComp>(*e)) else {
                    continue;
                };
                let model = match &c.shape {
                    ColliderShape::ConvexHull { model } | ColliderShape::TriMesh { model } => model,
                    _ => continue,
                };
                if c.shape.game_mesh().is_some() || !changed.reloads_model(model) {
                    continue;
                }
                let t = ids
                    .get(id)
                    .and_then(|e| world.get::<Transform>(*e))
                    .copied()
                    .unwrap_or_default();
                match conv::shape(&c.shape, [t.scale.x, t.scale.y, t.scale.z], scene_dir, None) {
                    Ok(b) => {
                        if let Some(col) = state.world.colliders.get_mut(h.collider) {
                            conv::reshape(col, b.shape, c.density);
                            done = true;
                        }
                    }
                    Err(m) => errors.push(
                        Diagnostic::error(crate::codes::SHAPE, m)
                            .entity(*id)
                            .component("Collider")
                            .fix("fix the model file; the old shape stays in use"),
                    ),
                }
            }
            if done {
                state.world.wake_up_all(true);
            }
            errors
        }

        /// Characters whose `Collider` shape differs from the one their body has take the new
        /// shape now, in place (decision 0358): the collider keeps its handle (`set_shape`),
        /// so no contact pair is removed or reordered, and the body moves along the shape's
        /// own up by the change of its lowest point, so the feet stay where they were. A
        /// shape that reaches out of the old one's box is refused while it would overlap a
        /// solid collider on the character's layers (one-way colliders and sensors do not
        /// count) that the old shape does not touch, or touches less deep (the ground under
        /// the feet): the body keeps its shape, the component is set back to it and
        /// `SHAPE_REFUSED` is logged. A shape that cannot be built is set back with a
        /// `physics_error`. An unchanged character costs one comparison.
        pub fn follow_shapes(
            state: &mut State,
            world: &mut World,
            ids: &BTreeMap<u64, Entity>,
            scene_dir: &Path,
            track: &mut BodyTracking,
            tick: u64,
        ) {
            let State {
                world: pw, entities, ..
            } = state;
            let mut log: Vec<(&'static str, u64, Option<u64>, serde_json::Value)> = Vec::new();
            for (&id, h) in entities.iter() {
                if h.kind != 3 {
                    continue;
                }
                let Some(&e) = ids.get(&id) else { continue };
                let Some(c) = world.get::<ColliderComp>(e) else {
                    continue;
                };
                let want = match track.shapes.get(&id) {
                    // Not followed yet (restored, or a new group's world): the component is
                    // what the body has, since every step leaves them equal.
                    None => {
                        track.shapes.insert(id, c.shape.clone());
                        continue;
                    }
                    Some(built) if *built == c.shape => continue,
                    // Kept as the built shape below, or as the shape to set back.
                    Some(_) => c.shape.clone(),
                };
                let t = world.get::<Transform>(e).copied().unwrap_or_default();
                let made = conv::shape(
                    &want,
                    [t.scale.x, t.scale.y, t.scale.z],
                    scene_dir,
                    world.get_resource::<GameMeshes>(),
                );
                let shape = match made {
                    Ok(b) => b.shape,
                    Err(m) => {
                        let fix = serde_json::json!({ "code": crate::codes::SHAPE, "message": m });
                        log.push(("physics_error", id, None, fix));
                        set_back(world, e, track.shapes.get(&id));
                        continue;
                    }
                };
                let Some(col) = pw.colliders.get(h.collider) else {
                    continue;
                };
                let body = *pw.bodies[h.body].position();
                let local = col.position_wrt_parent().copied();
                let at = |p: Pose| match &local {
                    Some(l) => p * *l,
                    None => p,
                };
                let old_pose = at(body);
                let low = col.shape().compute_local_aabb().mins.y - shape.compute_local_aabb().mins.y;
                let lift = (old_pose.rotation * Vector::Y) * low;
                let moved = Pose::from_translation(lift) * body;
                let new_pose = at(moved);
                let grows = !col
                    .shape()
                    .compute_aabb(&old_pose)
                    .contains(&shape.compute_aabb(&new_pose));
                if grows {
                    let layers = world.get::<CollisionLayers>(e).copied();
                    let solid = |_: ColliderHandle, c: &Collider| c.user_data & ONE_WAY_BIT == 0;
                    let dispatcher = pw.narrow_phase.query_dispatcher();
                    // Signed distance (negative: depth) from a shape at `at` to `c`; `None`
                    // when apart.
                    let dist = |s: &dyn Shape, at: &Pose, c: &Collider| {
                        dispatcher
                            .contact(&at.inv_mul(c.position()), s, c.shape(), 0.0)
                            .ok()
                            .flatten()
                            .map(|k| k.dist)
                    };
                    let mut hit = false;
                    let mut first: Option<u64> = None;
                    for (_, c) in pw.intersect_shape(new_pose, shape.as_ref(), char_filter(h.body, layers, &solid)) {
                        // What the feet already touch (the ground, within float noise: the
                        // feet stay) is in the way only where the new shape goes deeper.
                        let now = dist(col.shape(), &old_pose, c).unwrap_or(f32::INFINITY);
                        let then = dist(shape.as_ref(), &new_pose, c).unwrap_or(0.0);
                        if then >= now - SHAPE_SLACK {
                            continue;
                        }
                        hit = true;
                        if let Target::Entity(o) = crate::game::target(c.user_data) {
                            first = Some(first.map_or(o, |f| f.min(o)));
                        }
                    }
                    if hit {
                        log.push((crate::SHAPE_REFUSED, id, first, serde_json::Value::Null));
                        set_back(world, e, track.shapes.get(&id));
                        continue;
                    }
                }
                let col = &mut pw.colliders[h.collider];
                col.set_shape(shape);
                // Queries before the step (other characters' moves) see it where it is now.
                col.set_position(new_pose);
                pw.bodies[h.body].set_translation(moved.translation, true);
                // The body's Transform follows, so the step does not take the move for a
                // script's teleport.
                if let Some(mut tf) = world.get_mut::<Transform>(e) {
                    let p = conv::to3(moved.translation);
                    tf.translation.x = p[0];
                    tf.translation.y = p[1];
                    if conv::DIM == 3 {
                        tf.translation.z = p[2];
                    }
                }
                track.shapes.insert(id, want);
            }
            if !log.is_empty()
                && let Some(mut events) = world.get_resource_mut::<EventLog>()
            {
                for (kind, a, b, detail) in log {
                    events.push(tick, kind, Some(a), b, detail);
                }
            }
        }

        /// Sets a character's `Collider` shape back to the one its body has (decision 0358).
        fn set_back(world: &mut World, e: Entity, built: Option<&ColliderShape>) {
            if let (Some(b), Some(mut c)) = (built, world.get_mut::<ColliderComp>(e)) {
                c.shape = b.clone();
            }
        }

        /// Adds the body and collider of one entity, if it has a `Collider` (and, for a game
        /// mesh shape, once the mesh exists).
        fn add(
            state: &mut State,
            world: &World,
            ids: &BTreeMap<u64, Entity>,
            id: u64,
            e: Entity,
            scene_dir: &Path,
            track: &mut BodyTracking,
        ) -> Result<(), Errors> {
            {
                let Some(collider) = world.get::<ColliderComp>(e).cloned() else {
                    if world.get::<BodyComp>(e).is_some() && has_parts(world, ids, id) {
                        return add_bare_body(state, world, id, e);
                    }
                    if world.get::<BodyComp>(e).is_some() {
                        return Err(err(
                            crate::codes::MISSING,
                            id,
                            format!("entity {id} has a RigidBody but no Collider"),
                            "add a Collider component",
                        ));
                    }
                    return Ok(());
                };
                if world.get::<Position>(e).is_some() {
                    return Err(err(
                        crate::codes::POSITION,
                        id,
                        format!("entity {id} has both a physics body and Position"),
                        "remove Position: physics moves the entity's Transform",
                    ));
                }
                let meshes = world.get_resource::<GameMeshes>();
                let mesh_version = match collider.shape.game_mesh() {
                    Some(name) if conv::DIM == 3 || matches!(collider.shape, ColliderShape::HeightField { .. }) => match meshes.and_then(|m| m.version(name)) {
                        Some(v) => Some(v),
                        // A module often stores its meshes after physics has loaded: wait,
                        // and try again next tick.
                        None => return Ok(()),
                    },
                    _ => None,
                };
                let character = world.get::<CharacterController>(e).is_some();
                if !character && let Some((owner, at)) = crate::shapes::part_of(world, ids, e) {
                    return add_part(state, world, id, e, owner, &at, &collider, scene_dir, meshes, mesh_version, track);
                }
                let t = world.get::<Transform>(e).copied().unwrap_or_default();
                let tr = [t.translation.x, t.translation.y, t.translation.z];
                let rot = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
                let scale = [t.scale.x, t.scale.y, t.scale.z];
                let comp = world.get::<BodyComp>(e).copied();
                // A child (decision 0272) is placed by its parent every tick, so physics
                // cannot also move it; a bare collider on a child follows it as a kinematic body.
                let child = world
                    .get::<engine_core::hierarchy::ChildOf>(e)
                    .is_some();
                let kind = match (character, comp.map(|b| b.kind)) {
                    (true, _) => 3,
                    (false, Some(BodyKind::Dynamic)) => 0,
                    (false, Some(BodyKind::Kinematic)) => 2,
                    (false, None) if child => 2,
                    (false, Some(BodyKind::Fixed)) | (false, None) => 1,
                };
                if child && (kind == 0 || kind == 3) {
                    return Err(err(
                        crate::codes::CHILD,
                        id,
                        format!("entity {id} has ChildOf and a dynamic body or character controller"),
                        "remove ChildOf, or make the RigidBody Kinematic: a child is placed by its parent",
                    ));
                }
                let mut b = match kind {
                    0 => RigidBodyBuilder::dynamic(),
                    1 => RigidBodyBuilder::fixed(),
                    _ => RigidBodyBuilder::kinematic_position_based(),
                }
                .pose(conv::pose(tr, rot))
                .user_data(id as u128);
                if let Some(c) = comp {
                    b = b
                        .linear_damping(c.linear_damping)
                        .angular_damping(c.angular_damping)
                        .gravity_scale(c.gravity_scale);
                    if c.lock_rotations || character {
                        b = b.lock_rotations();
                    }
                }
                if let Some(v) = world.get::<Velocity>(e) {
                    b = b.linvel(conv::vector([v.x, v.y, v.z]));
                }
                if let Some(w) = world.get::<AngularVelocity>(e) {
                    b = b.angvel(conv::angular([w.x, w.y, w.z]));
                }
                if kind == 0
                    && world
                        .get::<ContinuousCollision>(e)
                        .is_some_and(|c| c.enabled)
                {
                    b = b.ccd_enabled(true);
                }
                if kind == 0 {
                    no_dynamic_height_field(&collider.shape, id)?;
                }
                let shape = conv::shape(&collider.shape, scale, scene_dir, meshes).map_err(|m| {
                    Errors::from(
                        Diagnostic::error(crate::codes::SHAPE, m)
                            .entity(id)
                            .component("Collider"),
                    )
                })?;
                let mut c = surface(shape, &collider, world, e, id);
                // A `ColliderOffset` (decision 0475) moves the collider on its body; without
                // one the builder is left exactly as before.
                if let Some(at) = crate::shapes::offset_only(world, e, t.scale) {
                    c = c.position(conv::pose(at.translation, at.rotation));
                }
                // A character's shape follows its `Collider` from here (decision 0358).
                if character {
                    track.shapes.insert(id, collider.shape);
                }
                let (body, collider) = state.world.insert(b, c);
                if let Some(v) = mesh_version {
                    track.meshes.insert(id, v);
                }
                state.entities.insert(
                    id,
                    Handles {
                        body,
                        collider,
                        kind,
                    },
                );
            }
            Ok(())
        }

        /// The collider builder with the `Collider`'s surface, events, one-way and layers.
        fn surface(shape: ColliderBuilder, collider: &ColliderComp, world: &World, e: Entity, id: u64) -> ColliderBuilder {
                let mut c = conv::weigh(shape, collider.density, None)
                    .friction(collider.friction)
                    .restitution(collider.restitution)
                    .sensor(collider.sensor)
                    .active_events(ActiveEvents::COLLISION_EVENTS)
                    .user_data(id as u128);
                // Sensors report every body type, so characters (kinematic) and fixed or
                // kinematic pickups trigger them; solid pairs keep Rapier's default.
                if collider.sensor {
                    c = c.active_collision_types(ActiveCollisionTypes::all());
                }
                if let Some(o) = world.get::<OneWay>(e) {
                    c = c
                        .user_data(id as u128 | one_way_bits([o.direction.x, o.direction.y, o.direction.z]))
                        .active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
                }
                c.collision_groups(groups(
                    world
                        .get::<CollisionLayers>(e)
                        .copied()
                        .unwrap_or(DEFAULT_LAYERS),
                ))
        }

        /// A height field has no volume, so it has no mass to move by: refused on dynamic
        /// bodies, whose mass would be zero.
        fn no_dynamic_height_field(shape: &ColliderShape, id: u64) -> Result<(), Errors> {
            if matches!(shape, ColliderShape::HeightField { .. }) {
                return Err(err(
                    crate::codes::SHAPE,
                    id,
                    format!("entity {id} has a HeightField on a dynamic body"),
                    "make the body Fixed or Kinematic: a height field has no volume to weigh",
                ));
            }
            Ok(())
        }

        /// Whether some collider below `id` would join its body as a part (decision 0475).
        /// Only asked for a `RigidBody` without its own `Collider`, so it costs nothing in
        /// scenes without such bodies.
        fn has_parts(world: &World, ids: &BTreeMap<u64, Entity>, id: u64) -> bool {
            ids.values().any(|&p| {
                world.get::<ColliderComp>(p).is_some()
                    && world.get::<CharacterController>(p).is_none()
                    && crate::shapes::part_of(world, ids, p).is_some_and(|(owner, _)| owner == id)
            })
        }

        /// A body whose colliders are all parts on entities below it (decision 0475).
        fn add_bare_body(state: &mut State, world: &World, id: u64, e: Entity) -> Result<(), Errors> {
            if world.get::<Position>(e).is_some() {
                return Err(err(
                    crate::codes::POSITION,
                    id,
                    format!("entity {id} has both a physics body and Position"),
                    "remove Position: physics moves the entity's Transform",
                ));
            }
            let Some(comp) = world.get::<BodyComp>(e).copied() else {
                return Ok(());
            };
            let child = world.get::<engine_core::hierarchy::ChildOf>(e).is_some();
            let kind = match comp.kind {
                BodyKind::Dynamic => 0,
                BodyKind::Fixed => 1,
                BodyKind::Kinematic => 2,
            };
            if child && kind == 0 {
                return Err(err(
                    crate::codes::CHILD,
                    id,
                    format!("entity {id} has ChildOf and a dynamic body"),
                    "remove ChildOf, or make the RigidBody Kinematic: a child is placed by its parent",
                ));
            }
            let t = world.get::<Transform>(e).copied().unwrap_or_default();
            let mut b = match kind {
                0 => RigidBodyBuilder::dynamic(),
                1 => RigidBodyBuilder::fixed(),
                _ => RigidBodyBuilder::kinematic_position_based(),
            }
            .pose(conv::pose(
                [t.translation.x, t.translation.y, t.translation.z],
                [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
            ))
            .linear_damping(comp.linear_damping)
            .angular_damping(comp.angular_damping)
            .gravity_scale(comp.gravity_scale)
            .user_data(id as u128);
            if comp.lock_rotations {
                b = b.lock_rotations();
            }
            if let Some(v) = world.get::<Velocity>(e) {
                b = b.linvel(conv::vector([v.x, v.y, v.z]));
            }
            if let Some(w) = world.get::<AngularVelocity>(e) {
                b = b.angvel(conv::angular([w.x, w.y, w.z]));
            }
            if kind == 0 && world.get::<ContinuousCollision>(e).is_some_and(|c| c.enabled) {
                b = b.ccd_enabled(true);
            }
            let body = state.world.insert_body(b);
            state.entities.insert(
                id,
                Handles {
                    body,
                    collider: ColliderHandle::invalid(),
                    kind,
                },
            );
            Ok(())
        }

        /// The collider of `id` as a part of `owner`'s body, at `at` on it (decision 0475).
        /// Waits (adds nothing) while the owner has no body yet; a later `sync` adds it.
        #[allow(clippy::too_many_arguments)]
        fn add_part(
            state: &mut State,
            world: &World,
            id: u64,
            e: Entity,
            owner: u64,
            at: &crate::shapes::Placement,
            collider: &ColliderComp,
            scene_dir: &Path,
            meshes: Option<&GameMeshes>,
            mesh_version: Option<u64>,
            track: &mut BodyTracking,
        ) -> Result<(), Errors> {
            let Some(o) = state.entities.get(&owner).copied() else {
                return Ok(());
            };
            if o.kind == 3 || o.kind == PART {
                return Ok(());
            }
            if o.kind == 0 {
                no_dynamic_height_field(&collider.shape, id)?;
            }
            let shape = conv::shape(&collider.shape, at.scale, scene_dir, meshes).map_err(|m| {
                Errors::from(
                    Diagnostic::error(crate::codes::SHAPE, m)
                        .entity(id)
                        .component("Collider"),
                )
            })?;
            let c = surface(shape, collider, world, e, id).position(conv::pose(at.translation, at.rotation));
            let handle = state.world.insert_collider(c, Some(o.body));
            if let Some(v) = mesh_version {
                track.meshes.insert(id, v);
            }
            state.entities.insert(
                id,
                Handles {
                    body: o.body,
                    collider: handle,
                    kind: PART,
                },
            );
            Ok(())
        }

        /// Puts the scene's `PhysicsTuning` (decision 0478) into Rapier: the solver numbers
        /// when the tuning changed, the sleep numbers on every dynamic body that does not
        /// have them yet. That is looked at every step, so a body that was added or turned
        /// dynamic gets them whatever the body count did, and a restored world gets them at
        /// the same step as the straight run. A scene without the resource is never touched;
        /// one that loses it goes back to Rapier's numbers.
        fn tune(state: &mut State, world: &World) {
            let want = world.get_resource::<PhysicsTuning>().copied();
            let before = state.extra.tuned;
            if want.is_none() && before.is_none() {
                return;
            }
            let t = want.unwrap_or_default();
            if want != before {
                state.extra.tuned = want;
                let p = &mut state.world.integration_parameters;
                p.num_solver_iterations = t.substeps as usize;
                p.num_internal_pgs_iterations = t.pgs_iterations as usize;
            }
            for (_, body) in state.world.bodies.iter_mut() {
                if !body.is_dynamic() {
                    continue;
                }
                let a = body.activation();
                let set = a.normalized_linear_threshold == t.sleep_speed
                    && a.angular_threshold == t.sleep_spin
                    && a.time_until_sleep == t.sleep_time;
                if !set {
                    let a = body.activation_mut();
                    a.normalized_linear_threshold = t.sleep_speed;
                    a.angular_threshold = t.sleep_spin;
                    a.time_until_sleep = t.sleep_time;
                }
            }
        }

        /// The numbers the world steps with now (`observe_physics`).
        pub fn applied(state: &State) -> crate::observe::Applied {
            let p = &state.world.integration_parameters;
            let a = state
                .world
                .bodies
                .iter()
                .find(|(_, b)| b.is_dynamic())
                .map(|(_, b)| *b.activation());
            let d = PhysicsTuning::default();
            crate::observe::Applied {
                substeps: p.num_solver_iterations as u32,
                pgs_iterations: p.num_internal_pgs_iterations as u32,
                sleep_speed: a.map_or(d.sleep_speed, |a| a.normalized_linear_threshold),
                sleep_time: a.map_or(d.sleep_time, |a| a.time_until_sleep),
            }
        }

        /// Counts of bodies, islands, contacts and joints and the `top` costliest bodies.
        pub fn stats(state: &State, top: usize) -> crate::observe::PhysicsStats {
            use crate::observe::{BodyLoad, PhysicsStats};
            let pw = &state.world;
            // Body handle -> (id, game body?, index into `loads`).
            let mut named: BTreeMap<(u32, u32), usize> = BTreeMap::new();
            let mut loads: Vec<BodyLoad> = Vec::new();
            let mut add = |h: &Handles, id: u64, game: bool| {
                if h.kind == PART || !pw.bodies.contains(h.body) {
                    return;
                }
                named.insert(h.body.into_raw_parts(), loads.len());
                loads.push(BodyLoad {
                    id,
                    game,
                    awake: !pw.bodies[h.body].is_sleeping(),
                    pairs: 0,
                    points: 0,
                    joints: 0,
                });
            };
            for (&id, h) in &state.entities {
                add(h, id, false);
            }
            for (&key, h) in &state.extra.game {
                add(h, key, true);
            }
            let mut out = PhysicsStats {
                two_d: conv::DIM == 2,
                ..PhysicsStats::default()
            };
            let mut islands = std::collections::BTreeSet::new();
            let mut awake_islands = std::collections::BTreeSet::new();
            for (h, b) in pw.bodies.iter() {
                if b.is_dynamic() {
                    out.dynamic += 1;
                    let awake = !b.is_sleeping();
                    out.awake += u32::from(awake);
                    if let Some(i) = pw.islands.persistent_island_of(&pw.bodies, h) {
                        islands.insert(i);
                        if awake {
                            awake_islands.insert(i);
                        }
                    }
                } else if b.is_fixed() {
                    // The anchor joints to the world hang from is not a scene body.
                    if state.extra.world_body != Some(h) {
                        out.fixed += 1;
                    }
                } else {
                    out.kinematic += 1;
                }
            }
            out.islands = islands.len() as u32;
            out.awake_islands = awake_islands.len() as u32;
            let owner = |c: ColliderHandle| {
                pw.colliders
                    .get(c)
                    .and_then(|c| c.parent())
                    .and_then(|b| named.get(&b.into_raw_parts()).copied())
            };
            for pair in pw.narrow_phase.contact_pairs() {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let points: u32 = pair
                    .solver_manifolds()
                    .iter()
                    .map(|m| m.data.solver_contacts.len() as u32)
                    .sum();
                out.pairs += 1;
                out.points += points;
                for c in [pair.collider1, pair.collider2] {
                    if let Some(i) = owner(c) {
                        loads[i].pairs += 1;
                        loads[i].points += points;
                    }
                }
            }
            for (_, j) in pw.impulse_joints.iter() {
                out.joints += 1;
                for b in [j.body1(), j.body2()] {
                    if let Some(&i) = named.get(&b.into_raw_parts()) {
                        loads[i].joints += 1;
                    }
                }
            }
            out.top = crate::observe::keep_top(loads, top);
            out
        }

        /// `KinematicHold` (decision 0461): a dynamic body that gained it is moved like a
        /// kinematic one from this step on; one that lost it is dynamic again, starting from
        /// its `Transform` (where the hold put it) with the speed the held moves gave it.
        /// Only bodies whose `RigidBody` says `Dynamic` change, so nothing else is visited
        /// but held bodies and kinematic ones.
        fn hold(state: &mut State, world: &mut World, ids: &BTreeMap<u64, Entity>) {
            // Without any `KinematicHold` the list is empty and building the query (it
            // allocates) is skipped; the walk below still frees bodies that lost theirs.
            let mut held: Vec<u64> = if engine_core::present::any::<engine_core::spatial::KinematicHold>(world) {
                world
                    .query_filtered::<&engine_core::scene::SceneId, bevy_ecs::query::With<engine_core::spatial::KinematicHold>>()
                    .iter(world)
                    .map(|id| id.0)
                    .collect()
            } else {
                Vec::new()
            };
            held.sort_unstable();
            let pw = &mut state.world;
            for (&id, h) in state.entities.iter_mut() {
                if h.kind != 0 && h.kind != 2 {
                    continue;
                }
                let is_held = held.binary_search(&id).is_ok();
                // Dynamic bodies not held are the common case: nothing to do.
                if h.kind == 0 && !is_held {
                    continue;
                }
                let Some(&e) = ids.get(&id) else { continue };
                if world.get::<BodyComp>(e).map(|b| b.kind) != Some(BodyKind::Dynamic) {
                    continue;
                }
                let body = &mut pw.bodies[h.body];
                if is_held && h.kind == 0 {
                    body.set_body_type(RigidBodyType::KinematicPositionBased, true);
                    h.kind = 2;
                } else if !is_held && h.kind == 2 {
                    let t = world.get::<Transform>(e).copied().unwrap_or_default();
                    body.set_body_type(RigidBodyType::Dynamic, true);
                    body.set_position(
                        conv::pose(
                            [t.translation.x, t.translation.y, t.translation.z],
                            [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
                        ),
                        true,
                    );
                    h.kind = 0;
                }
            }
        }

        /// One fixed tick: kinematic targets, character controllers, the step, events, write-back.
        pub fn tick(
            state: &mut State,
            world: &mut World,
            ids: &BTreeMap<u64, Entity>,
            actions: &ActionState,
            dt: f32,
            gravity: [f32; 3],
            tick: u64,
        ) {
            let pushes = std::mem::take(&mut state.extra.pushes);
            let pw = &mut state.world;
            pw.integration_parameters.dt = dt;
            pw.gravity = conv::vector(gravity);
            tune(state, world);
            hold(state, world, ids);
            let pw = &mut state.world;
            let mut log: Vec<(&'static str, u64, Option<u64>)> = Vec::new();
            // Point gravity (decision 0230): empty unless the scene has a GravityWell.
            let wells = if conv::DIM == 3 {
                crate::planet::wells(world)
            } else {
                Vec::new()
            };

            // A script that set a dynamic body's Velocity or AngularVelocity since the last
            // write-back (a throw, a held object moved by velocity) sets the body's velocity.
            // Checked before character controllers run, so their pushes this tick stay.
            for (&id, h) in &state.entities {
                if h.kind != 0 {
                    continue;
                }
                let Some(&e) = ids.get(&id) else { continue };
                if let Some(v) = world.get::<Velocity>(e) {
                    let want = [v.x, v.y, v.z];
                    let body = &mut pw.bodies[h.body];
                    if conv::to3(body.linvel()) != want {
                        body.set_linvel(conv::vector(want), true);
                    }
                }
                if let Some(w) = world.get::<AngularVelocity>(e) {
                    let want = [w.x, w.y, w.z];
                    let body = &mut pw.bodies[h.body];
                    if conv::angular_to3(body) != want {
                        body.set_angvel(conv::angular(want), true);
                    }
                }
            }

            // Kinematic bodies take their next pose from `Transform` before any character
            // moves, so a character riding one (decision 0470) sees where it goes this step.
            // Nothing a character does reads a next pose otherwise, so the order changes no
            // other result.
            for (&id, h) in &state.entities {
                if h.kind != 2 {
                    continue;
                }
                let Some(&e) = ids.get(&id) else { continue };
                let t = world.get::<Transform>(e).copied().unwrap_or_default();
                let p = conv::pose(
                    [t.translation.x, t.translation.y, t.translation.z],
                    [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
                );
                pw.bodies[h.body].set_next_kinematic_position(p);
            }

            for (&id, h) in &state.entities {
                let Some(&e) = ids.get(&id) else { continue };
                // A script that moved a dynamic body or a character (its Transform no longer
                // matches what physics wrote back) teleports it. Untouched bodies compare
                // equal bit for bit, so they are left alone.
                if h.kind == 0 || h.kind == 3 {
                    let t = world.get::<Transform>(e).copied().unwrap_or_default();
                    let want = conv::vector([t.translation.x, t.translation.y, t.translation.z]);
                    let body = &mut pw.bodies[h.body];
                    if body.translation() != want {
                        body.set_translation(want, true);
                        if h.kind == 3 {
                            body.set_next_kinematic_translation(want);
                        }
                    }
                }
                match h.kind {
                    3 => {
                        let Some(cc) = world.get::<CharacterController>(e).cloned() else {
                            continue;
                        };
                        // Placed by game code this step (decision 0312): the body goes where
                        // the Transform says, turned as it says, and is not walked.
                        if world.get::<CharacterPlaced>(e).is_some() {
                            let t = world.get::<Transform>(e).copied().unwrap_or_default();
                            let p = conv::pose(
                                [t.translation.x, t.translation.y, t.translation.z],
                                [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
                            );
                            pw.bodies[h.body].set_next_kinematic_position(p);
                            continue;
                        }
                        let mut cs = world.get::<CharacterState>(e).copied().unwrap_or_default();
                        let mut planet_state: Option<crate::planet::PlanetState> = None;
                        let mut vy = cs.vertical_velocity - cc.gravity * dt;
                        let scripted = world.get::<CharacterInput>(e).copied();
                        let (move_x, move_forward, jump) = match scripted {
                            Some(i) => (
                                i.move_x.clamp(-1.0, 1.0),
                                i.move_forward.clamp(-1.0, 1.0),
                                i.jump,
                            ),
                            None => (
                                actions.value(&cc.move_x),
                                actions.value(&cc.move_forward),
                                actions.just_pressed(&cc.jump),
                            ),
                        };
                        if scripted.is_some_and(|i| i.jump)
                            && let Some(mut i) = world.get_mut::<CharacterInput>(e)
                        {
                            i.jump = false;
                        }
                        let planet = if conv::DIM == 3 {
                            world.get::<PlanetCharacter>(e).cloned()
                        } else {
                            None
                        };
                        let t = world.get::<Transform>(e).copied().unwrap_or_default();
                        let q = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
                        let mut controller = KinematicCharacterController::default();
                        // Steps, slopes and snapping (decision 0471); absent, Rapier's defaults.
                        let opts = world.get::<CharacterOptions>(e).copied();
                        if let Some(o) = opts {
                            controller.autostep = if o.step_height > 0.0 {
                                Some(CharacterAutostep {
                                    max_height: CharacterLength::Absolute(o.step_height),
                                    min_width: CharacterLength::Absolute(o.step_min_width.max(0.0)),
                                    include_dynamic_bodies: false,
                                })
                            } else {
                                None
                            };
                            controller.max_slope_climb_angle = o.max_climb_slope.to_radians();
                            controller.min_slope_slide_angle = o.min_slide_slope.to_radians();
                            controller.snap_to_ground = if o.snap_distance > 0.0 {
                                Some(CharacterLength::Absolute(o.snap_distance))
                            } else {
                                None
                            };
                        }
                        let ride = opts.is_some_and(|o| o.ride_platforms);
                        let keep = opts.is_some_and(|o| o.keep_platform_velocity);
                        let was_grounded = cs.grounded;
                        let prev_ground = world.get::<CharacterGround>(e).copied().unwrap_or_default();
                        let pose = *pw.bodies[h.body].position();
                        let mut desired = if let Some(pc) = &planet {
                            // Round worlds: up follows gravity (decision 0230).
                            let intent = world.get::<MoveIntent>(e).copied();
                            if intent.is_some_and(|i| i.jump)
                                && let Some(mut i) = world.get_mut::<MoveIntent>(e)
                            {
                                i.jump = false;
                            }
                            let tr = conv::to3(pose.translation);
                            let step = crate::planet::Step {
                                rotation: q,
                                position: [tr[0], tr[1], tr[2]],
                                walk: [move_x, move_forward],
                                intent: intent.map(|i| [i.velocity.x, i.velocity.y, i.velocity.z]),
                                jump: jump || intent.is_some_and(|i| i.jump),
                                thrust_held: !pc.thrust_action.is_empty()
                                    && actions.value(&pc.thrust_action) > 0.5,
                                vertical_velocity: cs.vertical_velocity,
                                grounded: cs.grounded,
                                speed: cc.speed,
                                jump_speed: cc.jump_speed,
                                fallback_gravity: cc.gravity,
                                dt,
                            };
                            let plan = crate::planet::plan(pc, &wells, &step);
                            if plan.jumped {
                                log.push(("jump", id, None));
                            }
                            vy = plan.vertical_velocity;
                            controller.up = conv::vector(plan.up).normalize_or_zero();
                            let p = conv::pose(tr, plan.rotation);
                            pw.bodies[h.body].set_next_kinematic_rotation(p.rotation);
                            planet_state = Some(plan.state);
                            conv::vector(plan.translation)
                        } else {
                            // A `MoveIntent` (navigation, an XR rig riding the body) replaces
                            // the walk input with a world velocity, capped at the speed.
                            let intent = world.get::<MoveIntent>(e).copied();
                            if intent.is_some_and(|i| i.jump)
                                && let Some(mut i) = world.get_mut::<MoveIntent>(e)
                            {
                                i.jump = false;
                            }
                            if cs.grounded && (jump || intent.is_some_and(|i| i.jump)) {
                                vy = cc.jump_speed;
                                log.push(("jump", id, None));
                            }
                            conv::turn(&mut pw.bodies[h.body], q);
                            match intent {
                                Some(i) => {
                                    let x = i.velocity.x;
                                    let z = if conv::DIM == 3 { i.velocity.z } else { 0.0 };
                                    let l = (x * x + z * z).sqrt();
                                    let k = if l > cc.speed && l > 0.0 {
                                        cc.speed / l
                                    } else {
                                        1.0
                                    };
                                    conv::walk(x * k * dt, -z * k * dt, vy * dt)
                                }
                                None => conv::face(
                                    q,
                                    conv::walk(
                                        move_x * cc.speed * dt,
                                        move_forward * cc.speed * dt,
                                        vy * dt,
                                    ),
                                ),
                            }
                        };
                        // The controller casts from the rotated pose so the collider is
                        // upright on round worlds.
                        let pose = match &planet_state {
                            Some(_) => {
                                let r = pw.bodies[h.body].next_position().rotation;
                                let mut p = pose;
                                p.rotation = r;
                                p
                            }
                            None => pose,
                        };
                        let shape = pw.colliders[h.collider].shared_shape().clone();
                        // With a `ColliderOffset` (decision 0475) the shape sits off the body's
                        // origin: its queries start from the collider's own pose, and the body
                        // moves by the same amount. Without one, `spose` is `pose` itself.
                        let local = match world.get::<ColliderOffset>(e) {
                            Some(_) => pw.colliders[h.collider].position_wrt_parent().copied(),
                            None => None,
                        };
                        let at = |p: Pose| match &local {
                            Some(l) => p * *l,
                            None => p,
                        };
                        let spose = at(pose);
                        // A character on layers moves through what its layers do not touch.
                        let layers = world.get::<CollisionLayers>(e).copied();
                        // One-way colliders (decision 0472) are met only from the front, and
                        // not at all while dropping through one.
                        let (drop_asked, was_dropping) = match world.get::<OneWayDrop>(e) {
                            Some(d) => (
                                d.drop || (!d.action.is_empty() && actions.just_pressed(&d.action)),
                                d.dropping,
                            ),
                            None => (false, false),
                        };
                        let mut dropping = was_dropping;
                        if drop_asked && !dropping && was_grounded {
                            // A drop starts only from a one-way collider it stands on.
                            let under = |_: ColliderHandle, c: &Collider| {
                                c.user_data & ONE_WAY_BIT != 0 && in_front(c, shape.as_ref(), &spose)
                            };
                            dropping = one_way_below(
                                pw,
                                char_filter(h.body, layers, &under),
                                shape.as_ref(),
                                &spose,
                                controller.up,
                            );
                        }
                        let skip_one_way = dropping;
                        let pass = |_: ColliderHandle, c: &Collider| {
                            if skip_one_way {
                                c.user_data & ONE_WAY_BIT == 0
                            } else {
                                in_front(c, shape.as_ref(), &spose)
                            }
                        };
                        // What it stands on (decision 0470): looked for only with options, and
                        // only when it stood last step, so other characters cost nothing more.
                        let ground = if opts.is_some() && was_grounded {
                            find_ground(
                                pw,
                                char_filter(h.body, layers, &pass),
                                shape.as_ref(),
                                &spose,
                                controller.up,
                                dt,
                            )
                        } else {
                            None
                        };
                        // In the air, the velocity kept from the platform it left.
                        if keep && !was_grounded {
                            let v = prev_ground.velocity;
                            desired += conv::vector([v.x, v.y, v.z]) * dt;
                        }
                        // Kinematic floors are fixed for this one move (decision 0737). Rapier's
                        // controller sets the part of each slide step along a kinematic body's
                        // normal to that body's own normal speed, which drops the small push off
                        // the surface the slide needs: a character within its gap of a resting
                        // kinematic floor (a collider on a child, decision 0272, or a Kinematic
                        // body) stops after a few steps. A resting body moves nothing, so fixed
                        // is the same body to the controller without that branch.
                        //
                        // A rider moves in the ground's frame of this step: the controller sees
                        // the ground where it is now, and the result is carried with it after.
                        // Rapier's own nudge from a kinematic body's velocity would carry it a
                        // second time, so the ridden ground is fixed for the move as well.
                        //
                        // Each body is turned back after with its own type and velocity (mass
                        // and contacts do not change: fixed and kinematic bodies both have none).
                        let rides = match &ground {
                            Some(g) if ride && g.kinematic => Some(g.body),
                            _ => None,
                        };
                        let fixed_for_move = still_kinematic(
                            pw,
                            &state.entities,
                            char_filter(h.body, layers, &pass),
                            shape.as_ref(),
                            &spose,
                            desired,
                            rides,
                        );
                        // Start from the usual gap (decision 0718); the push is added to the
                        // result below, so a character spawned on a floor rests on it.
                        let lift = lift_to_gap(
                            pw,
                            char_filter(h.body, layers, &pass),
                            shape.as_ref(),
                            &spose,
                            controller.up,
                            // The controller's own gap: 1 % of the shape's height along `up`
                            // (its default offset; the options do not change it).
                            0.01 * shape.compute_local_aabb().extents().dot(controller.up.abs()),
                        );
                        let spose = Pose::from_translation(lift) * spose;
                        let mut collisions = Vec::new();
                        let movement = {
                            let filter = char_filter(h.body, layers, &pass);
                            let queries = pw.broad_phase.as_query_pipeline(
                                pw.narrow_phase.query_dispatcher(),
                                &pw.bodies,
                                &pw.colliders,
                                filter,
                            );
                            controller.move_shape(dt, &queries, shape.as_ref(), &spose, desired, |c| {
                                collisions.push(c)
                            })
                        };
                        for (b, kind, v) in fixed_for_move {
                            let b = &mut pw.bodies[b];
                            b.set_body_type(kind, false);
                            b.set_vels(v, false);
                        }
                        cs.grounded = movement.grounded;
                        if movement.grounded && vy < 0.0 {
                            vy = 0.0;
                        }
                        cs.vertical_velocity = vy;
                        let mut target = pose.translation + lift + movement.translation;
                        if ride && let Some(g) = &ground {
                            target = g.carry(target);
                            conv::ride_turn(&mut pw.bodies[h.body], &g.cur, &g.next, controller.up);
                        }
                        pw.bodies[h.body].set_next_kinematic_translation(target);
                        // A drop lasts until nothing one-way is under the character any more,
                        // or it stands on something else.
                        if dropping {
                            let after = at(Pose::from_parts(target, pose.rotation));
                            let any = |_: ColliderHandle, c: &Collider| c.user_data & ONE_WAY_BIT != 0;
                            dropping = !movement.grounded
                                && one_way_below(
                                    pw,
                                    char_filter(h.body, layers, &any),
                                    shape.as_ref(),
                                    &after,
                                    controller.up,
                                );
                        }
                        if (drop_asked || dropping != was_dropping)
                            && let Some(mut d) = world.get_mut::<OneWayDrop>(e)
                        {
                            d.drop = false;
                            d.dropping = dropping;
                        }
                        if opts.is_some() {
                            // The ground's velocity at the character, turning included.
                            let gv = match &ground {
                                Some(g) if dt > 0.0 => (g.carry(pose.translation) - pose.translation) / dt,
                                _ => Vector::ZERO,
                            };
                            let gv = conv::to3(gv);
                            let record = if movement.grounded {
                                CharacterGround {
                                    entity: ground.as_ref().map_or(0, |g| g.entity),
                                    velocity: Vec3::new(gv[0], gv[1], gv[2]),
                                }
                            } else if keep && ground.is_some() {
                                // Just left the ground: keep its velocity across `up`.
                                let u = conv::to3(controller.up);
                                let d = gv[0] * u[0] + gv[1] * u[1] + gv[2] * u[2];
                                CharacterGround {
                                    entity: 0,
                                    velocity: Vec3::new(gv[0] - u[0] * d, gv[1] - u[1] * d, gv[2] - u[2] * d),
                                }
                            } else if keep && !was_grounded {
                                CharacterGround {
                                    entity: 0,
                                    velocity: prev_ground.velocity,
                                }
                            } else {
                                CharacterGround::default()
                            };
                            if let Some(mut g) = world.get_mut::<CharacterGround>(e) {
                                *g = record;
                            } else {
                                world.entity_mut(e).insert(record);
                            }
                        }
                        {
                            let filter = char_filter(h.body, layers, &pass);
                            let mut queries = pw.broad_phase.as_query_pipeline_mut(
                                pw.narrow_phase.query_dispatcher(),
                                &mut pw.bodies,
                                &mut pw.colliders,
                                filter,
                            );
                            controller.solve_character_collision_impulses(
                                dt,
                                &mut queries,
                                shape.as_ref(),
                                cc.mass,
                                &collisions,
                            );
                        }
                        if let Some(ps) = planet_state {
                            if let Some(mut s) = world.get_mut::<crate::planet::PlanetState>(e) {
                                *s = ps;
                            } else {
                                world.entity_mut(e).insert(ps);
                            }
                        }
                        if let Some(mut s) = world.get_mut::<CharacterState>(e) {
                            *s = cs;
                        } else {
                            world.entity_mut(e).insert(cs);
                        }
                    }
                    _ => {}
                }
            }

            // Point gravity and `ExternalForce`s are set afresh every step; a step after one
            // that had forces clears them, so a removed force stops at once.
            let forced = !wells.is_empty() || !pushes.forces.is_empty() || !pushes.steady.is_empty();
            if forced || state.extra.forced {
                let game = state.extra.game.values();
                let scene = state.entities.iter().map(|(id, h)| (Some(*id), h));
                for (id, h) in scene.chain(game.map(|h| (None, h))) {
                    if h.kind != 0 {
                        continue;
                    }
                    let body = &mut pw.bodies[h.body];
                    if wells.is_empty()
                        && let Some((force, torque)) = steady_on(&pushes.steady, id)
                    {
                        rest_under(body, force, torque, gravity);
                        continue;
                    }
                    // Asleep with a force on it: it rested under a steady one, which is gone.
                    if wells.is_empty() && body.is_sleeping() && conv::forces(body).0 != [0.0; 3] {
                        body.wake_up(true);
                    }
                    body.reset_forces(false);
                    body.reset_torques(false);
                    if !wells.is_empty() {
                        let p = conv::to3(body.translation());
                        let v = conv::to3(body.linvel());
                        let f = crate::planet::body_force(&wells, p, v, body.mass(), body.gravity_scale());
                        body.add_force(conv::vector(f), false);
                        // Under point gravity a steady force wakes its body like any other.
                        if let Some((force, torque)) = steady_on(&pushes.steady, id) {
                            body.add_force(conv::vector(force), true);
                            conv::add_torque(body, torque);
                        }
                    }
                }
                for (id, force, torque) in &pushes.forces {
                    let Some(h) = state.entities.get(id).filter(|h| h.kind == 0) else {
                        continue;
                    };
                    let body = &mut pw.bodies[h.body];
                    body.add_force(conv::vector(*force), true);
                    conv::add_torque(body, *torque);
                }
            }
            state.extra.forced = forced;
            for (id, linear, angular) in &pushes.impulses {
                let Some(h) = state.entities.get(id).filter(|h| h.kind == 0) else {
                    continue;
                };
                let body = &mut pw.bodies[h.body];
                body.apply_impulse(conv::vector(*linear), true);
                conv::torque_impulse(body, *angular);
            }

            // Vehicles (decision 0473): wheel rays, springs, drive and grip as impulses on
            // their bodies, after every other push of this step. 3D only.
            conv::drive_vehicles(pw, &state.entities, world, ids, actions, dt, gravity);

            let (cs, cr) = std::sync::mpsc::channel();
            let (fs, _fr) = std::sync::mpsc::channel();
            let (ts, _tr) = std::sync::mpsc::channel();
            let collector = ChannelEventCollector::new(cs, fs, ts);
            pw.step_with_events(&OneWayHooks, &collector);
            state.extra.contacts.clear();
            while let Ok(ev) = cr.try_recv() {
                let a = pw
                    .colliders
                    .get(ev.collider1())
                    .map(|c| crate::game::target(c.user_data));
                let b = pw
                    .colliders
                    .get(ev.collider2())
                    .map(|c| crate::game::target(c.user_data));
                // A game body's contacts go to the game (`body_contacts`), not the event log,
                // which names scene entities only.
                for (x, y) in [(a, b), (b, a)] {
                    if let (Some(Target::Body(k)), Some(other)) = (x, y) {
                        state.extra.contacts.push(Contact {
                            body: k,
                            other,
                            started: ev.started(),
                        });
                    }
                }
                if let (Some(Target::Entity(a)), Some(Target::Entity(b))) = (a, b) {
                    let kind = if ev.started() {
                        "collision_started"
                    } else {
                        "collision_stopped"
                    };
                    log.push((kind, a.min(b), Some(a.max(b))));
                }
            }

            for (&id, h) in &state.entities {
                if h.kind == 1 || h.kind == PART {
                    continue;
                }
                let Some(&e) = ids.get(&id) else { continue };
                let body = &pw.bodies[h.body];
                if let Some(mut t) = world.get_mut::<Transform>(e) {
                    let (tr, rot) = conv::from_pose(body.position());
                    t.translation.x = tr[0];
                    t.translation.y = tr[1];
                    if conv::DIM == 3 {
                        t.translation.z = tr[2];
                    }
                    t.rotation.x = rot[0];
                    t.rotation.y = rot[1];
                    t.rotation.z = rot[2];
                    t.rotation.w = rot[3];
                }
                if let Some(mut v) = world.get_mut::<Velocity>(e) {
                    let l = conv::to3(body.linvel());
                    v.x = l[0];
                    v.y = l[1];
                    v.z = l[2];
                }
                if let Some(mut w) = world.get_mut::<AngularVelocity>(e) {
                    let a = conv::angular_to3(body);
                    w.x = a[0];
                    w.y = a[1];
                    w.z = a[2];
                }
            }

            // Rapier stops a body whose state stopped being finite (a NaN or infinite
            // velocity or force from game code) and lists it for this step only; nothing else
            // would say why the body froze. Rare, so the search per body is fine.
            let stopped: Vec<u64> = pw
                .quarantine()
                .bodies()
                .iter()
                .filter_map(|b| {
                    state
                        .entities
                        .iter()
                        .find(|(_, h)| h.body == *b && h.kind != PART)
                        .map(|(&id, _)| id)
                })
                .collect();
            if let Some(mut events) = world.get_resource_mut::<EventLog>() {
                for (kind, a, b) in log {
                    events.push(tick, kind, Some(a), b, serde_json::Value::Null);
                }
                for id in stopped {
                    let detail = serde_json::json!({
                        "code": crate::codes::NOT_FINITE,
                        "message": "the body's position, velocity or force stopped being a finite number; physics stopped the body",
                    });
                    events.push(tick, "physics_error", Some(id), None, detail);
                }
            }
        }

        /// First collider hit by a ray: (scene id, distance, normal).
        pub fn raycast(
            state: &State,
            origin: [f32; 3],
            dir: [f32; 3],
            max: f32,
            filter: engine_core::module::RayFilter,
        ) -> Option<(u64, f32, [f32; 3])> {
            let ray = Ray::new(conv::vector(origin), conv::vector(dir).normalize_or_zero());
            let mut q = QueryFilter::default();
            if filter.skip_sensors {
                q = q.exclude_sensors();
            }
            // Game bodies (decision 0311) are the game's own: scripts and this ray see
            // scene entities only.
            let skip = |_: ColliderHandle, c: &Collider| {
                c.user_data & GAME_BIT == 0 && filter.exclude != Some(c.user_data as u64)
            };
            q = q.predicate(&skip);
            let (handle, hit) = state.world.cast_ray_and_get_normal(&ray, max, true, q)?;
            let id = state.world.colliders.get(handle)?.user_data as u64;
            Some((id, hit.time_of_impact, conv::to3(hit.normal)))
        }

        /// Creates the joints whose two bodies now exist, and drops joints whose component
        /// went away or changed, or whose bodies are gone (a changed joint is built again).
        /// `joints` is every `Joint` component in scene id order.
        pub fn sync_joints(state: &mut State, joints: &[(u64, Joint)], track: &mut BodyTracking) {
            if track.adopt_joints {
                // Restored from a snapshot: the saved joints are the built ones.
                track.adopt_joints = false;
                track.joints = joints
                    .iter()
                    .filter(|(id, _)| state.extra.joints.contains_key(id))
                    .copied()
                    .collect();
            }
            let stale: Vec<u64> = state
                .extra
                .joints
                .keys()
                .filter(|id| {
                    // `joints` is sorted by id: a search, not a scan per built joint.
                    let now = joints
                        .binary_search_by_key(*id, |(j, _)| *j)
                        .ok()
                        .map(|i| &joints[i].1);
                    let alive = state.entities.contains_key(id)
                        && now.is_some_and(|j| j.other == 0 || state.entities.contains_key(&j.other));
                    !alive || now != track.joints.get(id)
                })
                .copied()
                .collect();
            for id in stale {
                if let Some(h) = state.extra.joints.remove(&id) {
                    // Gone already when one of its bodies was removed.
                    state.world.remove_impulse_joint(h);
                }
                track.joints.remove(&id);
            }
            for (id, j) in joints {
                if state.extra.joints.contains_key(id) || *id == j.other {
                    continue;
                }
                let Some(a) = state.entities.get(id).map(|h| h.body) else {
                    continue;
                };
                let b = if j.other == 0 {
                    match state.extra.world_body {
                        Some(b) => b,
                        None => {
                            let b = state.world.insert_body(RigidBodyBuilder::fixed());
                            state.extra.world_body = Some(b);
                            b
                        }
                    }
                } else {
                    match state.entities.get(&j.other) {
                        Some(h) => h.body,
                        None => continue,
                    }
                };
                let anchor = [j.anchor.x, j.anchor.y, j.anchor.z];
                let other = [j.other_anchor.x, j.other_anchor.y, j.other_anchor.z];
                // The other body is Rapier's first body and this one the second, so a motor's
                // positive speed and the limits are this body's turn relative to the other
                // (Unity's connected body is the reference). `rel` keeps the bodies' current
                // relative rotation as the joint's zero.
                let rel = state.world.bodies[b].rotation().inverse() * *state.world.bodies[a].rotation();
                let joint = conv::joint(&j.kind, other, anchor, j.collide_connected, rel);
                let h = state.world.insert_impulse_joint(b, a, joint);
                state.extra.joints.insert(*id, h);
                track.joints.insert(*id, *j);
            }
        }

        /// Adds (or replaces) a game body.
        pub fn add_game(
            state: &mut State,
            key: u64,
            d: &GameBody,
            scene_dir: &Path,
            meshes: Option<&GameMeshes>,
        ) -> Result<(), String> {
            let shape = conv::shape(&d.shape, [1.0, 1.0, 1.0], scene_dir, meshes)?;
            remove_game(state, key);
            let (mut b, kind) = match d.kind {
                BodyKind::Dynamic => (RigidBodyBuilder::dynamic(), 0),
                BodyKind::Fixed => (RigidBodyBuilder::fixed(), 1),
                BodyKind::Kinematic => (RigidBodyBuilder::kinematic_position_based(), 2),
            };
            b = b
                .pose(conv::pose(d.position, d.rotation))
                .linvel(conv::vector(d.velocity))
                .angvel(conv::angular(d.angular_velocity))
                .linear_damping(d.linear_damping)
                .angular_damping(d.angular_damping)
                .gravity_scale(d.gravity_scale)
                .ccd_enabled(d.ccd && kind == 0)
                .user_data(GAME_BIT | key as u128);
            let mut c = shape
                .friction(d.friction)
                .restitution(d.restitution)
                .sensor(d.sensor)
                .active_events(ActiveEvents::COLLISION_EVENTS)
                .user_data(GAME_BIT | key as u128);
            c = conv::weigh(c, d.density, (d.mass > 0.0).then_some(d.mass));
            c = c.collision_groups(groups(d.layers.unwrap_or(DEFAULT_LAYERS)));
            let (body, collider) = state.world.insert(b, c);
            state.extra.game.insert(
                key,
                Handles {
                    body,
                    collider,
                    kind,
                },
            );
            Ok(())
        }

        pub fn remove_game(state: &mut State, key: u64) -> bool {
            match state.extra.game.remove(&key) {
                Some(h) => state.world.remove_body(h.body).is_some(),
                None => false,
            }
        }

        pub fn game_state(state: &State, key: u64) -> Option<BodyState> {
            let h = state.extra.game.get(&key)?;
            let body = state.world.bodies.get(h.body)?;
            let (position, rotation) = conv::from_pose(body.position());
            Some(BodyState {
                position,
                rotation,
                velocity: conv::to3(body.linvel()),
                angular_velocity: conv::angular_to3(body),
                sleeping: body.is_sleeping(),
            })
        }

        pub fn game_keys(state: &State) -> Vec<u64> {
            state.extra.game.keys().copied().collect()
        }

        pub fn game_contacts(state: &State) -> Vec<Contact> {
            state.extra.contacts.clone()
        }

        fn game_body(state: &mut State, key: u64) -> Option<&mut RigidBody> {
            let h = state.extra.game.get(&key)?;
            state.world.bodies.get_mut(h.body)
        }

        pub fn set_game_velocity(
            state: &mut State,
            key: u64,
            v: Option<[f32; 3]>,
            w: Option<[f32; 3]>,
        ) -> bool {
            let Some(body) = game_body(state, key) else {
                return false;
            };
            if let Some(v) = v {
                body.set_linvel(conv::vector(v), true);
            }
            if let Some(w) = w {
                body.set_angvel(conv::angular(w), true);
            }
            true
        }

        pub fn set_game_pose(state: &mut State, key: u64, p: [f32; 3], q: [f32; 4]) -> bool {
            let Some(body) = game_body(state, key) else {
                return false;
            };
            let pose = conv::pose(p, q);
            if body.is_kinematic() {
                body.set_next_kinematic_position(pose);
            } else {
                body.set_position(pose, true);
            }
            true
        }

        /// Makes a game body's collider one-way facing `d` (its own space), or solid again.
        pub fn set_game_one_way(state: &mut State, key: u64, d: Option<[f32; 3]>) -> bool {
            let Some(h) = state.extra.game.get(&key) else {
                return false;
            };
            let Some(c) = state.world.colliders.get_mut(h.collider) else {
                return false;
            };
            let owner = c.user_data & !(u128::MAX << 65);
            match d {
                Some(d) => {
                    c.user_data = owner | one_way_bits(d);
                    c.set_active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
                }
                None => {
                    c.user_data = owner;
                    c.set_active_hooks(ActiveHooks::empty());
                }
            }
            true
        }

        pub fn set_game_gravity(state: &mut State, key: u64, scale: f32) -> bool {
            let Some(body) = game_body(state, key) else {
                return false;
            };
            if body.gravity_scale() != scale {
                body.set_gravity_scale(scale, true);
            }
            true
        }

        pub fn push_game(state: &mut State, key: u64, impulse: [f32; 3]) -> bool {
            let Some(body) = game_body(state, key) else {
                return false;
            };
            body.apply_impulse(conv::vector(impulse), true);
            true
        }

        /// The query filter of `QueryOptions`. The predicate is passed in so it outlives the
        /// filter that borrows it.
        fn query_filter<'a>(
            o: &QueryOptions,
            pred: &'a dyn Fn(ColliderHandle, &Collider) -> bool,
        ) -> QueryFilter<'a> {
            let mut q = QueryFilter {
                predicate: Some(pred),
                ..QueryFilter::default()
            };
            if o.skip_sensors {
                q = q.exclude_sensors();
            }
            if o.layers != 0 {
                q = q.groups(InteractionGroups::new(
                    Group::ALL,
                    Group::from_bits_truncate(o.layers),
                    InteractionTestMode::And,
                ));
            }
            q
        }

        fn keep(o: QueryOptions) -> impl Fn(ColliderHandle, &Collider) -> bool {
            move |_, c| {
                let t = crate::game::target(c.user_data);
                // Solid tiles stay in sight of a query that skips bodies and asks for them
                // (scripts, decision 0446).
                let hidden = o.skip_bodies
                    && match t {
                        Target::Body(k) => !(o.tiles && k & engine_core::module::TILE_KEY_BIT != 0),
                        Target::Entity(_) => false,
                    };
                !hidden && o.exclude != Some(t)
            }
        }

        /// The shape of a query. `ConvexParts` and `HeightField` (decisions 0475, 0476) load
        /// from the scene folder or game meshes like a collider's.
        fn query_shape(s: &ColliderShape, dir: &Path, meshes: Option<&GameMeshes>) -> Result<SharedShape, String> {
            match s {
                ColliderShape::ConvexHull { .. } | ColliderShape::TriMesh { .. } => Err(
                    "queries take Cuboid, RoundCuboid, Ball, Capsule, Cylinder, ConvexParts or HeightField shapes"
                        .to_string(),
                ),
                _ => Ok(conv::shape(s, [1.0, 1.0, 1.0], dir, meshes)?.shape),
            }
        }

        #[allow(clippy::too_many_arguments)]
        pub fn overlap(
            state: &State,
            scene_dir: &Path,
            meshes: Option<&GameMeshes>,
            shape: &ColliderShape,
            p: [f32; 3],
            q: [f32; 4],
            o: QueryOptions,
        ) -> Result<Vec<Target>, String> {
            let shape = query_shape(shape, scene_dir, meshes)?;
            let pred = keep(o);
            let filter = query_filter(&o, &pred);
            let mut out: Vec<Target> = state
                .world
                .intersect_shape(conv::pose(p, q), shape.as_ref(), filter)
                .map(|(_, c)| crate::game::target(c.user_data))
                .collect();
            out.sort_unstable();
            out.dedup();
            Ok(out)
        }

        #[allow(clippy::too_many_arguments)]
        pub fn shape_cast(
            state: &State,
            scene_dir: &Path,
            meshes: Option<&GameMeshes>,
            shape: &ColliderShape,
            p: [f32; 3],
            q: [f32; 4],
            dir: [f32; 3],
            max: f32,
            o: QueryOptions,
        ) -> Result<Option<Hit>, String> {
            let shape = query_shape(shape, scene_dir, meshes)?;
            let pred = keep(o);
            let filter = query_filter(&o, &pred);
            let d = conv::vector(dir).normalize_or_zero();
            let opts = conv::ShapeCastOptions {
                max_time_of_impact: max,
                target_distance: 0.0,
                stop_at_penetration: true,
                compute_impact_geometry_on_penetration: true,
            };
            let hit = state
                .world
                .cast_shape(&conv::pose(p, q), d, shape.as_ref(), opts, filter);
            Ok(hit.and_then(|(handle, h)| {
                let c = state.world.colliders.get(handle)?;
                // witness1 and normal1 are on the hit collider, in world space.
                Some(Hit {
                    target: crate::game::target(c.user_data),
                    distance: h.time_of_impact,
                    point: conv::to3(h.witness1),
                    normal: conv::to3(h.normal1),
                })
            }))
        }

        /// Hits along a ray, nearest first: all of them, or only the nearest.
        pub fn ray_hits(
            state: &State,
            origin: [f32; 3],
            dir: [f32; 3],
            max: f32,
            o: QueryOptions,
            all: bool,
        ) -> Vec<Hit> {
            let d = conv::vector(dir).normalize_or_zero();
            let ray = Ray::new(conv::vector(origin), d);
            let pred = keep(o);
            let filter = query_filter(&o, &pred);
            let hit = |c: &Collider, toi: f32, n: Vector| Hit {
                target: crate::game::target(c.user_data),
                distance: toi,
                point: conv::to3(ray.point_at(toi)),
                normal: conv::to3(n),
            };
            if !all {
                return state
                    .world
                    .cast_ray_and_get_normal(&ray, max, true, filter)
                    .and_then(|(h, i)| {
                        Some(hit(
                            state.world.colliders.get(h)?,
                            i.time_of_impact,
                            i.normal,
                        ))
                    })
                    .into_iter()
                    .collect();
            }
            let mut out: Vec<Hit> = state
                .world
                .intersect_ray(ray, max, true, filter)
                .map(|(_, c, i)| hit(c, i.time_of_impact, i.normal))
                .collect();
            out.sort_by(|a, b| {
                a.distance
                    .total_cmp(&b.distance)
                    .then(a.target.cmp(&b.target))
            });
            out
        }
    };
}

pub(crate) use backend;
