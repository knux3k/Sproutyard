//! The `nav` debug layer (package TLS-2, decision 0631): where each agent is going.
//!
//! For every agent that is walking, a line along the route it would plan from where it
//! stands (`find_path`: green while it reaches the goal, orange while it can only get
//! close, red when it cannot), a ring at the goal, and a ring for every `NavObstacle`.
//! Read-only; at most 64 agents a frame, because each one searches a route.
//!
//! Ownership: the function borrows the world and appends to the caller's list.

use crate::{NavAgent, NavAgentState, NavObstacle, NavStatus, find_path};
use bevy_ecs::prelude::*;
use engine_core::active::Off;
use engine_core::debug::{DebugLayers, DebugList, colors};
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;

/// Agents drawn per frame.
const MAX_AGENTS: usize = 64;
const MAX_OBSTACLES: usize = 512;

pub(crate) fn install(world: &mut World) {
    DebugLayers::add(
        world,
        "nav",
        "each walking agent's route and goal, and obstacle rings",
        nav,
    );
}

fn nav(world: &World, out: &mut DebugList) {
    if let Some(mut q) =
        world.try_query_filtered::<(&SceneId, &NavAgent, &NavAgentState, &Transform), Without<Off>>()
    {
        let mut rows: Vec<_> = q
            .iter(world)
            .filter(|r| {
                matches!(
                    r.2.status,
                    NavStatus::Moving | NavStatus::Partial | NavStatus::Waiting | NavStatus::Unreachable
                )
            })
            .collect();
        rows.sort_by_key(|r| r.0.0);
        for (_, a, state, t) in rows.into_iter().take(MAX_AGENTS) {
            let here = [t.translation.x, t.translation.y, t.translation.z];
            let goal = [a.goal.x, a.goal.y, a.goal.z];
            let color = match state.status {
                NavStatus::Unreachable => colors::RED,
                NavStatus::Partial => colors::ORANGE,
                _ => colors::GREEN,
            };
            match find_path(world, a.surface.0, here, goal) {
                Some((pts, _)) => {
                    let mut last = here;
                    for p in pts {
                        out.line(last, p, color);
                        last = p;
                    }
                }
                None => out.line(here, goal, color),
            }
            out.sphere(goal, a.radius.max(0.1), color);
        }
    }
    if let Some(mut q) = world.try_query_filtered::<(&SceneId, &NavObstacle, &Transform), Without<Off>>() {
        let mut rows: Vec<_> = q.iter(world).collect();
        rows.sort_by_key(|r| r.0.0);
        for (_, o, t) in rows.into_iter().take(MAX_OBSTACLES) {
            out.sphere(
                [t.translation.x, t.translation.y, t.translation.z],
                o.radius,
                colors::MAGENTA,
            );
        }
    }
}
