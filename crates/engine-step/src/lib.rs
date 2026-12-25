//! STEP files (ISO 10303-21: the geometry of AP203, AP214 and AP242) read into closed,
//! named, coloured triangle meshes with normals from the true surfaces (decision 0790,
//! roadmap AST-17).
//!
//! ```no_run
//! let bytes = std::fs::read("building.step")?;
//! let model = engine_step::read(&bytes, &engine_step::Settings::default())?;
//! for part in &model.parts {
//!     println!("{}: {} triangles", part.path, part.indices.len() / 3);
//! }
//! for f in &model.failed {
//!     println!("skipped {}: {} ({})", f.path, f.reason, f.code);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The reader and mesher started from the source of stepmesh 0.2.0 (MIT OR Apache-2.0, its
//! licence texts beside this crate's manifest), chosen by the owner after a comparison of five
//! kernels (decision 0790). This crate adds per-part results, assembly paths, colours, surface
//! normals and maths that gives the same bits on every system (`det`).
//!
//! Every mesh is closed and consistently oriented (each edge used by two triangles, once each
//! way); a solid whose mesh would not be is reported, never returned open. Parsing is bounded:
//! nesting depth, instance counts, placed solids and triangles all have limits.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

mod det;
mod error;
mod fxhash;
mod geom;
pub mod grain;
mod mesh;
mod model;
mod p21;
mod read;
mod shade;
mod style;
pub mod wear;

pub use error::Error;
pub use read::{CadModel, CadPart, Failure, read};

/// How finely a file is meshed. Lengths are millimetres whatever the file's units.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Largest distance between the mesh and the true surface (chord tolerance).
    pub chord_mm: f64,
    /// Largest angle between neighbouring normals along a curve, in radians.
    pub angle_rad: f64,
    /// Faces whose normals meet within this angle at a point share a smooth normal there;
    /// sharper edges are split into hard edges.
    pub smooth_angle_rad: f64,
    /// Most triangles a file may make; past this the file is refused.
    pub max_triangles: usize,
}

impl Default for Settings {
    /// For a model 0.2 to 0.6 m tall seen from about 0.3 m: 0.25 mm off the surface (under a
    /// pixel at that distance on a 1080-line view with a 60 degree field, where a pixel is about
    /// 0.32 mm) and 20 degrees along a curve. Finer only adds triangles nobody sees.
    fn default() -> Self {
        Settings {
            chord_mm: 0.25,
            angle_rad: 0.35,
            smooth_angle_rad: 0.26,
            max_triangles: 4_000_000,
        }
    }
}

impl Settings {
    fn options(&self) -> Result<Options, Error> {
        let positive = |v: f64| v.is_finite() && v > 0.0;
        if !positive(self.chord_mm) {
            return Err(Error::InvalidOptions("chord_mm must be finite and positive"));
        }
        if !positive(self.angle_rad) || self.angle_rad > std::f64::consts::PI {
            return Err(Error::InvalidOptions("angle_rad must be in (0, pi]"));
        }
        if !(self.smooth_angle_rad.is_finite() && self.smooth_angle_rad >= 0.0) {
            return Err(Error::InvalidOptions(
                "smooth_angle_rad must be finite and not negative",
            ));
        }
        Ok(Options {
            linear_deflection: self.chord_mm,
            angular_deflection: self.angle_rad,
            max_triangles: Some(self.max_triangles),
            // CAD kernels keep edges within their modelling tolerance of the surfaces, which can
            // pass the chord tolerance; such a face is meshed to the tolerance plus its gap.
            max_boundary_gap: Some(0.05),
        })
    }
}

/// The mesher's tolerances (the kernel's own names).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Options {
    pub linear_deflection: f64,
    pub angular_deflection: f64,
    pub max_triangles: Option<usize>,
    pub max_boundary_gap: Option<f64>,
}

/// The kernel's own defaults, which its unit tests were written against.
#[cfg(test)]
impl Default for Options {
    fn default() -> Self {
        Options {
            linear_deflection: 0.003,
            angular_deflection: 0.5,
            max_triangles: None,
            max_boundary_gap: None,
        }
    }
}
