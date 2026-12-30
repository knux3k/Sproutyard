//! `read`: from file bytes to named, placed, shaded parts.
//!
//! Ownership, for readers from C: [`read`] borrows the file's bytes and returns one owned
//! [`CadModel`]. The parsed exchange structure and the decoded B-reps live only inside the call.
//! A solid placed twice is meshed once and kept in a table for the length of the call; each
//! placed part gets its own copy of the arrays, because the engine owns each part's arrays.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::mesh::{LocalMesh, mesh_brep, signed_volume};
use crate::model::{Decoder, Model, Transform, Units, decode_model};
use crate::shade::{Shaded, shade};
use crate::{Error, Options, Settings, p21, style};

/// One solid of the file as the engine draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct CadPart {
    /// Names from the top of the assembly down to the part, without the top product's own
    /// name, joined by `/` (`2_frame/wood_oak.014`). A part with no name is `@<instance id>`.
    /// A second solid in the same product adds `@<n>`.
    pub path: String,
    /// The last name of `path`.
    pub name: String,
    /// The solid's colour from the file's styles, or its first styled face's.
    pub colour: Option<[f32; 3]>,
    /// Where the part sits in the model: its own frame (row `i` is output component `i`), in
    /// millimetres. For parts made along a grain, local Z runs along it.
    pub frame: [[f64; 4]; 3],
    /// Vertex positions in the part's own frame, in millimetres.
    pub positions: Vec<[f32; 3]>,
    /// Unit normals of the true surface, outward.
    pub normals: Vec<[f32; 3]>,
    /// Triangles, counter-clockwise seen from outside.
    pub indices: Vec<u32>,
    /// Enclosed volume in mm³ (voids taken off).
    pub volume_mm3: f64,
    /// Coarser meshes of the same surfaces, one per [`crate::Settings::levels`] entry, each
    /// closed like the finest (AST-22). A level the mesher could not make repeats the one
    /// before it.
    pub levels: Vec<CadLevel>,
}

/// One coarser mesh of a part, in the part's frame like the finest.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CadLevel {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

/// A part that was not read, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub path: String,
    /// Stable code (`step.<kind>`) and a sentence.
    pub code: &'static str,
    pub reason: String,
}

/// Every solid of a STEP file, one per placed instance, in the file's assembly order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CadModel {
    pub parts: Vec<CadPart>,
    /// Parts skipped because their geometry could not be read or meshed.
    pub failed: Vec<Failure>,
}

/// A solid meshed once: its drawable mesh, its volume in mm³ and its colour.
struct Meshed {
    mesh: Shaded,
    levels: Vec<Shaded>,
    volume: f64,
    colour: Option<[f32; 3]>,
}

struct Placed {
    brep: u64,
    units: Units,
    transform: Transform,
    path: String,
}

/// Reads a STEP file. A file that cannot be read as a whole (not STEP, broken syntax, no
/// solid, an assembly that is out of bounds) is an [`Error`]; a solid that cannot be read or
/// meshed is a [`Failure`] and the others load.
pub fn read(bytes: &[u8], settings: &Settings) -> Result<CadModel, Error> {
    let options = settings.options()?;
    let smooth_cos = libm::cos(settings.smooth_angle_rad.clamp(0.0, std::f64::consts::PI));
    let x = p21::parse(bytes)?;
    let model = decode_model(&x)?;
    let colours = style::colours(&x);
    let d = Decoder::new(&x);
    let mut placed = Vec::new();
    for root in &model.roots {
        collect(&model, root.part, &root.transform, "", &mut placed)?;
    }
    let mut cache: HashMap<(u64, u64, u64), Result<Meshed, Failure>> = HashMap::new();
    let mut out = CadModel::default();
    let mut total = 0usize;
    for (solid, p) in placed.into_iter().enumerate() {
        let key = (p.brep, p.units.length_mm.to_bits(), p.units.angle_rad.to_bits());
        let entry = cache.entry(key).or_insert_with(|| {
            let budget = settings.max_triangles.saturating_sub(total);
            let fail = |code, reason: String| Failure {
                path: p.path.clone(),
                code,
                reason,
            };
            // A panic inside one solid's geometry fails that solid only (it is a bug to fix, and
            // a damaged file must never take the engine down).
            let made = catch_unwind(AssertUnwindSafe(|| -> Result<_, Error> {
                let b = d.brep(p.brep, p.units)?;
                let colour = colours.get(&p.brep).copied().or_else(|| {
                    b.shells
                        .iter()
                        .flat_map(|s| &s.faces)
                        .find_map(|f| colours.get(&f.id).copied())
                });
                let [finest, coarser @ ..] = options.as_slice() else {
                    return Err(Error::InvalidOptions("no mesher settings"));
                };
                let m: LocalMesh = mesh_brep(&b, finest, solid, Some(budget))?;
                let volume = signed_volume(&m.positions, &m.triangles);
                let mut made = m.triangles.len();
                let mut levels: Vec<Shaded> = Vec::with_capacity(coarser.len());
                let size = diagonal(&m.positions);
                for o in coarser {
                    let o = Options {
                        linear_deflection: o.linear_deflection.max(o.chord_share * size),
                        ..o.clone()
                    };
                    // A level the mesher refuses (a face too coarse to close, the budget)
                    // repeats the one before, so every level stays closed.
                    let left = budget.saturating_sub(made);
                    let level = match catch_unwind(AssertUnwindSafe(|| mesh_brep(&b, &o, solid, Some(left))))
                    {
                        Ok(Ok(l)) if l.triangles.len() <= m.triangles.len() => shade(&l, smooth_cos),
                        _ => match levels.last() {
                            Some(prev) => prev.clone(),
                            None => shade(&m, smooth_cos),
                        },
                    };
                    made = made.saturating_add(level.triangles.len());
                    levels.push(level);
                }
                Ok(Meshed {
                    mesh: shade(&m, smooth_cos),
                    levels,
                    volume,
                    colour,
                })
            }));
            match made {
                Ok(Ok(v)) => Ok(v),
                Ok(Err(e @ Error::TriangleLimit { .. })) => Err(fail("step.triangle_limit", e.to_string())),
                Ok(Err(e)) => Err(fail(e.code(), e.to_string())),
                Err(_) => Err(fail("step.internal", "the mesher stopped on this solid".into())),
            }
        });
        match entry {
            Ok(Meshed {
                mesh,
                levels,
                volume,
                colour,
            }) => {
                let coarser: usize = levels.iter().map(|l| l.triangles.len()).sum();
                total = total.saturating_add(mesh.triangles.len()).saturating_add(coarser);
                if total > settings.max_triangles {
                    return Err(Error::TriangleLimit {
                        count: total,
                        limit: settings.max_triangles,
                    });
                }
                if p.transform.m.iter().flatten().any(|v| !v.is_finite()) {
                    out.failed.push(Failure {
                        path: p.path,
                        code: "step.placement",
                        reason: "placement out of range".into(),
                    });
                    continue;
                }
                out.parts.push(part(p, mesh, levels, *volume, *colour));
            }
            // The limit bounds the whole file: a solid that would pass what is left of it ends the
            // read, as the running total does above.
            Err(f) if f.code == "step.triangle_limit" => {
                return Err(Error::TriangleLimit {
                    count: total.saturating_add(1),
                    limit: settings.max_triangles,
                });
            }
            Err(f) => out.failed.push(Failure {
                path: p.path,
                code: f.code,
                reason: f.reason.clone(),
            }),
        }
    }
    Ok(out)
}

/// The diagonal of the box around `points`, 0 for none.
fn diagonal(points: &[[f64; 3]]) -> f64 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    let (lo, hi) = points.iter().fold((*first, *first), |(lo, hi), p| {
        (
            [0, 1, 2].map(|i| lo[i].min(p[i])),
            [0, 1, 2].map(|i| hi[i].max(p[i])),
        )
    });
    let d = [0, 1, 2].map(|i| hi[i] - lo[i]);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

fn part(p: Placed, mesh: &Shaded, levels: &[Shaded], volume: f64, colour: Option<[f32; 3]>) -> CadPart {
    let f32s = |v: &[[f64; 3]]| -> Vec<[f32; 3]> { v.iter().map(|p| p.map(|c| c as f32)).collect() };
    let name = p.path.rsplit('/').next().unwrap_or("").to_string();
    CadPart {
        name,
        path: p.path,
        colour,
        frame: p.transform.m,
        positions: f32s(&mesh.positions),
        normals: f32s(&mesh.normals),
        indices: mesh.triangles.iter().flatten().copied().collect(),
        volume_mm3: volume,
        levels: levels
            .iter()
            .map(|l| CadLevel {
                positions: f32s(&l.positions),
                normals: f32s(&l.normals),
                indices: l.triangles.iter().flatten().copied().collect(),
            })
            .collect(),
    }
}

/// Every placed solid below `part`, with its path. `prefix` is the path of `part` itself.
fn collect(m: &Model, part: usize, t: &Transform, prefix: &str, out: &mut Vec<Placed>) -> Result<(), Error> {
    let p = &m.parts[part];
    for (k, &(brep, units)) in p.breps.iter().enumerate() {
        let mut path = if prefix.is_empty() {
            // A solid in the top product itself: named by its product, or by its id.
            p.name.clone().unwrap_or_else(|| format!("@{brep}"))
        } else {
            prefix.to_string()
        };
        if k > 0 {
            path.push_str(&format!("@{k}"));
        }
        out.push(Placed {
            brep,
            units,
            transform: t.clone(),
            path,
        });
    }
    for c in &p.children {
        let child = &m.parts[c.part];
        let name = c
            .name
            .as_ref()
            .or(child.name.as_ref())
            .cloned()
            .unwrap_or_else(|| format!("@{}", c.part));
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        collect(m, c.part, &t.compose(&c.transform), &path, out)?;
    }
    Ok(())
}
