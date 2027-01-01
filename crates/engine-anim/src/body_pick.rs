//! Which part of a full character's body is under a ray or nearest a point (package ANI-17,
//! decision 0840), on the triangles the renderer draws: the parts the body table names, posed,
//! shaped, and where they are held off the body ([`EasedParts`]).
//!
//! The first pick on a part library reads its file; the meshes stay in memory after that, in one
//! [`PartMeshes`] per file. A pick then poses only the parts whose bounds it meets.
//!
//! Determinism: `+ - * /` and `sqrt` on the character's pose, so a game may act on the answer in
//! a tick. The part bytes and held parts are the game's own, and it must set them on every
//! machine.
//!
//! Ownership: `Bodies` owns the meshes behind an `Arc` (a counted pointer); a pick borrows them
//! and frees its few posed vertices when it returns.

use crate::body::{Bodies, Skeleton, record};
use crate::ik::{Root, v3};
use bevy_ecs::prelude::*;
use engine_assets::body::{NodeShape, own_scale};
use engine_assets::part_draw::{PlaceIndex, Way, corners, index, mesh, meshes_of, named, take_out, ways};
use engine_assets::parts::PartLibrary;
use engine_assets::rig::mul;

use engine_core::scene::SceneId;
use engine_core::spatial::{
    BodyCharacter, BodyTable, CrowdDraw, CrowdParts, EasedPart, EasedParts, Pose, Vec3,
};
use engine_core::vmath::{add, cross, dot, len, scale, sub};
use std::sync::Arc;

/// The part a ray met, or the one nearest a point.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BodyPart {
    /// Its place in the part library, and the layer there: 0 the body's own, 1 under, 2 over.
    pub place: String,
    pub layer: u32,
    /// The body's byte there, and that variant's name (0: the body's surface, no name).
    pub byte: u8,
    pub variant: String,
    /// Metres along the ray, or from the point.
    pub distance: f32,
    pub point: Vec3,
    /// Out of the part's surface, in the world.
    pub normal: Vec3,
}

/// Vertices of one mesh that follow a slot: a ball round them at rest.
struct Ball {
    slot: u16,
    centre: [f32; 3],
    radius: f32,
}

/// A part library to pick from: its meshes without their images.
pub(crate) struct PartMeshes {
    library: PartLibrary,
    places: Vec<PlaceIndex>,
    ways: Vec<Way>,
    balls: Vec<Vec<Ball>>,
    /// The bake it was made for, as crowds name it.
    bake: String,
}

impl PartMeshes {
    fn read(file: &str, dir: &std::path::Path) -> Result<Self, String> {
        let bytes = engine_host::files::read(&dir.join(file)).map_err(|e| format!("`{file}`: {e}"))?;
        let mut library = PartLibrary::from_bytes(&bytes).map_err(|e| format!("`{file}`: {e}"))?;
        library.look = None;
        let places = index(&library);
        let balls = (0..library.mesh_count() as u32).map(|m| {
            let Some((mesh, _)) = mesh(&library, &places, m) else {
                return Vec::new();
            };
            let mut of: Vec<(u16, Vec<[f32; 3]>)> = Vec::new();
            for ((p, joints), weights) in mesh.positions.iter().zip(&mesh.joints).zip(&mesh.weights) {
                for (&j, _) in joints.iter().zip(weights).filter(|(_, w)| **w > 0.0) {
                    match of.iter_mut().find(|o| o.0 == j) {
                        Some(o) => o.1.push(*p),
                        None => of.push((j, vec![*p])),
                    }
                }
            }
            let ball = |(slot, points): (u16, Vec<[f32; 3]>)| {
                let sum = points.iter().fold([0.0; 3], |s, p| add(s, *p));
                let centre = scale(sum, 1.0 / points.len() as f32);
                let radius = points.iter().map(|p| len(sub(*p, centre))).fold(0.0, f32::max);
                Ball { slot, centre, radius }
            };
            of.into_iter().map(ball).collect()
        });
        Ok(Self {
            balls: balls.collect(),
            ways: ways(&library),
            places,
            bake: match file.rsplit_once('/') {
                Some((d, _)) if !d.is_empty() => format!("{d}/{}", library.bake),
                _ => std::mem::take(&mut library.bake),
            },
            library,
        })
    }
}

/// One character as it stands now: each slot's matrix in the model's axes and its swell.
struct Posed {
    palette: Vec<([f32; 16], f32)>,
    root: Root,
    skeleton: Arc<Skeleton>,
    parts: Arc<PartMeshes>,
}

impl Posed {
    fn bind(&self, slot: u16) -> Option<&[f32; 16]> {
        self.skeleton.body.slot_bind.get(slot as usize)
    }

    /// Where a held part is, from its place.
    fn held(&self, part: &EasedPart, m: u32) -> [f32; 3] {
        let way = &self.parts.ways[m as usize];
        let out = match (self.palette.get(way.slot as usize), self.bind(way.slot)) {
            (Some((m, _)), Some(bind)) => self.root.dir_to_world(way.out(m, bind)),
            _ => [0.0; 3],
        };
        add(scale(out, part.lift / len(out).max(1e-9)), v3(part.shift))
    }

    /// A ball round mesh `m` in the world.
    fn bounds(&self, m: u32, by: [f32; 3]) -> Option<([f32; 3], f32)> {
        let size = self.root.size();
        let balls: Vec<([f32; 3], f32)> = self.parts.balls[m as usize]
            .iter()
            .filter_map(|b| {
                let (m, swell) = self.palette.get(b.slot as usize)?;
                let c = [0, 4, 8].map(|i| len([m[i], m[i + 1], m[i + 2]]));
                let most = c[0].max(c[1]).max(c[2]);
                let at = add(self.root.to_world(through(m, b.centre)), by);
                Some((at, (b.radius * most * ROUND + swell.abs()) * size))
            })
            .collect();
        let middle = scale(
            balls.iter().fold([0.0; 3], |s, b| add(s, b.0)),
            1.0 / balls.len().max(1) as f32,
        );
        let radius = balls
            .iter()
            .map(|b| len(sub(b.0, middle)) + b.1)
            .reduce(f32::max)?;
        Some((middle, radius))
    }

    /// Mesh `m`'s vertices in the world, as the vertex stage skins them.
    fn vertices(&self, m: u32, by: [f32; 3]) -> Vec<[f32; 3]> {
        let Some((mesh, _)) = mesh(&self.parts.library, &self.parts.places, m) else {
            return Vec::new();
        };
        let skinned = mesh.joints.iter().zip(&mesh.weights).enumerate();
        let out = skinned.map(|(v, (joints, weights))| {
            let (mut b, mut swell) = ([0.0f32; 16], 0.0);
            for (&j, &w) in joints.iter().zip(weights).filter(|(_, w)| **w > 0.0) {
                if let Some((m, s)) = self.palette.get(j as usize) {
                    for (b, m) in b.iter_mut().zip(m) {
                        *b += w * m;
                    }
                    swell += w * s;
                }
            }
            let mut p = through(&b, mesh.positions[v]);
            if swell != 0.0
                && let Some(n) = mesh.normals.get(v)
            {
                let (x, y, z) = ([b[0], b[1], b[2]], [b[4], b[5], b[6]], [b[8], b[9], b[10]]);
                let n = add(
                    add(scale(cross(y, z), n[0]), scale(cross(z, x), n[1])),
                    scale(cross(x, y), n[2]),
                );
                p = add(p, scale(n, swell / len(n).max(1e-12)));
            }
            add(self.root.to_world(p), by)
        });
        out.collect()
    }
}

/// A matrix stretches no point by more than this times its longest column.
const ROUND: f32 = 1.74;

fn through(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

/// Character `e` posed, and the meshes it draws with where each is held.
#[allow(clippy::type_complexity)] // the two halves of one answer
fn drawn(world: &mut World, e: Entity) -> Result<(Posed, Vec<(u32, [f32; 3])>), String> {
    let (Some(character), Some(pose)) = (world.get::<BodyCharacter>(e), world.get::<Pose>(e)) else {
        return Err("no full character there: it needs a BodyCharacter, a Model and an Animator".into());
    };
    let (crowd, body) = (character.crowd.0, character.body);
    let id = world.get::<SceneId>(e).map_or(0, |s| s.0);
    let crowd = world
        .try_query::<(&SceneId, &CrowdDraw, Option<&CrowdParts>)>()
        .and_then(|mut q| {
            let found = q.iter(world).find(|(id, ..)| id.0 == crowd);
            found.map(|(_, d, p)| (d.bake.clone(), p.map(|p| p.library.clone())))
        });
    let Some((bake, Some(file))) = crowd else {
        return Err("its crowd has no CrowdParts, so its body has no places".into());
    };
    let Some(bodies) = world.get_resource::<Bodies>() else {
        return Err("no body bake is loaded".into());
    };
    let skeleton = match bodies.files.get(&bake) {
        Some(Ok(s)) => Arc::clone(s),
        Some(Err(m)) => return Err(m.clone()),
        None => return Err(format!("`{bake}` was not read")),
    };
    let shapes = skeleton.body.node_shapes(&record(&skeleton.body, character));
    let palette = skeleton.body.slot_node.iter().zip(&skeleton.body.slot_bind);
    let palette = palette.map(|(&n, bind)| {
        let n = n as usize;
        let node = skeleton.rig_node[n].and_then(|r| pose.nodes.get(r));
        let shape: &NodeShape = &shapes[n];
        let own = own_scale(&skeleton.body.nodes[n], shape);
        let m = node.map_or([0.0; 16], |m| mul(&mul(m, &own), bind));
        (m, shape.swell)
    });
    let palette: Vec<_> = palette.collect();
    let root = Root::of(world, e);
    let parts = library(world, &file)?;
    if parts.bake != bake {
        return Err(format!("`{file}` was made for `{}`, not `{bake}`", parts.bake));
    }
    let posed = Posed {
        palette,
        root,
        skeleton,
        parts,
    };
    let bytes = world.get_resource::<BodyTable>().map(|t| t.parts(body));
    let mut row = bytes.map_or_else(Vec::new, <[u8]>::to_vec); // held parts are taken out of it
    let places = &posed.parts.places;
    let mut meshes: Vec<(u32, [f32; 3])> = Vec::new();
    for part in world.get_resource::<EasedParts>().map_or(&[][..], |p| p.of(id)) {
        let Some(i) = places.iter().position(|p| p.name == part.place) else {
            continue;
        };
        let still = part.lift == 0.0 && v3(part.shift) == [0.0; 3];
        if let Some(m) = take_out(places, &mut row, i, part.layer as usize, still) {
            meshes.push((m, posed.held(part, m)));
        }
    }
    let mut rest = Vec::new();
    meshes_of(places, &[], &[], &row, false, None, &mut rest);
    meshes.extend(rest.into_iter().map(|m| (m, [0.0; 3])));
    Ok((posed, meshes))
}

/// Part library `file`, read on its first use.
fn library(world: &mut World, file: &str) -> Result<Arc<PartMeshes>, String> {
    let Some(mut bodies) = world.get_resource_mut::<Bodies>() else {
        return Err("no body bake is loaded".into());
    };
    let Bodies { parts, dir, .. } = &mut *bodies;
    let read = parts
        .entry(file.to_string())
        .or_insert_with(|| PartMeshes::read(file, dir).map(Arc::new));
    read.clone() // a counted pointer, or the text of why not
}

/// Keeps the nearest of what it is shown; the first of two as near.
struct Nearest {
    distance: f32,
    found: Option<(u32, [f32; 3], [f32; 3])>,
}

impl Nearest {
    fn see(&mut self, m: u32, distance: f32, point: [f32; 3], t: [[f32; 3]; 3]) {
        if distance < self.distance {
            self.distance = distance;
            let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
            self.found = Some((m, point, scale(n, 1.0 / len(n).max(1e-20))));
        }
    }

    fn part(self, posed: &Posed) -> Option<BodyPart> {
        let (m, point, normal) = self.found?;
        let (i, layer, byte) = named(&posed.parts.places, m)?;
        let (_, variant) = mesh(&posed.parts.library, &posed.parts.places, m)?;
        Some(BodyPart {
            place: posed.parts.places[i].name.clone(), // the caller keeps its answer
            layer: layer as u32,
            byte,
            variant: variant.to_string(),
            distance: self.distance,
            point: crate::gait::vec3(point),
            normal: crate::gait::vec3(normal),
        })
    }
}

/// The part of full character `e` that a ray from `from` along `way` meets first within `most`
/// metres, as it stood at the last tick; `None` when it passes the body by. A `way` of no
/// length meets nothing.
pub fn body_part_at(
    world: &mut World,
    e: Entity,
    from: Vec3,
    way: Vec3,
    most: f32,
) -> Result<Option<BodyPart>, String> {
    let (posed, meshes) = drawn(world, e)?;
    let (from, way) = (v3(from), v3(way));
    let l = len(way);
    if !(l > 1e-9 && l.is_finite()) {
        return Ok(None);
    }
    let way = scale(way, 1.0 / l);
    let mut nearest = Nearest {
        distance: most,
        found: None,
    };
    for (m, by) in meshes {
        let near = posed.bounds(m, by).is_some_and(|(c, r)| {
            let to = sub(c, from);
            let along = dot(to, way).clamp(0.0, nearest.distance);
            len(sub(to, scale(way, along))) <= r
        });
        if !near {
            continue;
        }
        let points = posed.vertices(m, by);
        let Some((mesh, _)) = mesh(&posed.parts.library, &posed.parts.places, m) else {
            continue;
        };
        for t in mesh.indices.as_chunks::<3>().0 {
            if let Some(t) = corners(&points, t)
                && let Some(d) = ray_meets(from, way, t)
            {
                nearest.see(m, d, add(from, scale(way, d)), t);
            }
        }
    }
    Ok(nearest.part(&posed))
}

/// The part of full character `e` nearest `point`, within `most` metres (a fingertip, a held
/// tool); `None` when no part is that near.
pub fn body_part_near(
    world: &mut World,
    e: Entity,
    point: Vec3,
    most: f32,
) -> Result<Option<BodyPart>, String> {
    let (posed, meshes) = drawn(world, e)?;
    let point = v3(point);
    let mut nearest = Nearest {
        distance: most,
        found: None,
    };
    for (m, by) in meshes {
        let near = posed.bounds(m, by);
        if !near.is_some_and(|(c, r)| len(sub(c, point)) - r < nearest.distance) {
            continue;
        }
        let points = posed.vertices(m, by);
        let Some((mesh, _)) = mesh(&posed.parts.library, &posed.parts.places, m) else {
            continue;
        };
        for t in mesh.indices.as_chunks::<3>().0 {
            if let Some(t) = corners(&points, t) {
                let at = closest(point, t);
                nearest.see(m, len(sub(at, point)), at, t);
            }
        }
    }
    Ok(nearest.part(&posed))
}

/// How far along a ray (unit `way`) triangle `t` is, from either side.
fn ray_meets(from: [f32; 3], way: [f32; 3], t: [[f32; 3]; 3]) -> Option<f32> {
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let p = cross(way, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-14 {
        return None;
    }
    let s = sub(from, t[0]);
    let u = dot(s, p) / det;
    let q = cross(s, e1);
    let v = dot(way, q) / det;
    let d = dot(e2, q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && d >= 0.0).then_some(d)
}

/// The point of triangle `t` nearest `p`.
fn closest(p: [f32; 3], t: [[f32; 3]; 3]) -> [f32; 3] {
    let [a, b, c] = t;
    let n = cross(sub(b, a), sub(c, a));
    let nn = dot(n, n);
    if nn > 1e-24 {
        let on = sub(p, scale(n, dot(sub(p, a), n) / nn));
        let inside = |a, b| dot(cross(sub(b, a), sub(on, a)), n) >= 0.0;
        if inside(a, b) && inside(b, c) && inside(c, a) {
            return on;
        }
    }
    let edge = |a: [f32; 3], b: [f32; 3]| {
        let ab = sub(b, a);
        let k = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-24)).clamp(0.0, 1.0);
        add(a, scale(ab, k))
    };
    let (mut best, mut far) = (a, f32::MAX);
    for q in [edge(a, b), edge(b, c), edge(c, a)] {
        let d = len(sub(q, p));
        if d < far {
            (best, far) = (q, d);
        }
    }
    best
}
