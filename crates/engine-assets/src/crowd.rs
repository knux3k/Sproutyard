//! Crowd bakes (decision 0465): every clip of a skinned model sampled at a fixed rate into a
//! pose image, so many copies of the model can be drawn without skinning on the CPU.
//!
//! The pose image is one row of three `vec4`s per (frame, slot): the first three rows of a
//! matrix in the model's space. The first slots are the joints of every skin, one after the
//! other (a skin names its first joint), each the joint's matrix times its inverse bind matrix,
//! the same matrix the renderer's skinning uses. The rest are the nodes that carry a rigid mesh
//! (a helmet or a sword hanging from a bone), each the node's own matrix. Frames of all clips
//! follow each other; a clip names its first frame and its frame count. The file is a cache made by the operation `anim_bake_crowd` from the model: a bake of
//! another version is refused with the fix "bake it again", never migrated.
//!
//! File layout (little endian): the line `FORMAT` plus `\n`, then `u32` joints, frames, clip
//! count, skin count, rigid node count; `f32` frames per second, mid share, far share; per skin
//! its `u32` first joint; per rigid node its `u32` node index; per clip `u32` first frame, `u32` frame count, `f32` seconds, `u32` name length and
//! the UTF-8 name; `u32` length and UTF-8 model asset; then `frames * slots * 12` `f32`s, where
//! slots are the joints plus the rigid nodes.

use std::path::Path;

/// First line of a bake file. A bake is a cache rebuilt from its model, so it has no frozen
/// fixture (its row in the frozen manifest's `exempt` list says so).
pub const FORMAT: &str = "sproutyard.crowd_bake/1";

/// Largest pose image read (frames times joints), so a broken file cannot ask for gigabytes:
/// 1,048,576 rows are 48 MiB, far more than a crowd model needs (a 60-joint model with eight
/// two-second clips at 30 frames per second has 29,000).
pub const MAX_ROWS: usize = 1 << 20;

/// One clip in a bake.
#[derive(Debug, Clone, PartialEq)]
pub struct BakedClip {
    pub name: String,
    /// Index of its first frame in the pose image.
    pub first: u32,
    /// Frames sampled: at `0, 1/fps, 2/fps ...` up to and including its last key, so a copy
    /// between two frames blends them and never reads past the clip.
    pub frames: u32,
    /// Length in seconds.
    pub seconds: f32,
}

/// A model's clips sampled into a pose image, and the triangle shares of its two reduced
/// meshes (the renderer builds those from the model when it draws the bake).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CrowdBake {
    /// The model asset the bake was made from, as the operation was given it.
    pub model: String,
    /// Frames per second each clip was sampled at.
    pub fps: f32,
    /// Joints of every skin together.
    pub joints: u32,
    /// First joint of each skin of the model, in skin order.
    pub skin_first: Vec<u32>,
    /// Nodes (indices into the model's node list) whose rigid meshes follow the pose, in slot
    /// order after the joints: rigid node `k` is slot `joints + k`.
    pub nodes: Vec<u32>,
    pub clips: Vec<BakedClip>,
    /// Share of triangles kept in the mid mesh (one clip, no blend).
    pub mid_share: f32,
    /// Share of triangles kept in the far mesh (one clip, far copies).
    pub far_share: f32,
    /// `frames * slots()` rows of three `vec4`s (12 floats); row `frame * slots() + slot`.
    pub poses: Vec<[f32; 12]>,
    /// The body section (package ANI-13, [`crate::body`]): what shapes each copy on its own.
    /// `None` for a bake made by `anim_bake_crowd`, whose copies draw as before.
    pub body: Option<crate::body::BodyBake>,
}

impl CrowdBake {
    /// Frames in the pose image (all clips).
    pub fn frames(&self) -> u32 {
        self.clips.iter().map(|c| c.frames).sum()
    }

    /// Pose image rows per frame: the joints, then the rigid nodes.
    pub fn slots(&self) -> u32 {
        self.joints + self.nodes.len() as u32
    }

    /// The slot of rigid node `node`, when the bake has it.
    pub fn node_slot(&self, node: usize) -> Option<u32> {
        let k = self.nodes.iter().position(|&n| n as usize == node)?;
        Some(self.joints + k as u32)
    }

    /// The clip called `name`.
    pub fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    /// Seconds into clip `clip` of a copy at time `seconds` (presentation time), with its
    /// `phase` (share of the clip at time zero) and `speed`. Loops; a clip without length stays
    /// at 0. Done in `f64` so a copy keeps its place after hours of play.
    pub fn clip_time(&self, clip: usize, seconds: f64, phase: f32, speed: f32) -> f32 {
        let Some(c) = self.clips.get(clip) else {
            return 0.0;
        };
        if c.seconds <= 0.0 {
            return 0.0;
        }
        let share = seconds * f64::from(speed) / f64::from(c.seconds) + f64::from(phase);
        let share = share - share.floor();
        (share * f64::from(c.seconds)) as f32
    }

    /// The two pose image frames around `t` seconds into clip `clip`, and how far `t` is from
    /// the first to the second (0 to 1). Frames are absolute (the clip's first frame added); a
    /// missing clip gives frame 0 twice.
    pub fn frames_at(&self, clip: usize, t: f32) -> (u32, u32, f32) {
        let Some(c) = self.clips.get(clip) else {
            return (0, 0, 0.0);
        };
        let last = c.frames.saturating_sub(1);
        let x = (t.max(0.0) * self.fps).min(last as f32);
        let f0 = (x as u32).min(last);
        let f1 = (f0 + 1).min(last);
        (c.first + f0, c.first + f1, (x - f0 as f32).clamp(0.0, 1.0))
    }

    /// The matrix rows of slot `slot` (a joint counted over all skins, or a rigid node after
    /// them) at `t` seconds into clip `clip`, blended between the two frames around it the way
    /// the vertex stage does it.
    pub fn slot_at(&self, clip: usize, t: f32, slot: u32) -> [f32; 12] {
        let (f0, f1, k) = self.frames_at(clip, t);
        let row = |f: u32| {
            let i = f as usize * self.slots() as usize + slot as usize;
            self.poses.get(i).copied().unwrap_or_default()
        };
        let (a, b) = (row(f0), row(f1));
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
    }

    /// Per clip, the clips that are the same one at other stances (`name@0`, `name@1`), by stance,
    /// itself among them; empty for a clip without a stance in its name.
    pub fn stance_bands(&self) -> Vec<Vec<(f32, u32)>> {
        let parts = |name: &str| {
            let (plain, at) = name.rsplit_once('@')?;
            let at: f32 = at.parse().ok()?;
            (0.0..=1.0).contains(&at).then(|| (plain.to_string(), at))
        };
        let named: Vec<Option<(String, f32)>> = self.clips.iter().map(|c| parts(&c.name)).collect();
        named
            .iter()
            .map(|me| {
                let Some((plain, _)) = me else {
                    return Vec::new();
                };
                let mut list: Vec<(f32, u32)> = named
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| n.as_ref().filter(|n| n.0 == *plain).map(|n| (n.1, i as u32)))
                    .collect();
                list.sort_by(|a, b| a.0.total_cmp(&b.0));
                list
            })
            .collect()
    }

    /// The bytes of the bake file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.poses.len() * 48);
        out.extend_from_slice(FORMAT.as_bytes());
        out.push(b'\n');
        let u = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let f = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
        u(&mut out, self.joints);
        u(&mut out, self.frames());
        u(&mut out, self.clips.len() as u32);
        u(&mut out, self.skin_first.len() as u32);
        u(&mut out, self.nodes.len() as u32);
        f(&mut out, self.fps);
        f(&mut out, self.mid_share);
        f(&mut out, self.far_share);
        for &s in &self.skin_first {
            u(&mut out, s);
        }
        for &n in &self.nodes {
            u(&mut out, n);
        }
        for c in &self.clips {
            u(&mut out, c.first);
            u(&mut out, c.frames);
            f(&mut out, c.seconds);
            u(&mut out, c.name.len() as u32);
            out.extend_from_slice(c.name.as_bytes());
        }
        u(&mut out, self.model.len() as u32);
        out.extend_from_slice(self.model.as_bytes());
        for row in &self.poses {
            for v in row {
                f(&mut out, *v);
            }
        }
        if let Some(b) = &self.body {
            b.write(&mut out);
        }
        out
    }

    /// Reads a bake file's bytes. Every count is checked against the bytes there are, so a
    /// short or broken file is an error, not a panic or a huge allocation.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let head = FORMAT.len() + 1;
        let line = bytes.get(..head).unwrap_or(bytes);
        if line != [FORMAT.as_bytes(), b"\n"].concat().as_slice() {
            let first = bytes.split(|&b| b == b'\n').next().unwrap_or_default();
            let said = String::from_utf8_lossy(&first[..first.len().min(40)]).into_owned();
            return Err(format!("not a `{FORMAT}` file (it starts with `{said}`)"));
        }
        let mut r = Reader { bytes, at: head };
        let joints = r.u32()?;
        let frames = r.u32()?;
        let clip_count = r.u32()? as usize;
        let skin_count = r.u32()? as usize;
        let node_count = r.u32()? as usize;
        let fps = r.f32()?;
        let mid_share = r.f32()?;
        let far_share = r.f32()?;
        // Each skin and node takes 4 bytes and each clip at least 16, so these counts are
        // bounded by the file length before anything is allocated for them.
        if (skin_count + node_count) * 4 + clip_count * 16 > bytes.len() {
            return Err("the skin, node and clip counts are larger than the file".to_string());
        }
        let slots = joints as usize + node_count;
        let rows = slots.saturating_mul(frames as usize);
        if rows > MAX_ROWS || joints == 0 || frames == 0 {
            return Err(format!(
                "{slots} slots times {frames} frames: a bake holds 1 to {MAX_ROWS} rows"
            ));
        }
        if fps.is_nan() || fps <= 0.0 {
            return Err(format!("frames per second {fps} is not above zero"));
        }
        let mut skin_first = Vec::with_capacity(skin_count);
        for _ in 0..skin_count {
            skin_first.push(r.u32()?);
        }
        let mut nodes = Vec::with_capacity(node_count);
        for _ in 0..node_count {
            nodes.push(r.u32()?);
        }
        let mut clips = Vec::with_capacity(clip_count);
        for _ in 0..clip_count {
            let first = r.u32()?;
            let n = r.u32()?;
            let seconds = r.f32()?;
            let name = r.text()?;
            if n == 0 || first as u64 + n as u64 > frames as u64 {
                return Err(format!(
                    "clip `{name}` reads frames {first}..{} of {frames}",
                    first as u64 + n as u64
                ));
            }
            clips.push(BakedClip {
                name,
                first,
                frames: n,
                seconds,
            });
        }
        if skin_first.iter().any(|&s| s >= joints) {
            return Err(format!("a skin starts past joint {joints}"));
        }
        let model = r.text()?;
        let need = rows * 48;
        let rest = bytes.len() - r.at;
        // A body section may follow the pose image (package ANI-13); nothing else may.
        let body_at = r.at + need;
        let has_body =
            rest > need && bytes.get(body_at..body_at + 4) == Some(crate::body::SECTION.as_slice());
        if rest != need && !has_body {
            return Err(format!("the pose image has {rest} bytes, {need} expected"));
        }
        let mut poses = Vec::with_capacity(rows);
        let (chunks, _) = bytes[r.at..body_at].as_chunks::<48>();
        for chunk in chunks {
            let (floats, _) = chunk.as_chunks::<4>();
            poses.push(std::array::from_fn(|i| f32::from_le_bytes(floats[i])));
        }
        let body = if has_body {
            let mut br = Reader {
                bytes,
                at: body_at + 4,
            };
            let b = crate::body::BodyBake::read(&mut br, slots as u32, frames)?;
            if br.at != bytes.len() {
                return Err("bytes follow the body section".to_string());
            }
            Some(b)
        } else {
            None
        };
        Ok(Self {
            model,
            fps,
            joints,
            skin_first,
            nodes,
            clips,
            mid_share,
            far_share,
            poses,
            body,
        })
    }
}

/// Reads the bake file `file` (relative to `base_dir`).
pub fn load_crowd_bake(file: &str, base_dir: &Path) -> Result<CrowdBake, String> {
    let path = base_dir.join(file);
    let bytes = engine_host::files::read(&path).map_err(|e| format!("cannot read `{file}`: {e}"))?;
    CrowdBake::from_bytes(&bytes).map_err(|e| format!("`{file}`: {e}"))
}

/// Directions round a copy that its image cards are drawn from (decision 0469): every 30
/// degrees about its up axis.
pub const CARD_DIRECTIONS: u32 = 12;
/// Heights the cards are seen from, in degrees above the copy's level (decision 0763): level,
/// from a hill or a low flyer, and from high above, where a level view would be a thin line.
pub const CARD_ELEVATIONS: [f32; 3] = [0.0, 35.0, 70.0];
/// Frames of each clip in the card atlas, evenly over its loop (a clip without length has one).
/// A bake with so many clips that its cells do not fit even at [`CARD_CELL_SHORTEST`] gets
/// half as many, down to one, before it goes without cards.
pub const CARD_FRAMES: u32 = 8;
/// Most bytes the level sheet of a card atlas may take: both of its images (colour, and normal
/// with depth and surface), four bytes a pixel each. The high sheet (decision 0763) takes at
/// most twice as many again (one sheet per elevation above level).
pub const CARD_ATLAS_BYTES: u64 = 16 << 20;
/// Longest side of a card atlas in pixels (every device draws to images this large).
pub const CARD_ATLAS_SIDE: u32 = 4096;
/// Tallest and shortest cell tried, in pixels; a model with many clips gets smaller cells.
pub const CARD_CELL_TALLEST: u32 = 64;
pub const CARD_CELL_SHORTEST: u32 = 16;
/// Bytes per atlas pixel (two RGBA8 images).
pub const CARD_TEXEL_BYTES: u64 = 8;

/// Where every image card of a bake lies in its atlas (decisions 0469, 0763). The renderer
/// draws the atlas when it first draws the bake; `anim_bake_crowd` reports the same numbers, so
/// the size is known before anything is drawn. Two sheets: the level sheet, where cell
/// `(frame * directions + direction)` holds atlas frame `frame` seen level from direction
/// `direction`, and the high sheet, with cells of the same size, where cell
/// `((frame * (elevations - 1) + row - 1) * directions + direction)` holds it seen from
/// [`CARD_ELEVATIONS`]`[row]`. Seen from above a copy's box is taller (its reach leans into
/// view), so it fills less of its cell: half-size high cells were measured to blur a knight
/// seen from a hill to a third of the level card's pixels, so they are not halved. Cells fill
/// rows left to right.
#[derive(Debug, Clone, PartialEq)]
pub struct CardAtlas {
    pub directions: u32,
    /// Rows of [`CARD_ELEVATIONS`] drawn (all of them; the first is the level sheet).
    pub elevations: u32,
    /// Atlas frame of each clip's first frame, and its frame count.
    pub clip_first: Vec<u32>,
    pub clip_frames: Vec<u32>,
    /// The level sheet: cell width and height in pixels, cells across one row, its width and
    /// height in pixels.
    pub cell: [u32; 2],
    pub columns: u32,
    pub size: [u32; 2],
    /// The high sheet, laid out the same way.
    pub high_cell: [u32; 2],
    pub high_columns: u32,
    pub high_size: [u32; 2],
    /// Half the card's width in model units: the farthest any vertex gets from the model's
    /// up axis in any atlas frame, with a small margin. The card is `2 * radius` wide.
    pub radius: f32,
    /// Lowest and highest any vertex gets, with the same margin: the card's bottom and top.
    pub bottom: f32,
    pub top: f32,
    /// Per elevation, how its tilted view fits the cell box: scale, lift, shift ([`Self::tilt`]).
    pub tilts: Vec<[f32; 3]>,
}

/// The two clips of `bands` (one clip's [`CrowdBake::stance_bands`]) around `stance`, and how far
/// it is from the first to the second; `None` for a clip baked at one stance.
pub fn stances_around(bands: &[(f32, u32)], stance: f32) -> Option<(u32, u32, f32)> {
    if bands.len() < 2 {
        return None;
    }
    let above = bands
        .iter()
        .position(|b| b.0 >= stance)
        .unwrap_or(bands.len() - 1);
    let (lo, hi) = (bands[above.saturating_sub(1)], bands[above]);
    let span = hi.0 - lo.0;
    let k = if span > 0.0 {
        ((stance - lo.0) / span).clamp(0.0, 1.0)
    } else {
        1.0
    };
    Some((lo.1, hi.1, k))
}

impl CardAtlas {
    /// Frames over all clips.
    pub fn frames(&self) -> u32 {
        self.clip_frames.iter().sum()
    }

    /// Cells of the level sheet.
    pub fn cells(&self) -> u32 {
        self.frames() * self.directions
    }

    /// Cells of the high sheet.
    pub fn high_cells(&self) -> u32 {
        self.frames() * self.directions * self.elevations.saturating_sub(1)
    }

    /// How a copy seen from [`CARD_ELEVATIONS`]`[row]` is fitted into a cell (decision 0763):
    /// tilted toward the cell's camera by that much, its posed vertices take more height and
    /// depth, so it is drawn `scale` times as large, `lift` higher and `shift` nearer the
    /// camera, which keeps it inside the same `radius`, `bottom`, `top` box as the level view
    /// (row 0: 1, 0, 0). The renderer hands the card shader the same numbers.
    pub fn tilt(&self, row: usize) -> [f32; 3] {
        self.tilts.get(row).copied().unwrap_or([1.0, 0.0, 0.0])
    }

    /// Bytes of the four atlas images (two per sheet).
    pub fn bytes(&self) -> u64 {
        let area = |s: [u32; 2]| u64::from(s[0]) * u64::from(s[1]);
        (area(self.size) + area(self.high_size)) * CARD_TEXEL_BYTES
    }

    /// Top-left pixel of cell `cell`.
    pub fn cell_corner(&self, cell: u32) -> [u32; 2] {
        let columns = self.columns.max(1);
        [(cell % columns) * self.cell[0], (cell / columns) * self.cell[1]]
    }

    /// Top-left pixel of cell `cell` of the high sheet.
    pub fn high_corner(&self, cell: u32) -> [u32; 2] {
        let columns = self.high_columns.max(1);
        [
            (cell % columns) * self.high_cell[0],
            (cell / columns) * self.high_cell[1],
        ]
    }

    /// Seconds into clip `clip` that its atlas frame `frame` shows.
    pub fn frame_time(&self, bake: &CrowdBake, clip: usize, frame: u32) -> f32 {
        let (Some(c), Some(&n)) = (bake.clips.get(clip), self.clip_frames.get(clip)) else {
            return 0.0;
        };
        c.seconds * frame as f32 / n.max(1) as f32
    }
}

/// Why a bake has no card atlas: its far copies then keep the far mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CardMiss {
    /// The bake holds no clips or no poses.
    NoPoses,
    /// The model's parts do not match the bake's joints or nodes.
    PartsDiffer,
    /// No vertex of the model is drawn by the bake.
    NothingDrawn,
    /// `cells` level cells of `cell` pixels (one frame per clip, the least tried) would need
    /// `bytes` bytes, over [`CARD_ATLAS_BYTES`] or [`CARD_ATLAS_SIDE`].
    TooLarge { cells: u32, cell: [u32; 2], bytes: u64 },
}

impl std::fmt::Display for CardMiss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CardMiss::NoPoses => write!(f, "the bake has no poses"),
            CardMiss::PartsDiffer => write!(f, "the model's parts do not match the bake"),
            CardMiss::NothingDrawn => write!(f, "no vertex of the model is drawn"),
            CardMiss::TooLarge { cells, cell, bytes } => write!(
                f,
                "{cells} cells of {}x{} pixels need {bytes} bytes, over the {CARD_ATLAS_BYTES}-byte \
                 atlas: bake fewer clips (`clips`) or a model that stays nearer its up axis",
                cell[0], cell[1]
            ),
        }
    }
}

/// The card atlas of `bake` drawn from `parts` (the model it was baked from), or why it has
/// none ([`CardMiss`]). The card's size comes from every vertex posed at every atlas frame, so
/// no frame is cut off. Cells are as tall as fits [`CARD_ATLAS_BYTES`] from
/// [`CARD_CELL_TALLEST`] down to [`CARD_CELL_SHORTEST`]; a bake whose cells do not fit even
/// then gets fewer frames per clip (8, 4, 2, 1) before it goes without.
pub fn card_atlas(bake: &CrowdBake, parts: &[crate::Part]) -> Result<CardAtlas, CardMiss> {
    let slots = bake.slots() as usize;
    if bake.clips.is_empty() || bake.poses.len() < bake.frames() as usize * slots {
        return Err(CardMiss::NoPoses);
    }
    let mut atlas = CardAtlas {
        directions: CARD_DIRECTIONS,
        elevations: CARD_ELEVATIONS.len() as u32,
        clip_first: Vec::new(),
        clip_frames: Vec::new(),
        cell: [0, 0],
        columns: 0,
        size: [0, 0],
        high_cell: [0, 0],
        high_columns: 0,
        high_size: [0, 0],
        radius: 0.0,
        bottom: 0.0,
        top: 0.0,
        tilts: Vec::new(),
    };
    atlas.set_frames(bake, CARD_FRAMES);
    // Per elevation, the sine and cosine, and the lowest and highest any vertex gets seen
    // from it, across and along the view, over every turn about up: a vertex `rho` from the
    // up axis at height `y` spans `y cos -+ rho sin` up the cell and `y sin -+ rho cos` toward
    // the camera. Far tighter than the card's whole cylinder: a sword's reach is not at the
    // feet.
    let angles: Vec<(f32, f32)> = CARD_ELEVATIONS
        .iter()
        .map(|d| libm::sincosf(d.to_radians()))
        .collect();
    let mut seen = vec![[f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY]; angles.len()];
    // Each part's first slot (a skin's first joint, or its rigid node's slot).
    let mut firsts = Vec::with_capacity(parts.len());
    for p in parts {
        let first = match p.skin {
            Some(s) => {
                let first = *bake.skin_first.get(s).ok_or(CardMiss::PartsDiffer)?;
                let top = p.mesh.joints.iter().flatten().max().copied().unwrap_or(0);
                if p.mesh.joints.len() != p.mesh.positions.len()
                    || p.mesh.weights.len() != p.mesh.positions.len()
                    || first + u32::from(top) >= bake.joints
                {
                    return Err(CardMiss::PartsDiffer);
                }
                Some(first)
            }
            None => p.node.and_then(|n| bake.node_slot(n)),
        };
        firsts.push(first);
    }
    // Every vertex at every atlas frame: about 100 frames of a few thousand vertices.
    let (mut r2, mut low, mut high) = (0.0f32, f32::INFINITY, f32::NEG_INFINITY);
    let mut pose: Vec<[f32; 12]> = vec![[0.0; 12]; slots];
    for clip in 0..bake.clips.len() {
        for frame in 0..atlas.clip_frames[clip] {
            let t = atlas.frame_time(bake, clip, frame);
            for (s, row) in pose.iter_mut().enumerate() {
                *row = bake.slot_at(clip, t, s as u32);
            }
            for (p, first) in parts.iter().zip(&firsts) {
                let Some(first) = *first else { continue };
                for (i, v) in p.mesh.positions.iter().enumerate() {
                    let m = match p.skin {
                        Some(_) => {
                            let (j, w) = (p.mesh.joints[i], p.mesh.weights[i]);
                            let mut m = [0.0f32; 12];
                            for (&jk, &wk) in j.iter().zip(&w) {
                                if wk == 0.0 {
                                    continue;
                                }
                                let row = &pose[(first + u32::from(jk)) as usize];
                                for (a, b) in m.iter_mut().zip(row) {
                                    *a += b * wk;
                                }
                            }
                            m
                        }
                        None => pose[first as usize],
                    };
                    let at =
                        |r: usize| m[r * 4] * v[0] + m[r * 4 + 1] * v[1] + m[r * 4 + 2] * v[2] + m[r * 4 + 3];
                    let (x, y, z) = (at(0), at(1), at(2));
                    let h2 = x * x + z * z;
                    r2 = r2.max(h2);
                    low = low.min(y);
                    high = high.max(y);
                    let rho = h2.sqrt();
                    for (&(s, c), box_) in angles.iter().zip(seen.iter_mut()) {
                        box_[0] = box_[0].min(y * c - rho * s);
                        box_[1] = box_[1].max(y * c + rho * s);
                        box_[2] = box_[2].min(y * s - rho * c);
                        box_[3] = box_[3].max(y * s + rho * c);
                    }
                }
            }
        }
    }
    // No vertex at all leaves `low` above `high`; a broken pose may give NaN.
    if high.partial_cmp(&low) != Some(std::cmp::Ordering::Greater) || r2 <= 0.0 || !r2.is_finite() {
        return Err(CardMiss::NothingDrawn);
    }
    // A margin of 3 % on each side keeps filtered edges inside their cell.
    let radius = r2.sqrt() * 1.03;
    let pad = (high - low) * 0.03;
    atlas.radius = radius;
    atlas.bottom = low - pad;
    atlas.top = high + pad;
    let (b, t) = (atlas.bottom, atlas.top);
    atlas.tilts = seen
        .iter()
        .enumerate()
        .map(|(row, &[low, high, near, far])| {
            if row == 0 {
                return [1.0, 0.0, 0.0];
            }
            // The same 3 % margins as the level box.
            let (dy, dz) = ((high - low) * 0.03, (far - near) * 0.03);
            let (low, high, near, far) = (low - dy, high + dy, near - dz, far + dz);
            let scale = ((t - b) / (high - low)).min(2.0 * radius / (far - near)).min(1.0);
            [scale, b - scale * low, -scale * 0.5 * (near + far)]
        })
        .collect();
    let aspect = 2.0 * radius / (atlas.top - atlas.bottom);
    // Fewer frames sample a subset of the same times, so the bounds above still hold.
    let mut frames = CARD_FRAMES;
    loop {
        match atlas.fit(aspect) {
            Ok(()) => return Ok(atlas),
            Err(miss) if frames == 1 => return Err(miss),
            Err(_) => {
                frames /= 2;
                atlas.set_frames(bake, frames);
            }
        }
    }
}

impl CardAtlas {
    /// Sets `frames` atlas frames for every clip with length (one for the rest).
    fn set_frames(&mut self, bake: &CrowdBake, frames: u32) {
        self.clip_frames.clear();
        self.clip_first.clear();
        let mut total = 0u32;
        for c in &bake.clips {
            let n = if c.seconds > 0.0 && c.frames > 1 {
                frames
            } else {
                1
            };
            self.clip_first.push(total);
            self.clip_frames.push(n);
            total += n;
        }
    }

    /// The tallest level cell (in steps of 4 pixels) whose sheet fits [`CARD_ATLAS_BYTES`],
    /// for cards `aspect` times as wide as tall, and the high sheet with the same cells; the
    /// smallest tried when none does.
    fn fit(&mut self, aspect: f32) -> Result<(), CardMiss> {
        let cells = self.cells();
        let high = self.high_cells();
        let lay = |cell: [u32; 2], cells: u32| {
            let columns = (CARD_ATLAS_SIDE / cell[0]).min(cells).max(1);
            (columns, [columns * cell[0], cells.div_ceil(columns) * cell[1]])
        };
        let mut h = CARD_CELL_TALLEST;
        let mut last = CardMiss::NothingDrawn;
        while h >= CARD_CELL_SHORTEST {
            let w = (((h as f32 * aspect) / 4.0).ceil() as u32 * 4).clamp(4, CARD_ATLAS_SIDE);
            let (columns, size) = lay([w, h], cells);
            let high_cell = [w, h];
            let (high_columns, high_size) = lay(high_cell, high.max(1));
            let bytes = u64::from(size[0]) * u64::from(size[1]) * CARD_TEXEL_BYTES;
            if size[1] <= CARD_ATLAS_SIDE && high_size[1] <= CARD_ATLAS_SIDE && bytes <= CARD_ATLAS_BYTES {
                self.cell = [w, h];
                self.columns = columns;
                self.size = size;
                self.high_cell = high_cell;
                self.high_columns = high_columns;
                self.high_size = high_size;
                return Ok(());
            }
            last = CardMiss::TooLarge {
                cells,
                cell: [w, h],
                bytes,
            };
            h -= 4;
        }
        Err(last)
    }
}

/// A cursor over the bake's bytes; every read checks the length first.
pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) at: usize,
}

impl Reader<'_> {
    pub(crate) fn left(&self) -> usize {
        self.bytes.len().saturating_sub(self.at)
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len());
        let Some(end) = end else {
            return Err(format!(
                "the file ends at byte {} inside its header",
                self.bytes.len()
            ));
        };
        let s = &self.bytes[self.at..end];
        self.at = end;
        Ok(s)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    pub(crate) fn text(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        let b = self.take(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| "a name is not UTF-8".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> CrowdBake {
        CrowdBake {
            model: "a.glb".into(),
            fps: 30.0,
            joints: 2,
            skin_first: vec![0],
            nodes: vec![3],
            clips: vec![
                BakedClip {
                    name: "walk".into(),
                    first: 0,
                    frames: 2,
                    seconds: 0.03,
                },
                BakedClip {
                    name: "run".into(),
                    first: 2,
                    frames: 1,
                    seconds: 0.0,
                },
            ],
            mid_share: 0.3,
            far_share: 0.08,
            poses: (0..9).map(|i| [i as f32; 12]).collect(),
            body: None,
        }
    }

    #[test]
    fn a_bake_reads_back_as_written() {
        let b = small();
        let bytes = b.to_bytes();
        assert_eq!(CrowdBake::from_bytes(&bytes).unwrap(), b);
        assert_eq!(b.clip("run"), Some(1));
        assert_eq!(b.node_slot(3), Some(2));
        assert_eq!(b.slot_at(1, 0.0, 2), [8.0; 12]);
    }

    #[test]
    fn short_wrong_and_oversized_files_are_errors() {
        let bytes = small().to_bytes();
        for cut in [0, 10, FORMAT.len() + 5, bytes.len() - 1] {
            assert!(CrowdBake::from_bytes(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let e = CrowdBake::from_bytes(b"{\"format\":\"x\"}").unwrap_err();
        assert!(e.contains("not a"), "{e}");
        let mut big = bytes.clone();
        let at = FORMAT.len() + 1;
        big[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(CrowdBake::from_bytes(&big).unwrap_err().contains("rows"));
    }

    #[test]
    fn a_card_atlas_covers_every_posed_vertex_and_fits_its_bytes() {
        let mut b = small();
        // Identity rows everywhere, except the walk's second frame lifts everything by 1.
        let id = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        b.poses = vec![id; 9];
        b.poses[5][7] = 1.0;
        let rigid = crate::Part {
            mesh: crate::MeshData {
                positions: vec![[0.5, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, -0.25]],
                ..Default::default()
            },
            material: 0,
            transform: glam::Mat4::IDENTITY,
            node: Some(3),
            skin: None,
        };
        let a = card_atlas(&b, std::slice::from_ref(&rigid)).unwrap();
        assert_eq!(a.clip_frames, vec![CARD_FRAMES, 1]);
        assert_eq!(a.clip_first, vec![0, CARD_FRAMES]);
        assert_eq!(a.cells(), (CARD_FRAMES + 1) * CARD_DIRECTIONS);
        assert_eq!(a.high_cells(), a.cells() * 2);
        assert_eq!(a.high_cell, a.cell);
        assert_eq!(a.high_corner(a.high_columns + 1), a.high_cell);
        assert!((a.radius - 0.515).abs() < 1e-4, "{a:?}");
        // The walk's last atlas frame blends halfway up: the top is past 2.
        assert!(a.top > 2.0 && a.bottom < 0.0, "{a:?}");
        assert_eq!(a.cell[1], CARD_CELL_TALLEST);
        assert!(a.bytes() <= CARD_ATLAS_BYTES * 3);
        assert_eq!(a.cell_corner(a.columns + 1), [a.cell[0], a.cell[1]]);
        // A part on a node the bake left out draws nothing: no atlas.
        let off = crate::Part {
            node: Some(9),
            ..rigid
        };
        assert_eq!(card_atlas(&b, &[off]), Err(CardMiss::NothingDrawn));
    }

    #[test]
    fn a_tilted_view_fits_the_level_box_by_its_own_vertices() {
        let mut b = small();
        let id = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        b.poses = vec![id; 9];
        // A figure with a sword held out at waist height: the reach sets the card's radius.
        let points = vec![
            [0.0, 0.0, 0.0],
            [0.0, 1.8, 0.0],
            [1.5, 1.0, 0.0],
            [-0.3, 1.2, 0.2],
            [0.2, 0.0, -0.2],
        ];
        let rigid = crate::Part {
            mesh: crate::MeshData {
                positions: points.clone(),
                ..Default::default()
            },
            material: 0,
            transform: glam::Mat4::IDENTITY,
            node: Some(3),
            skin: None,
        };
        let a = card_atlas(&b, std::slice::from_ref(&rigid)).unwrap();
        assert_eq!(a.tilt(0), [1.0, 0.0, 0.0]);
        assert_eq!(a.tilts.len(), CARD_ELEVATIONS.len());
        for (row, &deg) in CARD_ELEVATIONS.iter().enumerate().skip(1) {
            let [k, lift, shift] = a.tilt(row);
            let (s, c) = deg.to_radians().sin_cos();
            // The whole cylinder would shrink the copy to this; its own vertices need less.
            let cylinder = ((a.top - a.bottom) / ((a.top - a.bottom) * c + 2.0 * a.radius * s))
                .min(2.0 * a.radius / ((a.top - a.bottom) * s + 2.0 * a.radius * c));
            assert!(k > cylinder * 1.15 && k <= 1.0, "{deg}: {k} against {cylinder}");
            // Every vertex, turned any way about up and tilted, lands inside the level box.
            for turn in 0..24 {
                let (ts, tc) = (turn as f32 * std::f32::consts::TAU / 24.0).sin_cos();
                for p in &points {
                    let (x, y, z) = (tc * p[0] + ts * p[2], p[1], tc * p[2] - ts * p[0]);
                    let ty = k * (c * y - s * z) + lift;
                    let tz = k * (s * y + c * z) + shift;
                    assert!(x.abs() * k <= a.radius + 1e-5, "{deg}: x {x}");
                    assert!(ty >= a.bottom - 1e-5 && ty <= a.top + 1e-5, "{deg}: y {ty}");
                    assert!(tz.abs() <= a.radius + 1e-5, "{deg}: z {tz}");
                }
            }
        }
    }

    #[test]
    fn a_bake_with_many_clips_gets_fewer_frames_before_it_goes_without() {
        let mut b = small();
        let id = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let walk = b.clips[0].clone();
        // 400 looping clips do not fit with 8 frames each even at 16 pixels; with fewer they do.
        b.clips = vec![walk; 400];
        let frames: u32 = b.clips.iter().map(|c| c.frames).sum();
        b.poses = vec![id; (frames * b.slots()) as usize];
        let rigid = crate::Part {
            mesh: crate::MeshData {
                positions: vec![[0.3, 0.0, 0.0], [0.0, 1.8, 0.0], [0.0, 0.0, -0.3]],
                ..Default::default()
            },
            material: 0,
            transform: glam::Mat4::IDENTITY,
            node: Some(3),
            skin: None,
        };
        let a = card_atlas(&b, std::slice::from_ref(&rigid)).unwrap();
        assert!(
            a.clip_frames.iter().all(|&n| (1..CARD_FRAMES).contains(&n)),
            "{:?}",
            &a.clip_frames[..2]
        );
        assert!(a.bytes() <= CARD_ATLAS_BYTES * 3);
        // 40,000 clips do not fit at all, and say why.
        b.clips = vec![b.clips[0].clone(); 40_000];
        let frames: u32 = b.clips.iter().map(|c| c.frames).sum();
        b.poses = vec![id; (frames * b.slots()) as usize];
        let miss = card_atlas(&b, std::slice::from_ref(&rigid)).unwrap_err();
        assert!(matches!(miss, CardMiss::TooLarge { .. }), "{miss:?}");
        assert!(miss.to_string().contains("fewer clips"), "{miss}");
    }
}
