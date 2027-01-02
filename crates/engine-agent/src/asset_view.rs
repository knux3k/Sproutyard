//! Looking at one model without building a scene (package AST-16, decision 0564).
//!
//! `asset_view` puts the model in a fixed studio — one sun, soft ambient light, a ground grid
//! of 1 m squares at the model's feet and an orange bar 1 m tall beside it, so size is read
//! off the picture — and draws named shots (front, side, top, three-quarter), a turntable
//! strip of eight turns, or one sheet of them all, in a mode: lit, unlit, wireframe, normals,
//! vertex colours, a UV checker, or a detail level. The camera frames the model's bounds, so
//! the model fills each shot whatever its size and the grid shows the size.
//!
//! The same studio drives `sproutyard view` ([`Viewer`]): an orbit camera over the same
//! scene, modes and shots on keys, hot reload when the file changes, and approve or reject on
//! keys. `asset_view_control` lets an agent set what an open window shows and read back what
//! it shows, through two small files under `.sproutyard/view/`.
//!
//! Ownership, for readers from C: a [`Studio`] owns its scratch scene (a few entities as JSON
//! values) and its [`Framing`] (plain numbers). A drawing call builds one `Sim` from it, moves
//! its camera per shot, and keeps one offscreen renderer for all shots of the call (its model
//! cache then loads the file once). Pixels are owned `Vec<u8>` buffers, dropped once encoded.

use crate::asset_bench::{self, Bounds, ShotDiff};
use crate::asset_verdict::{self, Verdict, VerdictRow};
use crate::observe::{parse_size, render_debug, with_kept};
use crate::{Agent, Op, codes, op, sha256_hex};
use engine_core::scene::{Scene, SceneEntity, SceneId};
use engine_core::spatial::{Quat, Transform, Vec3};
use engine_core::{Diagnostic, Errors, Sim};
use engine_render::assets::encode_png;
use engine_render::{DebugView, Offscreen};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Vertical field of view of the studio camera, degrees.
const FOV_DEG: f32 = 35.0;
/// Frames of the turntable, evenly turned.
pub const TURNTABLE: usize = 8;
/// Pitch of the turntable frames, degrees.
const TURNTABLE_PITCH: f32 = 20.0;
/// Scene id of the studio camera; the model's entities start at `FIRST_MODEL`.
pub const CAMERA_ID: u64 = 1;
const FIRST_MODEL: u64 = 10;
/// Largest tile side in a sheet or strip, pixels.
const MAX_TILE: u32 = 1024;
/// Folder for the pictures `asset_view` writes.
const OUT_DIR: &str = ".sproutyard/asset-view";
/// Folder for the difference images `asset_compare` writes.
const COMPARE_DIR: &str = ".sproutyard/asset-compare";
/// The window's control and state files (`asset_view_control`).
pub const CONTROL_FILE: &str = ".sproutyard/view/control.json";
pub const STATE_FILE: &str = ".sproutyard/view/window.json";
/// A window whose state file is older than this is taken as closed.
const OPEN_FOR: Duration = Duration::from_secs(5);
/// Largest control or state file read.
const CONTROL_BYTES: u64 = 16 * 1024;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "asset_view",
            "Draw one glTF model alone in a fixed studio (sun, ground grid of 1 m squares, an orange 1 m bar) to PNG files under `.sproutyard/asset-view`: a named shot (front, side, top, three_quarter), the turntable strip or one sheet of them all (default), in a mode (lit, unlit, wireframe, normals, vertex_colours, uv_checker) or at a detail level (`lod`). `orbit` reproduces an open `sproutyard view` window.",
            false,
            asset_view,
        ),
        op(
            "asset_view_control",
            "Set what an open `sproutyard view` window shows (model, shot, mode, lod, orbit) and read back what it shows (model, version, mode, orbit, verdict). With no fields it only reads. Draw the same picture with `asset_view` and the returned `orbit`.",
            false,
            control_op,
        ),
    ]
}

// What a picture shows. Plain comments, not docs, on these schema types: a doc comment is
// copied into every tool listing that uses the type.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    // The studio light on the model's own materials.
    #[default]
    Lit,
    // Base colour times textures, no light.
    Unlit,
    // Triangle edges in white over the dimmed base colour (needs line drawing on the device).
    Wireframe,
    // World-space normals as colour: a flipped face shows the opposite colour of its
    // neighbours.
    Normals,
    // Only the vertex colours (white where a mesh has none).
    VertexColours,
    // An 8 by 8 checker per texture coordinate unit on every part: stretched or seamed UVs
    // show as bent or broken squares.
    UvChecker,
}

impl Mode {
    pub const ALL: [Mode; 6] = [
        Self::Lit,
        Self::Unlit,
        Self::Wireframe,
        Self::Normals,
        Self::VertexColours,
        Self::UvChecker,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Lit => "lit",
            Self::Unlit => "unlit",
            Self::Wireframe => "wireframe",
            Self::Normals => "normals",
            Self::VertexColours => "vertex_colours",
            Self::UvChecker => "uv_checker",
        }
    }
    /// The renderer's debug view for the mode, if it needs one.
    pub fn debug_view(self) -> Option<DebugView> {
        match self {
            Self::Lit | Self::UvChecker => None,
            Self::Unlit | Self::VertexColours => Some(DebugView::BaseColour),
            Self::Wireframe => Some(DebugView::Wireframe),
            Self::Normals => Some(DebugView::Normals),
        }
    }
}

// A named camera place around the model.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shot {
    // From +Z, level: the model's front in glTF's convention.
    Front,
    // From +X, level.
    Side,
    // From above, front at the bottom of the picture.
    Top,
    // From front right, a little above.
    ThreeQuarter,
}

impl Shot {
    pub const ALL: [Shot; 4] = [Self::Front, Self::Side, Self::Top, Self::ThreeQuarter];
    pub fn name(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Side => "side",
            Self::Top => "top",
            Self::ThreeQuarter => "three_quarter",
        }
    }
    pub fn orbit(self) -> Orbit {
        let (yaw, pitch) = match self {
            Self::Front => (0.0, 0.0),
            Self::Side => (90.0, 0.0),
            Self::Top => (0.0, 90.0),
            Self::ThreeQuarter => (40.0, 25.0),
        };
        Orbit {
            yaw,
            pitch,
            zoom: 1.0,
        }
    }
}

// Camera around the model's centre: `yaw` degrees from the front, `pitch` degrees up (90
// looks down), `zoom` times closer than the framing distance.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    #[serde(default = "one")]
    pub zoom: f32,
}

fn one() -> f32 {
    1.0
}

impl Orbit {
    /// The same place with every number in range: yaw 0..360, pitch -89..90, zoom 0.1..20.
    pub fn clamped(self) -> Self {
        let finite = |v: f32, d: f32| if v.is_finite() { v } else { d };
        Self {
            yaw: finite(self.yaw, 0.0).rem_euclid(360.0),
            pitch: finite(self.pitch, 0.0).clamp(-89.0, 90.0),
            zoom: finite(self.zoom, 1.0).clamp(0.1, 20.0),
        }
    }
}

/// The box the camera frames and the studio is laid around.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Framing {
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

impl Framing {
    fn from_bounds(b: Bounds) -> Self {
        Self { lo: b.min, hi: b.max }
    }
    /// Both boxes in one.
    fn union(a: Self, b: Self) -> Self {
        Self {
            lo: [0, 1, 2].map(|i| a.lo[i].min(b.lo[i])),
            hi: [0, 1, 2].map(|i| a.hi[i].max(b.hi[i])),
        }
    }
    fn centre(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| (self.lo[i] + self.hi[i]) * 0.5)
    }
    /// Half the box's diagonal, never below 1 mm.
    fn radius(&self) -> f32 {
        let d = [0, 1, 2].map(|i| self.hi[i] - self.lo[i]);
        (0.5 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()).max(0.001)
    }
    fn distance(&self, zoom: f32) -> f32 {
        self.radius() / (FOV_DEG.to_radians() * 0.5).sin() * 1.05 / zoom
    }
}

/// Camera position and rotation (x, y, z, w) for `orbit` around `f`.
pub fn camera_place(f: &Framing, orbit: Orbit) -> ([f32; 3], [f32; 4]) {
    let o = orbit.clamped();
    let (yaw, pitch) = (o.yaw.to_radians(), o.pitch.min(89.99).to_radians());
    let c = f.centre();
    let d = f.distance(o.zoom);
    let dir = [pitch.cos() * yaw.sin(), pitch.sin(), pitch.cos() * yaw.cos()];
    let pos = [0, 1, 2].map(|i| c[i] + dir[i] * d);
    (pos, look_rotation(dir.map(|v| -v), yaw))
}

/// The rotation that turns the camera's -Z onto `forward` with +Y as near to world up as it
/// can be; looking straight down, the picture's up is the way `yaw` faces away from the
/// camera.
fn look_rotation(forward: [f32; 3], yaw: f32) -> [f32; 4] {
    let f = normalize(forward);
    let up = if f[1].abs() > 0.999 {
        [-yaw.sin(), 0.0, -yaw.cos()]
    } else {
        [0.0, 1.0, 0.0]
    };
    let r = normalize(cross(f, up));
    let u = cross(r, f);
    let b = f.map(|v| -v);
    // Rotation matrix with columns r, u, b, to a quaternion (Shepperd's method).
    let (m00, m11, m22) = (r[0], u[1], b[2]);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(u[2] - b[1]) / s, (b[0] - r[2]) / s, (r[1] - u[0]) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [0.25 * s, (u[0] + r[1]) / s, (b[0] + r[2]) / s, (u[2] - b[1]) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(u[0] + r[1]) / s, 0.25 * s, (b[1] + u[2]) / s, (b[0] - r[2]) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(b[0] + r[2]) / s, (b[1] + u[2]) / s, 0.25 * s, (r[1] - u[0]) / s]
    };
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3])
        .sqrt()
        .max(1e-12);
    q.map(|v| v / n)
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    v.map(|x| x / n)
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The scratch scene around one model.
pub struct Studio {
    pub scene: Scene,
    pub framing: Framing,
    pub mode: Mode,
}

fn v3(v: [f32; 3]) -> Value {
    json!({"x": v[0], "y": v[1], "z": v[2]})
}
fn rgba(r: f32, g: f32, b: f32) -> Value {
    json!({"r": r, "g": g, "b": b, "a": 1.0})
}
fn transform(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Value {
    json!({"translation": v3(t), "rotation": {"x": q[0], "y": q[1], "z": q[2], "w": q[3]}, "scale": v3(s)})
}
fn entity(id: u64, name: &str, components: Vec<(&str, Value)>) -> SceneEntity {
    SceneEntity {
        id,
        name: Some(name.to_string()),
        components: components.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    }
}

/// The model assets one picture draws: the file, or for an authored detail level the nodes
/// named for it (`file#@n#only`, decision 0548).
fn model_assets(path: &Path, rel: &str, lod: Option<u32>) -> Result<(Vec<String>, bool), Errors> {
    let Some(level) = lod else {
        return Ok((vec![rel.to_string()], false));
    };
    let detail = engine_assets::model_detail::model_detail(path)
        .map_err(|m| Errors::from(Diagnostic::error(asset_bench::codes::NOT_MODEL, m).file(rel)))?;
    let authored = detail.parts.iter().any(|p| p.level.is_some());
    if !authored {
        // Levels the renderer makes: forced through `LevelOfDetail` below.
        return Ok((vec![rel.to_string()], false));
    }
    let mut nodes: Vec<usize> = detail
        .parts
        .iter()
        .filter(|p| p.level.is_none_or(|l| l == level))
        .map(|p| p.node)
        .collect();
    nodes.dedup();
    if nodes.is_empty() {
        return Err(
            Diagnostic::error(codes::BAD_INPUT, format!("`{rel}` has no detail level {level}"))
                .fix("`asset_stats` lists the levels")
                .into(),
        );
    }
    Ok((
        nodes.into_iter().map(|n| format!("{rel}#@{n}#only")).collect(),
        true,
    ))
}

/// Lays out the studio for the model `rel` (project-relative) in `mode`, framing `frame` when
/// given (two models compared share one frame), else the model's own bounds.
pub fn studio(
    agent: &Agent,
    rel: &str,
    mode: Mode,
    lod: Option<u32>,
    frame: Option<Framing>,
) -> Result<Studio, Errors> {
    let path = asset_bench::model_path(agent, rel)?;
    let (assets, authored) = model_assets(&path, rel, lod)?;
    let framing = match frame {
        Some(f) => f,
        None => {
            let mut f: Option<Framing> = None;
            for a in &assets {
                let (lo, hi) = engine_assets::load_bounds(a, agent.root()).map_err(|m| {
                    Errors::from(Diagnostic::error(asset_bench::codes::NOT_MODEL, m).file(rel))
                })?;
                let this = Framing {
                    lo: lo.to_array(),
                    hi: hi.to_array(),
                };
                f = Some(f.map_or(this, |g| Framing::union(g, this)));
            }
            f.unwrap_or(Framing {
                lo: [-0.5; 3],
                hi: [0.5; 3],
            })
        }
    };
    let r = framing.radius();
    let c = framing.centre();
    let d = framing.distance(1.0);
    let mut entities = vec![
        entity(
            CAMERA_ID,
            "studio camera",
            vec![
                (
                    "Camera",
                    json!({"clear_color": rgba(0.16, 0.17, 0.19),
                           "projection": {"Perspective": {"fov_y_degrees": FOV_DEG,
                               "near": (r * 0.01).max(0.0005), "far": d * 20.0 + r * 40.0}}}),
                ),
                (
                    "Transform",
                    transform([c[0], c[1], c[2] + d], [0.0, 0.0, 0.0, 1.0], [1.0; 3]),
                ),
            ],
        ),
        entity(
            2,
            "studio sun",
            vec![(
                "DirectionalLight",
                json!({"direction": v3([-0.45, -0.8, -0.4]), "color": rgba(1.0, 0.98, 0.95), "illuminance": 1.3}),
            )],
        ),
    ];
    // Ground: 1 m squares (the built-in checker has 8 by 8 squares per repeat), a whole
    // number of metres wide, centred under the model on whole metres so squares line up with
    // the world's metres.
    let side = ((r * 8.0 / 8.0).ceil() * 8.0).max(8.0);
    entities.push(entity(
        3,
        "studio ground",
        vec![
            ("Model", json!({"asset": "primitive:plane"})),
            (
                "Transform",
                transform(
                    [c[0].round(), framing.lo[1] - r * 0.002, c[2].round()],
                    [0.0, 0.0, 0.0, 1.0],
                    [side, 1.0, side],
                ),
            ),
            (
                "Material",
                json!({"base_color": rgba(0.5, 0.5, 0.52), "metallic": 0.0, "roughness": 0.95}),
            ),
            ("MaterialTextures", textures("builtin:checker")),
            ("WorldTiling", json!({"metres": 8.0})),
        ],
    ));
    // The 1 m bar, beside the model on its right.
    let gap = (r * 0.25).max(0.1);
    entities.push(entity(
        4,
        "studio metre",
        vec![
            ("Model", json!({"asset": "primitive:cube"})),
            (
                "Transform",
                transform(
                    [framing.hi[0] + gap, framing.lo[1] + 0.5, c[2]],
                    [0.0, 0.0, 0.0, 1.0],
                    [0.04, 1.0, 0.04],
                ),
            ),
            (
                "Material",
                json!({"base_color": rgba(1.0, 0.45, 0.05), "metallic": 0.0, "roughness": 0.6}),
            ),
        ],
    ));
    for (i, asset) in assets.iter().enumerate() {
        let mut comps = vec![
            ("Model", json!({"asset": asset})),
            ("Transform", transform([0.0; 3], [0.0, 0.0, 0.0, 1.0], [1.0; 3])),
        ];
        match mode {
            Mode::VertexColours => {
                comps.push((
                    "Material",
                    json!({"base_color": rgba(1.0, 1.0, 1.0), "metallic": 0.0, "roughness": 1.0}),
                ));
                comps.push(("MaterialTextures", textures("builtin:white")));
            }
            Mode::UvChecker => {
                comps.push(("MaterialTextures", textures("builtin:checker")));
            }
            _ => {}
        }
        entities.push(entity(FIRST_MODEL + i as u64, "model", comps));
    }
    let mut scene = Scene {
        entities,
        ..Scene::default()
    };
    scene.resources.insert(
        "AmbientLight".into(),
        json!({"color": rgba(0.85, 0.88, 0.95), "intensity": 0.3}),
    );
    if let Some(level) = lod.filter(|_| !authored) {
        // Every part at the forced level: the screen-size limits above any real size.
        let (medium, low) = if level >= 2 {
            (100.0, 100.0)
        } else if level == 1 {
            (100.0, 0.0)
        } else {
            (0.0, 0.0)
        };
        scene.resources.insert(
            "LevelOfDetail".into(),
            json!({"medium_below": medium, "low_below": low, "hide_below": 0.0}),
        );
    }
    Ok(Studio { scene, framing, mode })
}

fn textures(base: &str) -> Value {
    json!({"base_color": base, "normal": "", "metallic_roughness": "", "emissive": "", "occlusion": "",
           "tiling": {"x": 1.0, "y": 1.0}, "offset": {"x": 0.0, "y": 0.0}})
}

/// Name the scratch scene is loaded under: a file at the project root, so asset paths in it
/// are project-relative. Never written.
const SCRATCH: &str = "asset-view.scene.json";

/// Builds the studio's world.
pub fn load(agent: &Agent, studio: &Studio) -> Result<Sim, Errors> {
    let mut sim = agent
        .engine()
        .load_text(&studio.scene.to_text(), Some(SCRATCH), 1, agent.root())?;
    sim.run(1);
    Ok(sim)
}

/// Moves the studio camera of `sim` to `orbit`.
pub fn place_camera(sim: &mut Sim, framing: &Framing, orbit: Orbit) {
    let (p, q) = camera_place(framing, orbit);
    let mut query = sim.world.query::<(&SceneId, &mut Transform)>();
    for (id, mut t) in query.iter_mut(&mut sim.world) {
        if id.0 == CAMERA_ID {
            t.translation = Vec3 {
                x: p[0],
                y: p[1],
                z: p[2],
            };
            t.rotation = Quat {
                x: q[0],
                y: q[1],
                z: q[2],
                w: q[3],
            };
        }
    }
}

/// Draws the studio from each orbit, one RGBA buffer per orbit, with one kept renderer.
fn draw_orbits(
    agent: &mut Agent,
    studio: &Studio,
    orbits: &[Orbit],
    size: (u32, u32),
    msaa: u32,
    kept: &mut Option<Offscreen>,
) -> Result<(Vec<Vec<u8>>, String), Errors> {
    let mut sim = load(agent, studio)?;
    let mut out = Vec::with_capacity(orbits.len());
    let mut gpu = String::new();
    let look = (Some(CAMERA_ID), studio.mode.debug_view());
    for &o in orbits {
        place_camera(&mut sim, &studio.framing, o);
        let (pixels, _, g) = with_kept(
            agent,
            &sim,
            SCRATCH,
            look.0,
            (size, msaa),
            kept,
            |gpu, off, frame| {
                render_debug(gpu, off, frame, look)?;
                off.read_pixels(gpu)
            },
        )?;
        gpu = g;
        out.push(pixels);
    }
    Ok((out, gpu))
}

/// Puts `tiles` (each `tw` by `th`) into a grid `cols` wide, row after row.
fn compose(tiles: &[Vec<u8>], (tw, th): (u32, u32), cols: usize) -> (u32, u32, Vec<u8>) {
    let cols = cols.max(1);
    let rows = tiles.len().div_ceil(cols);
    let (w, h) = (tw as usize * cols, th as usize * rows);
    let mut out = vec![0u8; w * h * 4];
    for (i, t) in tiles.iter().enumerate() {
        let (cx, cy) = (i % cols, i / cols);
        for y in 0..th as usize {
            let src = &t[y * tw as usize * 4..(y + 1) * tw as usize * 4];
            let at = ((cy * th as usize + y) * w + cx * tw as usize) * 4;
            out[at..at + src.len()].copy_from_slice(src);
        }
    }
    (w as u32, h as u32, out)
}

/// A tile size `WxH`, each side 16..1024.
pub(crate) fn parse_tile(s: &str) -> Result<(u32, u32), Errors> {
    let (w, h) = parse_size(s)?;
    if !(16..=MAX_TILE).contains(&w) || !(16..=MAX_TILE).contains(&h) {
        return Err(Diagnostic::error(
            "cli.bad_size",
            format!("tile size `{s}`: each side 16..{MAX_TILE}"),
        )
        .fix("e.g. 256x256")
        .into());
    }
    Ok((w, h))
}

fn check_out_dir(agent: &Agent, dir: &str) -> Result<(), Errors> {
    if agent.read_only()
        && (Path::new(dir).is_absolute() || !dir.replace('\\', "/").starts_with(".sproutyard/"))
    {
        return Err(Diagnostic::error(
            codes::READ_ONLY,
            "in read-only mode pictures may only be written under .sproutyard/",
        )
        .fix("omit `out_dir` to use the default location")
        .into());
    }
    Ok(())
}

fn stem_of(rel: &str) -> String {
    Path::new(rel)
        .file_stem()
        .map_or("model".into(), |s| s.to_string_lossy().into_owned())
}

// What `asset_view` draws.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewShot {
    Front,
    Side,
    Top,
    ThreeQuarter,
    // Eight turns in a row.
    Turntable,
    // The four named shots on the first row, the turntable on the next two.
    #[default]
    Sheet,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewInput {
    pub path: String,
    /// Default sheet: four shots, then the turntable.
    #[serde(default)]
    pub shot: ViewShot,
    #[serde(default)]
    pub mode: Mode,
    /// Detail level: `_LOD<n>` nodes, else the renderer's (1 half, 2 a quarter).
    pub lod: Option<u32>,
    /// Instead of the shot (as `asset_view_control` reads back).
    pub orbit: Option<Orbit>,
    /// Picture or tile size (default 640x480, tiles 256x256).
    pub size: Option<String>,
    pub msaa: Option<u32>,
    pub out_dir: Option<String>,
}

// One written picture.
#[derive(Serialize, JsonSchema, Clone)]
pub struct Picture {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ViewOutput {
    pub picture: Picture,
    /// Tile names in reading order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<String>,
    /// Framed size in metres (grid squares and the bar are 1 m).
    pub size_m: [f32; 3],
    pub gpu: String,
}

fn shot_orbits(shot: ViewShot) -> (Vec<Orbit>, Vec<String>, usize) {
    let turntable = (0..TURNTABLE).map(|i| Orbit {
        yaw: i as f32 * 360.0 / TURNTABLE as f32,
        pitch: TURNTABLE_PITCH,
        zoom: 1.0,
    });
    let turn_names = (0..TURNTABLE).map(|i| format!("turn{}", i * 360 / TURNTABLE));
    match shot {
        ViewShot::Front => (vec![Shot::Front.orbit()], vec![], 1),
        ViewShot::Side => (vec![Shot::Side.orbit()], vec![], 1),
        ViewShot::Top => (vec![Shot::Top.orbit()], vec![], 1),
        ViewShot::ThreeQuarter => (vec![Shot::ThreeQuarter.orbit()], vec![], 1),
        ViewShot::Turntable => (turntable.collect(), turn_names.collect(), TURNTABLE),
        ViewShot::Sheet => (
            Shot::ALL.iter().map(|s| s.orbit()).chain(turntable).collect(),
            Shot::ALL
                .iter()
                .map(|s| s.name().to_string())
                .chain(turn_names)
                .collect(),
            4,
        ),
    }
}

fn shot_name(shot: ViewShot) -> &'static str {
    match shot {
        ViewShot::Front => "front",
        ViewShot::Side => "side",
        ViewShot::Top => "top",
        ViewShot::ThreeQuarter => "three_quarter",
        ViewShot::Turntable => "turntable",
        ViewShot::Sheet => "sheet",
    }
}

fn asset_view(agent: &mut Agent, input: ViewInput) -> Result<ViewOutput, Errors> {
    let dir = input.out_dir.clone().unwrap_or_else(|| OUT_DIR.into());
    check_out_dir(agent, &dir)?;
    let studio = studio(agent, &input.path, input.mode, input.lod, None)?;
    let (orbits, tiles, cols, name) = match input.orbit {
        Some(o) => (vec![o.clamped()], vec![], 1, "orbit"),
        None => {
            let (o, t, c) = shot_orbits(input.shot);
            (o, t, c, shot_name(input.shot))
        }
    };
    let single = orbits.len() == 1;
    let size = match (&input.size, single) {
        (Some(s), true) => parse_size(s)?,
        (Some(s), false) => parse_tile(s)?,
        (None, true) => (640, 480),
        (None, false) => (256, 256),
    };
    let mut kept = None;
    let (pictures, gpu) = draw_orbits(agent, &studio, &orbits, size, input.msaa.unwrap_or(4), &mut kept)?;
    let (w, h, pixels) = compose(&pictures, size, cols);
    let png = encode_png(w, h, &pixels);
    let lod = input.lod.map_or(String::new(), |l| format!("-lod{l}"));
    let path = format!(
        "{}/{}-{}{lod}-{name}.png",
        dir.trim_end_matches('/'),
        stem_of(&input.path),
        input.mode.name()
    );
    crate::write_atomic(&agent.resolve(&path)?, &path, &png)?;
    let f = studio.framing;
    let r3 = |v: f32| (v * 1000.0).round() / 1000.0;
    Ok(ViewOutput {
        picture: Picture {
            path,
            width: w,
            height: h,
            sha256: sha256_hex(&png),
        },
        tiles,
        size_m: [0, 1, 2].map(|i| r3(f.hi[i] - f.lo[i])),
        gpu,
    })
}

/// The difference image per named shot between two models, framed alike (for
/// `asset_compare`): absolute difference times four, written under `.sproutyard/asset-compare`.
pub(crate) fn compare_shots(
    agent: &mut Agent,
    (a, b): (&str, &str),
    (ba, bb): (Option<Bounds>, Option<Bounds>),
    mode: Mode,
    size: (u32, u32),
) -> Result<Vec<ShotDiff>, Errors> {
    let frame = match (ba, bb) {
        (Some(x), Some(y)) => Some(Framing::union(Framing::from_bounds(x), Framing::from_bounds(y))),
        (Some(x), None) | (None, Some(x)) => Some(Framing::from_bounds(x)),
        (None, None) => None,
    };
    let sa = studio(agent, a, mode, None, frame)?;
    let sb = studio(agent, b, mode, None, Some(sa.framing))?;
    let orbits: Vec<Orbit> = Shot::ALL.iter().map(|s| s.orbit()).collect();
    let mut kept = None;
    let (pa, _) = draw_orbits(agent, &sa, &orbits, size, 1, &mut kept)?;
    let (pb, _) = draw_orbits(agent, &sb, &orbits, size, 1, &mut kept)?;
    let mut out = Vec::with_capacity(orbits.len());
    for ((shot, x), y) in Shot::ALL.iter().zip(&pa).zip(&pb) {
        let d = engine_render::compare::diff(x, y, engine_render::compare::REFERENCE_THRESHOLD);
        let img: Vec<u8> = x
            .as_chunks::<4>()
            .0
            .iter()
            .zip(y.as_chunks::<4>().0)
            .flat_map(|(p, q)| {
                let c = |i: usize| p[i].abs_diff(q[i]).saturating_mul(4);
                [c(0), c(1), c(2), 255]
            })
            .collect();
        let path = format!("{COMPARE_DIR}/{}-{}-{}.png", stem_of(a), stem_of(b), shot.name());
        crate::write_atomic(&agent.resolve(&path)?, &path, &encode_png(size.0, size.1, &img))?;
        out.push(ShotDiff {
            shot: *shot,
            path,
            changed: (d.over_threshold * 10_000.0).round() / 10_000.0,
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------------- the window

/// What an open window shows, as it writes it to [`STATE_FILE`].
#[derive(Serialize, Deserialize, JsonSchema, Clone, PartialEq, Debug)]
pub struct WindowState {
    pub model: String,
    /// First 16 hex digits of the file's SHA-256.
    pub version: String,
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lod: Option<u32>,
    pub orbit: Orbit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verdict_stale: bool,
    /// The last control request it applied.
    pub applied: u64,
    /// Seconds since 1970 when written; the window writes at least once a second.
    pub written: u64,
    /// The last problem, e.g. a reload that failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub problem: String,
}

/// A request from `asset_view_control`, as it writes it to [`CONTROL_FILE`].
#[derive(Serialize, Deserialize, JsonSchema, Clone, PartialEq, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct ControlRequest {
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<Shot>,
    /// A level, or a negative number for full detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lod: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orbit: Option<Orbit>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read_small<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    if std::fs::metadata(path).ok()?.len() > CONTROL_BYTES {
        return None;
    }
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// The model viewer behind `sproutyard view`, without the window: the window turns keys and
/// mouse movement into these calls and draws [`Viewer::sim`] with [`Viewer::debug_view`].
/// Tests drive it with scripted keys.
pub struct Viewer {
    root: PathBuf,
    state: WindowState,
    studio: Studio,
    sim: Sim,
    /// Size and modified time of the model file when last loaded (hot reload).
    stamp: Option<(u64, SystemTime)>,
    next_look: Instant,
    next_write: Instant,
    /// The state changed since it was last written.
    dirty: bool,
}

/// Time between two looks at the model file and the control file.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// Longest time between two writes of the state file.
const WRITE_EVERY: Duration = Duration::from_secs(1);

fn stamp_of(path: &Path) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

impl Viewer {
    /// Opens `model` (project-relative) at the three-quarter shot, lit.
    pub fn open(agent: &Agent, model: &str) -> Result<Self, Errors> {
        let studio = studio(agent, model, Mode::Lit, None, None)?;
        let mut sim = load(agent, &studio)?;
        let orbit = Shot::ThreeQuarter.orbit();
        place_camera(&mut sim, &studio.framing, orbit);
        let path = agent.resolve(model)?;
        let mut v = Self {
            root: agent.root().to_path_buf(),
            state: WindowState {
                model: model.to_string(),
                version: String::new(),
                mode: Mode::Lit,
                lod: None,
                orbit,
                verdict: None,
                verdict_stale: false,
                applied: read_small::<ControlRequest>(&agent.root().join(CONTROL_FILE)).map_or(0, |c| c.seq),
                written: 0,
                problem: String::new(),
            },
            studio,
            sim,
            stamp: stamp_of(&path),
            next_look: Instant::now(),
            next_write: Instant::now(),
            dirty: true,
        };
        v.refresh_version();
        Ok(v)
    }

    pub fn state(&self) -> &WindowState {
        &self.state
    }

    /// The world to draw, camera placed.
    pub fn sim(&mut self) -> &mut Sim {
        &mut self.sim
    }

    pub fn debug_view(&self) -> Option<DebugView> {
        self.state.mode.debug_view()
    }

    fn model_path(&self) -> PathBuf {
        self.root.join(&self.state.model)
    }

    fn refresh_version(&mut self) {
        let path = self.model_path();
        self.state.version = asset_verdict::file_sha256(&path)
            .map(|s| s.chars().take(16).collect())
            .unwrap_or_default();
        let row: Option<VerdictRow> = asset_verdict::current(&path);
        self.state.verdict = row.as_ref().map(|r| r.verdict);
        self.state.verdict_stale = row.is_some_and(|r| r.stale);
        self.dirty = true;
    }

    /// Builds the studio again for the current model, mode and level; the camera keeps its
    /// orbit unless `reframe`.
    fn rebuild(&mut self, agent: &Agent, reframe: bool) -> Result<(), Errors> {
        let frame = (!reframe).then_some(self.studio.framing);
        let studio = studio(agent, &self.state.model, self.state.mode, self.state.lod, frame)?;
        let mut sim = load(agent, &studio)?;
        place_camera(&mut sim, &studio.framing, self.state.orbit);
        self.studio = studio;
        self.sim = sim;
        self.dirty = true;
        Ok(())
    }

    fn set_orbit(&mut self, o: Orbit) {
        self.state.orbit = o.clamped();
        place_camera(&mut self.sim, &self.studio.framing, self.state.orbit);
        self.dirty = true;
    }

    /// Turns the camera by mouse movement in pixels (right and down positive).
    pub fn drag(&mut self, dx: f32, dy: f32) {
        let o = self.state.orbit;
        self.set_orbit(Orbit {
            yaw: o.yaw - dx * 0.3,
            pitch: o.pitch + dy * 0.3,
            zoom: o.zoom,
        });
    }

    /// Zooms by wheel steps (up is closer).
    pub fn scroll(&mut self, steps: f32) {
        let o = self.state.orbit;
        self.set_orbit(Orbit {
            zoom: o.zoom * 1.15f32.powf(steps),
            ..o
        });
    }

    /// One key, by winit's code name (`KeyY`, `Digit1`, `ArrowLeft`). Returns the verdict
    /// written, if the key gave one. Keys:
    /// 1-6 modes (lit, unlit, wireframe, normals, vertex colours, UV checker); L next detail
    /// level; F front, S side, T top, Q three-quarter; arrows turn; R reframe and reload;
    /// Y approve, N reject, U needs work (a person's verdict, decision 0628).
    pub fn key(&mut self, agent: &Agent, key: &str) -> Result<Option<VerdictRow>, Errors> {
        let mode = |i: usize| Mode::ALL.get(i).copied();
        let o = self.state.orbit;
        match key {
            "Digit1" | "Digit2" | "Digit3" | "Digit4" | "Digit5" | "Digit6" => {
                let i = key.as_bytes()[5].saturating_sub(b'1') as usize;
                if let Some(m) = mode(i) {
                    self.state.mode = m;
                    self.rebuild(agent, false)?;
                }
            }
            "KeyL" => {
                self.state.lod = match self.state.lod {
                    None => Some(1),
                    Some(l) if l < 3 => Some(l + 1),
                    Some(_) => None,
                };
                if let Err(e) = self.rebuild(agent, true) {
                    // Past the file's last level: back to full detail.
                    self.state.lod = None;
                    self.rebuild(agent, true)?;
                    self.state.problem = e.to_string();
                }
            }
            "KeyF" => self.set_orbit(Shot::Front.orbit()),
            "KeyS" => self.set_orbit(Shot::Side.orbit()),
            "KeyT" => self.set_orbit(Shot::Top.orbit()),
            "KeyQ" => self.set_orbit(Shot::ThreeQuarter.orbit()),
            "ArrowLeft" => self.set_orbit(Orbit {
                yaw: o.yaw + 15.0,
                ..o
            }),
            "ArrowRight" => self.set_orbit(Orbit {
                yaw: o.yaw - 15.0,
                ..o
            }),
            "ArrowUp" => self.set_orbit(Orbit {
                pitch: o.pitch + 10.0,
                ..o
            }),
            "ArrowDown" => self.set_orbit(Orbit {
                pitch: o.pitch - 10.0,
                ..o
            }),
            "KeyR" => {
                self.reload(agent);
                self.rebuild(agent, true)?;
            }
            "KeyY" | "KeyN" | "KeyU" => {
                let verdict = match key {
                    "KeyY" => Verdict::Approved,
                    "KeyN" => Verdict::Rejected,
                    _ => Verdict::NeedsWork,
                };
                let row = asset_verdict::write_by_person(&self.model_path(), verdict, "")?;
                self.refresh_version();
                return Ok(Some(row));
            }
            _ => {}
        }
        Ok(None)
    }

    /// Reloads the model file when it changed on disk (AST-1), keeping the camera.
    fn reload(&mut self, agent: &Agent) {
        let path = self.model_path();
        let now = stamp_of(&path);
        if now == self.stamp {
            return;
        }
        self.stamp = now;
        let done = crate::assets_reload::reload(&mut self.sim, agent.root(), vec![self.state.model.clone()]);
        self.state.problem = done.failed.first().map_or(String::new(), ToString::to_string);
        self.refresh_version();
    }

    fn apply(&mut self, agent: &Agent, c: ControlRequest) {
        self.state.applied = c.seq;
        self.dirty = true;
        let old = (self.state.model.clone(), self.state.mode, self.state.lod);
        if let Some(m) = c.model {
            self.state.model = m;
        }
        if let Some(m) = c.mode {
            self.state.mode = m;
        }
        if let Some(l) = c.lod {
            self.state.lod = u32::try_from(l).ok();
        }
        let model_changed = old.0 != self.state.model;
        if old != (self.state.model.clone(), self.state.mode, self.state.lod) {
            match self.rebuild(agent, model_changed || old.2 != self.state.lod) {
                Ok(()) => {
                    self.state.problem.clear();
                    if model_changed {
                        self.stamp = stamp_of(&self.model_path());
                        self.refresh_version();
                    }
                }
                Err(e) => {
                    // Keep showing what was there.
                    (self.state.model, self.state.mode, self.state.lod) = old;
                    self.state.problem = e.to_string();
                }
            }
        }
        if let Some(s) = c.shot {
            self.set_orbit(s.orbit());
        }
        if let Some(o) = c.orbit {
            self.set_orbit(o);
        }
    }

    /// Once a frame: follows a changed model file and a new control request, and writes the
    /// state file when something changed (or a second passed, so agents know it is open).
    pub fn poll(&mut self, agent: &Agent) {
        let now = Instant::now();
        if now >= self.next_look {
            self.next_look = now + LOOK_EVERY;
            self.reload(agent);
            if let Some(c) = read_small::<ControlRequest>(&self.root.join(CONTROL_FILE))
                && c.seq > self.state.applied
            {
                self.apply(agent, c);
            }
        }
        if self.dirty || now >= self.next_write {
            self.write_state();
        }
    }

    /// Writes the state file now.
    pub fn write_state(&mut self) {
        self.state.written = now_secs();
        self.dirty = false;
        self.next_write = Instant::now() + WRITE_EVERY;
        if let Ok(text) = crate::json_text(&self.state) {
            let path = self.root.join(STATE_FILE);
            // The state file is a courtesy to agents: a failed write leaves the window as is.
            let _ = crate::write_atomic(&path, STATE_FILE, text.as_bytes());
        }
    }
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ControlInput {
    pub model: Option<String>,
    pub mode: Option<Mode>,
    pub shot: Option<Shot>,
    /// Negative: full detail.
    pub lod: Option<i32>,
    pub orbit: Option<Orbit>,
}

#[derive(Serialize, JsonSchema)]
pub struct ControlOutput {
    /// A window wrote its state in the last 5 s.
    pub open: bool,
    /// Request number; the window's `applied` reaches it within a second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent: Option<u64>,
    /// The window's state: model, version, mode, lod, orbit, verdict, applied, written.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Value>")]
    pub window: Option<WindowState>,
}

fn control_op(agent: &mut Agent, input: ControlInput) -> Result<ControlOutput, Errors> {
    let root = agent.root().to_path_buf();
    let window: Option<WindowState> = read_small(&root.join(STATE_FILE));
    let open = window
        .as_ref()
        .is_some_and(|w| now_secs().saturating_sub(w.written) <= OPEN_FOR.as_secs());
    let any = input.model.is_some()
        || input.mode.is_some()
        || input.shot.is_some()
        || input.lod.is_some()
        || input.orbit.is_some();
    let mut sent = None;
    if any {
        if let Some(m) = &input.model {
            asset_bench::model_path(agent, m)?;
        }
        let last = read_small::<ControlRequest>(&root.join(CONTROL_FILE)).map_or(0, |c| c.seq);
        let seq = last.max(window.as_ref().map_or(0, |w| w.applied)) + 1;
        let req = ControlRequest {
            seq,
            model: input.model,
            mode: input.mode,
            shot: input.shot,
            lod: input.lod,
            orbit: input.orbit.map(Orbit::clamped),
        };
        crate::write_atomic(
            &root.join(CONTROL_FILE),
            CONTROL_FILE,
            crate::json_text(&req)?.as_bytes(),
        )?;
        sent = Some(seq);
    }
    Ok(ControlOutput { open, sent, window })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
        // v' = v + 2 w (q x v) + 2 q x (q x v)
        let u = [q[0], q[1], q[2]];
        let t = cross(u, v).map(|x| 2.0 * x);
        let c = cross(u, t);
        [0, 1, 2].map(|i| v[i] + q[3] * t[i] + c[i])
    }

    #[test]
    fn camera_looks_at_the_centre_from_every_shot() {
        let f = Framing {
            lo: [-1.0, 0.0, -0.5],
            hi: [1.0, 2.0, 0.5],
        };
        for shot in Shot::ALL {
            let (p, q) = camera_place(&f, shot.orbit());
            let fwd = rotate(q, [0.0, 0.0, -1.0]);
            let to_centre = normalize([0, 1, 2].map(|i| f.centre()[i] - p[i]));
            let dot: f32 = (0..3).map(|i| fwd[i] * to_centre[i]).sum();
            assert!(dot > 0.9999, "{shot:?}: {dot}");
            let up = rotate(q, [0.0, 1.0, 0.0]);
            assert!(up[1] >= -1e-3, "{shot:?} upside down: {up:?}");
        }
        // Front from +Z, side from +X, top from above with the front at the bottom.
        let (p, _) = camera_place(&f, Shot::Front.orbit());
        assert!(p[2] > 1.0 && p[0].abs() < 1e-4);
        let (p, _) = camera_place(&f, Shot::Side.orbit());
        assert!(p[0] > 1.0 && p[2].abs() < 1e-4);
        let (p, q) = camera_place(&f, Shot::Top.orbit());
        assert!(p[1] > 2.0);
        let up = rotate(q, [0.0, 1.0, 0.0]);
        assert!(up[2] < -0.99, "top view: picture up is -Z, got {up:?}");
    }

    #[test]
    fn tiles_compose_row_after_row() {
        let t = |v: u8| vec![v; 2 * 2 * 4];
        let (w, h, px) = compose(&[t(1), t(2), t(3)], (2, 2), 2);
        assert_eq!((w, h), (4, 4));
        assert_eq!(px[0], 1);
        assert_eq!(px[2 * 4], 2);
        assert_eq!(px[(2 * 4) * 4], 3);
        assert_eq!(px[(2 * 4 + 2) * 4], 0, "no fourth tile");
    }
}
