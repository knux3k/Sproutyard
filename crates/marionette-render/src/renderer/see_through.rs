//! See-through models (decision 0280, file split by decision 0405): drawn after everything
//! opaque and after the sky, one instance per draw, farthest first.

use super::meshes::{DrawCall, Phase};
use super::opaque::{Instances, Meshes};
use super::{At, FramePlan, RenderStats, Renderer};
use glam::Vec3;

/// Orders the frame's draws: opaque and cut-out ones, then see-through ones by distance from
/// `eye`, then blended game shaders. Runs before the instances are uploaded.
pub(super) fn prepare(meshes: &mut Meshes, inst: &Instances, eye: Vec3) {
    // See-through materials (decision 0280) draw after everything opaque, one instance per
    // draw, farthest from the first view first, so what is behind shows through what is in
    // front. They cast no shadows, so their shadow-only instances are dropped. Blended game
    // shaders follow them, in group order (instance ranges stay put).
    let placed = inst.placed();
    let (mut opaque, mut blended): (Vec<DrawCall>, Vec<DrawCall>) = std::mem::take(&mut meshes.calls)
        .into_iter()
        .partition(|c| !c.look.blended() || c.game.is_some());
    let mut sorted: Vec<(f32, DrawCall)> = Vec::new();
    for c in blended.drain(..) {
        for k in c.instances.start..c.instances.start + c.seen {
            let m = &placed.get(k).model;
            let d = Vec3::new(m[3][0], m[3][1], m[3][2]).distance_squared(eye);
            sorted.push((
                d,
                DrawCall {
                    instances: k..k + 1,
                    seen: 1,
                    ..c.clone()
                },
            ));
        }
    }
    // Stable: equal distances keep instance order, so frames are reproducible.
    sorted.sort_by(|a, b| b.0.total_cmp(&a.0));
    let game_blended = |c: &DrawCall| {
        c.game
            .is_some_and(|(g, _)| g.options.blend != marionette_core::shader::ShaderBlend::Opaque)
    };
    opaque.sort_by_key(game_blended);
    let first_game_blended = opaque.iter().position(game_blended).unwrap_or(opaque.len());
    let game_tail = opaque.split_off(first_game_blended);
    meshes.first_blended = opaque.len();
    meshes.calls = opaque;
    meshes.calls.extend(sorted.into_iter().map(|(_, c)| c));
    meshes.calls.extend(game_tail);
}

/// The see-through draws, lit, into a view.
pub(super) fn draw(
    _r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    plan.meshes.draw_lit(
        pass,
        (&plan.lit.pbr, plan.skinned_lit),
        at.group,
        at.offset,
        plan.lights_group,
        (at.target, Phase::Blended, at.layers),
        stats,
    );
}
