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
        if rest != need {
            return Err(format!("the pose image has {rest} bytes, {need} expected"));
        }
        let mut poses = Vec::with_capacity(rows);
        for chunk in bytes[r.at..].chunks_exact(48) {
            let mut row = [0.0f32; 12];
            for (v, b) in row.iter_mut().zip(chunk.chunks_exact(4)) {
                *v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
            poses.push(row);
        }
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
        })
    }
}

/// Reads the bake file `file` (relative to `base_dir`).
pub fn load_crowd_bake(file: &str, base_dir: &Path) -> Result<CrowdBake, String> {
    let path = base_dir.join(file);
    let bytes = engine_host::files::read(&path).map_err(|e| format!("cannot read `{file}`: {e}"))?;
    CrowdBake::from_bytes(&bytes).map_err(|e| format!("`{file}`: {e}"))
}

/// A cursor over the bake's bytes; every read checks the length first.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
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

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn text(&mut self) -> Result<String, String> {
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
}
