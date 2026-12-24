//! Tessellation of B-rep solids.

mod check;
mod clean;
mod edges;
mod face;
mod param;
mod seam;
mod solid;

pub(crate) use check::signed_volume;
pub(crate) use solid::{LocalMesh, mesh_brep};
