//! What changed on an area between the last navigation step and a snapshot (decision 0952).
//!
//! Obstacles, cost boxes and links are read from their components once a step. One that a script
//! or a tool moved after the step is no longer where the grid has it stamped; the next step sees
//! the difference and tells routes. A snapshot holds the components only, so it notes here how
//! the last step saw each one that differs. A load stamps those as they were, and the step after
//! it finds the same differences.
//!
//! Memory: [`Since`] owns plain keys of what differs, usually nothing; it lives for one save or
//! one load.

use crate::costs::{Found, boxes_of, key_of};
use crate::{
    CostQuery, LinkKey, LinkQuery, NavCost, NavLink, NavLinkKind, NavObstacle, NavWorld, ObstacleQuery,
    Placed, link_key, links_of, obstacle_key, obstacles_of,
};
use bevy_ecs::prelude::World;
use engine_core::builtin::SceneRef;
use engine_core::ground::GroundChanges;
use engine_core::spatial::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Id, and the surface and key the last step had it by; `None`: it had none.
type Was<K> = Vec<(u64, Option<(u64, K)>)>;

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Since {
    obstacles: Was<[u32; 5]>,
    costs: Was<[u32; 7]>,
    /// All links as last placed, when any differs.
    links: Option<Vec<(u64, LinkKey)>>,
    /// Surfaces with changes marked after the step (a probe asked for by a script): the cells,
    /// or `None` for the whole area.
    marked: Vec<(u64, Option<Vec<u32>>)>,
    /// Links and costs are to be placed again.
    stale: bool,
    /// The first ground change not read yet, while one waits (decision 0897).
    pub ground: Option<u64>,
}

/// The ids whose value now is not the one it was, with that one.
fn differ<K: Copy + PartialEq>(now: &BTreeMap<u64, (u64, K)>, was: &BTreeMap<u64, (u64, K)>) -> Was<K> {
    let mut out: Was<K> = was
        .iter()
        .filter(|(id, v)| now.get(id) != Some(v))
        .map(|(id, v)| (*id, Some(*v)))
        .collect();
    let new = now.keys().filter(|id| !was.contains_key(id));
    out.extend(new.map(|id| (*id, None)));
    out
}

/// `found` with every one of `was` put back as it was; in id order.
fn put_back<K, T>(
    was: &Was<K>,
    found: Vec<T>,
    id: impl Fn(&T) -> u64,
    of: impl Fn(u64, u64, &K) -> T,
) -> Vec<T> {
    let other: BTreeMap<u64, Option<&(u64, K)>> = was.iter().map(|(id, v)| (*id, v.as_ref())).collect();
    let mut out: Vec<T> = found
        .into_iter()
        .filter(|f| !other.contains_key(&id(f)))
        .collect();
    out.extend(
        other
            .iter()
            .filter_map(|(id, v)| v.map(|(surface, k)| of(*id, *surface, k))),
    );
    out.sort_by_key(|f| id(f));
    out
}

fn point(k: &[u32]) -> [f32; 3] {
    [k[0], k[1], k[2]].map(f32::from_bits)
}

fn vec3(k: &[u32]) -> Vec3 {
    let [x, y, z] = point(k);
    Vec3::new(x, y, z)
}

impl Since {
    /// What of the world differs from how the last step saw it.
    pub fn of(world: &World, nav: &NavWorld) -> Self {
        let obstacles = ObstacleQuery::try_new(world).map(|mut q| obstacles_of(world, &mut q));
        let now = obstacles.unwrap_or_default();
        let now = now
            .iter()
            .filter(|(_, o, _)| nav.surfaces.contains_key(&o.surface.0))
            .map(|(id, o, p)| (*id, (o.surface.0, obstacle_key(o, *p))))
            .collect();
        let was = nav.obstacles.iter().map(|(id, o)| (*id, (o.surface, o.key)));
        let obstacles = differ(&now, &was.collect());

        let costs = CostQuery::try_new(world).map(|mut q| boxes_of(world, &mut q));
        let now = costs.unwrap_or_default();
        let now = now.iter().map(|(id, c, p)| (*id, (c.surface.0, key_of(c, *p))));
        let was = nav.costs.iter().map(|b| (b.id, (b.surface, b.key)));
        let costs = differ(&now.collect(), &was.collect());

        let links = LinkQuery::try_new(world).map(|mut q| links_of(world, &mut q));
        let links = links.unwrap_or_default();
        let same = links.len() == nav.links.len()
            && links
                .iter()
                .zip(&nav.links)
                .all(|((id, l), was)| (*id, link_key(l)) == *was);
        // A copy: the snapshot keeps the links as they were placed.
        let links = (!same).then(|| nav.links.clone());

        // Ground read since the step says so by itself (`GroundRt::read`).
        let marked = nav
            .surfaces
            .iter()
            .filter(|(_, s)| s.changed() && !s.ground.as_ref().is_some_and(|g| g.read))
            .map(|(id, s)| (*id, (!s.dirty).then(|| s.dirty_cells.clone())))
            .collect();
        Self {
            obstacles,
            costs,
            links,
            marked,
            stale: nav.stale,
            ground: GroundChanges::owed(world, nav.ground_seen),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.obstacles.is_empty()
            && self.costs.is_empty()
            && self.links.is_none()
            && self.marked.is_empty()
            && !self.stale
            && self.ground.is_none()
    }

    /// The obstacles as the last step saw them, from those there are now.
    pub fn obstacles_then(&self, now: Vec<Placed>) -> Vec<Placed> {
        put_back(
            &self.obstacles,
            now,
            |f| f.0,
            |id, surface, k| {
                let obstacle = NavObstacle {
                    surface: SceneRef(surface),
                    radius: f32::from_bits(k[3]),
                };
                (id, obstacle, point(k))
            },
        )
    }

    /// The cost boxes as the last step saw them.
    pub fn costs_then(&self, now: Vec<Found>) -> Vec<Found> {
        put_back(
            &self.costs,
            now,
            |f| f.0,
            |id, surface, k| {
                let cost = NavCost {
                    surface: SceneRef(surface),
                    size: vec3(&k[3..]),
                    cost: f32::from_bits(k[6]),
                };
                (id, cost, point(k))
            },
        )
    }

    /// The links as the last step placed them.
    pub fn links_then(&self, now: Vec<(u64, NavLink)>) -> Vec<(u64, NavLink)> {
        let Some(was) = &self.links else {
            return now;
        };
        was.iter()
            .map(|(id, k)| {
                let kinds = [
                    NavLinkKind::Jump,
                    NavLinkKind::Drop,
                    NavLinkKind::Ladder,
                    NavLinkKind::Door,
                ];
                let link = NavLink {
                    surface: SceneRef(u64::from(k[9]) | u64::from(k[10]) << 32),
                    from: vec3(k),
                    to: vec3(&k[3..]),
                    kind: kinds
                        .into_iter()
                        .find(|v| *v as u32 == k[6])
                        .unwrap_or(NavLinkKind::Jump),
                    cost: f32::from_bits(k[7]),
                    both_ways: k[8] & 1 != 0,
                    open: k[8] & 2 != 0,
                };
                (*id, link)
            })
            .collect()
    }

    /// Marks what was marked, and nothing else but ground read since the step (decision 0494).
    pub fn mark(self, nav: &mut NavWorld) {
        for s in nav.surfaces.values_mut() {
            s.dirty = s.ground.as_ref().is_some_and(|g| g.read);
            s.dirty_cells.clear();
        }
        for (id, cells) in self.marked {
            let Some(s) = nav.surfaces.get_mut(&id) else {
                continue;
            };
            let known = |l: &Vec<u32>| l.iter().all(|&c| (c as usize) < s.grid.cells());
            match cells.filter(known) {
                Some(cells) => s.mark_cells(&cells),
                None => s.dirty = true,
            }
        }
        nav.stale = self.stale;
    }
}
