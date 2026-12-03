//! A pass that exists only in tests (decision 0405). It shows what adding a pass takes: this
//! file and one line in the pass list (`draw_world` in `renderer.rs`). When turned on, it
//! covers the final target of every view with one color.
//!
//! Its pipeline is built on first use behind a `OnceLock`, so the pass needs no `prepare`
//! step and the `Renderer` only holds the switch and the lazily made pipeline.

use super::{At, FramePlan, RenderStats, Renderer, variants};
use std::sync::OnceLock;

/// The color the test pass writes (magenta: no scene uses it).
const COLOR: [f32; 4] = [1.0, 0.0, 1.0, 1.0];

#[derive(Default)]
pub(super) struct TestPass {
    pub on: bool,
    pipeline: OnceLock<wgpu::RenderPipeline>,
}

/// A full-screen triangle in [`COLOR`] over the final target; nothing while off.
pub(super) fn draw(
    r: &Renderer,
    _plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    if !r.test_pass.on || at.target != variants::FINAL {
        return;
    }
    let pipeline = r.test_pass.pipeline.get_or_init(|| pipeline(r));
    pass.set_pipeline(pipeline);
    pass.draw(0..3, 0..1);
    stats.draw_calls += 1;
}

fn pipeline(r: &Renderer) -> wgpu::RenderPipeline {
    let device = &r.shared.device;
    let [cr, cg, cb, ca] = COLOR;
    let source = format!(
        "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
            let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
            return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
        }}
        @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>({cr:?}, {cg:?}, {cb:?}, {ca:?}); }}"
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("test pass"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("test pass"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            depth_compare: Some(wgpu::CompareFunction::Always),
            ..super::depth_stencil(false)
        }),
        multisample: wgpu::MultisampleState {
            count: r.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: r.color_format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use crate::{Gpu, Offscreen, extract};
    use marionette_core::{Sim, default_registry};
    use std::path::Path;

    #[test]
    fn a_pass_is_one_file_and_one_line_in_the_list() {
        let gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(e) if std::env::var("MARIONETTE_REQUIRE_GPU").as_deref() != Ok("1") => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("GPU required but unavailable: {e}"),
        };
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let text = std::fs::read_to_string(examples.join("primitives.scene.json")).unwrap();
        let sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
        let frame = extract(&sim.world);
        let mut off = Offscreen::new(&gpu, 64, 36, 4, examples);
        let before = off.render(&gpu, &frame, None).unwrap();
        let plain = off.read_pixels(&gpu).unwrap();
        assert!(
            plain.chunks(4).any(|p| p != [255, 0, 255, 255]),
            "the scene draws something"
        );

        off.renderer.test_pass.on = true;
        let with = off.render(&gpu, &frame, None).unwrap();
        assert_eq!(with.draw_calls, before.draw_calls + 1, "one more draw per view");
        let covered = off.read_pixels(&gpu).unwrap();
        assert!(
            covered.chunks(4).all(|p| p == [255, 0, 255, 255]),
            "the pass covers the view"
        );

        off.renderer.test_pass.on = false;
        off.render(&gpu, &frame, None).unwrap();
        assert_eq!(
            off.read_pixels(&gpu).unwrap(),
            plain,
            "off, the frame is as before"
        );
    }
}
