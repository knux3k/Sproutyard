//! Lit pipeline variants per material (decision 0280): single- or double-sided, opaque or
//! blended. Cut-outs need no variant (the fragment shader discards below the material's
//! cutoff), except under multisampling with `AntiAliasing.cutouts` (REN-2, decision 0384):
//! the coverage variant turns alpha into sample coverage. Variants other than the plain one
//! are built the first time a frame draws them, so scenes without such materials pay
//! nothing.

use crate::assets::{AlphaMode, MaterialData};
use std::sync::OnceLock;

/// Number of variants: bit 0 = both faces drawn, bit 1 = blended, bit 2 = alpha to coverage
/// (cut-outs only, never with bit 1).
pub(crate) const VARIANTS: usize = 8;
pub(crate) const DOUBLE_SIDED: usize = 1;
pub(crate) const BLENDED: usize = 2;
pub(crate) const COVERAGE: usize = 4;

/// How one drawn part looks to the pipelines: its variant and whether it is cut out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct Look {
    pub variant: u8,
    pub masked: bool,
}

impl Look {
    pub fn blended(self) -> bool {
        self.variant as usize & BLENDED != 0
    }

    /// The variant to draw with: a cut-out takes the coverage variant when the frame asks
    /// for it (`coverage` is only true when the renderer multisamples).
    pub fn variant_with(self, coverage: bool) -> usize {
        let v = self.variant as usize;
        if coverage && self.masked && v & BLENDED == 0 {
            v | COVERAGE
        } else {
            v
        }
    }

    /// The look of a part drawn with its own material `m`, or with a `Material` override:
    /// an override keeps the part's sidedness, has no cut-out and blends when its base color
    /// is see-through.
    pub fn of(m: &MaterialData, over: Option<&engine_core::spatial::Material>) -> Self {
        let sides = if m.double_sided { DOUBLE_SIDED } else { 0 };
        match over {
            Some(o) => Self {
                variant: (sides | if o.base_color.a < 1.0 { BLENDED } else { 0 }) as u8,
                masked: false,
            },
            None => Self {
                variant: (sides
                    | if m.alpha_mode == AlphaMode::Blend {
                        BLENDED
                    } else {
                        0
                    }) as u8,
                masked: matches!(m.alpha_mode, AlphaMode::Mask { .. }),
            },
        }
    }
}

/// Culling, blending and depth writes of a variant.
pub(crate) fn state(
    variant: usize,
    depth: &wgpu::DepthStencilState,
) -> (
    Option<wgpu::Face>,
    Option<wgpu::BlendState>,
    wgpu::DepthStencilState,
) {
    let cull = if variant & DOUBLE_SIDED != 0 {
        None
    } else {
        Some(wgpu::Face::Back)
    };
    if variant & BLENDED != 0 {
        let depth = wgpu::DepthStencilState {
            depth_write_enabled: Some(false),
            ..depth.clone()
        };
        (cull, Some(wgpu::BlendState::ALPHA_BLENDING), depth)
    } else {
        (cull, None, depth.clone())
    }
}

/// Fragment entry point and multisampling of a variant: the coverage variant runs
/// `fs_coverage` with alpha to coverage on (which needs more than one sample).
pub(crate) fn fragment(
    variant: usize,
    multisample: wgpu::MultisampleState,
) -> (&'static str, wgpu::MultisampleState) {
    if variant & COVERAGE != 0 && multisample.count > 1 {
        let ms = wgpu::MultisampleState {
            alpha_to_coverage_enabled: true,
            ..multisample
        };
        ("fs_coverage", ms)
    } else {
        ("fs_main", multisample)
    }
}

type Make = Box<dyn Fn(usize, usize) -> wgpu::RenderPipeline + Send + Sync>;
/// The builder shared with a loading worker (decision 0919).
pub(crate) type SharedMake = std::sync::Arc<dyn Fn(usize, usize) -> wgpu::RenderPipeline + Send + Sync>;

/// Targets a pipeline draws into: the final format, the floating-point bloom target, and the
/// final format with both eyes in one pass (decision 0285).
pub(crate) const TARGETS: usize = 3;
pub(crate) const FINAL: usize = 0;
pub(crate) const HDR: usize = 1;
pub(crate) const STEREO: usize = 2;

/// One pipeline per variant and target, made on first use.
pub(crate) struct VariantPipelines {
    built: [[OnceLock<wgpu::RenderPipeline>; TARGETS]; VARIANTS],
    make: SharedMake,
}

impl VariantPipelines {
    /// `make(variant, target)` builds one; the plain variant's final and floating-point
    /// pipelines are built right away.
    pub fn new(make: Make) -> Self {
        let built: [[OnceLock<wgpu::RenderPipeline>; TARGETS]; VARIANTS] = Default::default();
        for t in [FINAL, HDR] {
            let _ = built[0][t].set(make(0, t));
        }
        Self {
            built,
            make: std::sync::Arc::from(make),
        }
    }

    /// The builder, for a loading worker to make a pipeline with off this thread; the result
    /// goes in with [`VariantPipelines::put`] (decision 0919).
    pub fn maker(&self) -> SharedMake {
        std::sync::Arc::clone(&self.make)
    }

    /// Keeps `pipeline` as `variant` into `target`, unless one was made meanwhile.
    pub fn put(&self, variant: usize, target: usize, pipeline: wgpu::RenderPipeline) {
        let _ = self.built[variant.min(VARIANTS - 1)][target.min(TARGETS - 1)].set(pipeline);
    }

    /// Whether the pipeline of `variant` into `target` is made.
    pub fn made(&self, variant: usize, target: usize) -> bool {
        self.built[variant.min(VARIANTS - 1)][target.min(TARGETS - 1)]
            .get()
            .is_some()
    }

    /// The pipeline of `variant` into `target` ([`FINAL`], [`HDR`] or [`STEREO`]).
    pub fn get(&self, variant: usize, target: usize) -> &wgpu::RenderPipeline {
        let t = target.min(TARGETS - 1);
        let v = variant.min(VARIANTS - 1);
        self.built[v][t].get_or_init(|| (self.make)(v, t))
    }
}
