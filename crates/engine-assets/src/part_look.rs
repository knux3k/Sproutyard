//! The look of a part library (package ANI-14, decision 0849): one atlas holding every part's
//! colour, surface (roughness and metal), normal and glow, so parts of wood, metal or bone
//! draw with one material, and up to [`MAX_SLOTS`] material slots for parts that need another
//! way of drawing (cut out, see-through, both faces, unlit, glowing).
//!
//! Ownership: [`LookBuilder`] owns a copy of each source material's images while a library
//! is baked (the source models are dropped file by file); [`LookBuilder::finish`] packs them
//! into a [`PartLook`], which the library owns. [`Cell::map`] borrows a mesh's texture
//! coordinates and rewrites them into the atlas in place.

use crate::{AlphaMode, Image, MaterialData, ModelData, UvTransform};

/// Most material slots of one library.
pub const MAX_SLOTS: usize = 4;
/// Longest side of a library atlas.
pub const MAX_ATLAS: u32 = 4096;
/// Default side of a library atlas.
pub const DEFAULT_ATLAS: u32 = 1024;
/// Largest and smallest atlas cell of one material; cells shrink toward the smallest when
/// the atlas is full.
pub const MAX_CELL: u32 = 128;
const MIN_CELL: u32 = 16;
/// Mip levels a renderer makes of the atlas: down to one texel for the smallest cell with
/// its border, so no level mixes one material's texels with a neighbour's.
pub const MIP_LEVELS: usize = (2 * MIN_CELL).trailing_zeros() as usize + 1;
/// How far a texture coordinate may lie outside 0 to 1: an atlas cell cannot repeat.
const UV_SLACK: f32 = 1e-3;

/// How the parts of one slot draw. Slots are ordered opaque, cut out, see-through, so the
/// see-through ones draw last.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub alpha: AlphaMode,
    pub double_sided: bool,
    pub unlit: bool,
    /// The glow image's scale (linear light at a glow texel of 255); 0 for a slot that
    /// gives off no light.
    pub glow: f32,
}

impl Slot {
    fn of(m: &MaterialData) -> Self {
        Self {
            alpha: m.alpha_mode,
            double_sided: m.double_sided,
            unlit: m.unlit,
            glow: m.emissive.iter().copied().fold(0.0, f32::max),
        }
    }

    /// The order slots sort in, and what makes two materials share one.
    fn key(&self) -> (u8, u32, bool, bool, bool) {
        let (class, cutoff) = match self.alpha {
            AlphaMode::Opaque => (0, 0),
            AlphaMode::Mask { cutoff } => (1, cutoff.to_bits()),
            AlphaMode::Blend => (2, 0),
        };
        (class, cutoff, self.double_sided, self.unlit, self.glow > 0.0)
    }
}

/// A library's atlas and slots.
#[derive(Debug, Clone, PartialEq)]
pub struct PartLook {
    pub slots: Vec<Slot>,
    /// Per mesh of the library, in its mesh order (per place: surface, variants, under, over),
    /// its slot.
    pub mesh_slots: Vec<u8>,
    /// sRGB colour and alpha.
    pub color: Image,
    /// Linear: green roughness, blue metal (as glTF), red and alpha 255.
    pub surface: Image,
    /// Linear tangent-space normal; only when a part's material has a normal map.
    pub normal: Option<Image>,
    /// sRGB light given off, over each slot's `glow`; only when a slot glows.
    pub glow: Option<Image>,
}

/// One material's place in the atlas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub x: u32,
    pub y: u32,
    pub side: u32,
    /// The atlas side.
    pub atlas: u32,
    /// The slot its parts draw in.
    pub slot: u8,
}

impl Cell {
    /// Moves texture coordinates `uvs` (of a material with `transform`) into this cell: 0 and
    /// 1 land on the centres of its edge texels, so sampling never reads a neighbour at full
    /// size. A coordinate outside 0 to 1 (a repeating texture) is refused when `textured`;
    /// an untextured material's cell is one colour, so its coordinates are clamped.
    pub fn map(
        &self,
        uvs: &mut [[f32; 2]],
        transform: Option<UvTransform>,
        textured: bool,
    ) -> Result<(), String> {
        let a = self.atlas as f32;
        let span = (self.side - 1) as f32;
        for uv in uvs {
            let t = transform.map_or(*uv, |t| t.apply(*uv));
            if textured && t.iter().any(|&c| !(-UV_SLACK..=1.0 + UV_SLACK).contains(&c)) {
                return Err(format!(
                    "texture coordinate ({:.3}, {:.3}) repeats its texture; a part's coordinates lie within 0 to 1",
                    t[0], t[1]
                ));
            }
            let [u, v] = t.map(|c| c.clamp(0.0, 1.0));
            *uv = [
                (self.x as f32 + 0.5 + u * span) / a,
                (self.y as f32 + 0.5 + v * span) / a,
            ];
        }
        Ok(())
    }
}

/// What one cell is made from: a material's factors and its images (copies, so the source
/// model can be dropped).
struct Source {
    material: MaterialData,
    color: Option<Image>,
    surface: Option<Image>,
    normal: Option<Image>,
    glow: Option<Image>,
    side: u32,
}

/// Collects the materials of a library's parts, one cell each, while the bake reads them.
#[derive(Default)]
pub struct LookBuilder {
    sources: Vec<Source>,
    /// (file, material) of each source, so a material shared by many parts has one cell.
    keys: Vec<(String, usize)>,
}

impl LookBuilder {
    /// The cell index of `model`'s material `material` (file `file`), added once.
    pub fn add(&mut self, file: &str, model: &ModelData, material: usize) -> usize {
        if let Some(k) = self.keys.iter().position(|(f, m)| f == file && *m == material) {
            return k;
        }
        let m = model.materials.get(material).cloned().unwrap_or_default();
        // The images are copied: the bake reads one file at a time and drops it.
        let image = |i: Option<usize>| i.and_then(|i| model.images.get(i)).cloned();
        let (color, surface, normal, glow) = (
            image(m.base_color_texture),
            image(m.metallic_roughness_texture),
            image(m.normal_texture),
            image(m.emissive_texture),
        );
        let side = [&color, &surface, &normal, &glow]
            .iter()
            .filter_map(|i| i.as_ref())
            .map(|i| i.width.max(i.height))
            .max()
            .map_or(MIN_CELL, |s| prev_power_of_two(s).clamp(MIN_CELL, MAX_CELL));
        self.sources.push(Source {
            material: m,
            color,
            surface,
            normal,
            glow,
            side,
        });
        self.keys.push((file.to_string(), material));
        self.sources.len() - 1
    }

    /// Whether cell `k`'s material has any texture (its coordinates matter).
    pub fn textured(&self, k: usize) -> bool {
        self.sources.get(k).is_some_and(|s| {
            s.color.is_some() || s.surface.is_some() || s.normal.is_some() || s.glow.is_some()
        })
    }

    /// The texture coordinate transform of cell `k`'s material.
    pub fn transform(&self, k: usize) -> Option<UvTransform> {
        self.sources.get(k).and_then(|s| s.material.uv_transform)
    }

    /// Packs every cell into an atlas of side `atlas` (cells shrink while they do not fit) and
    /// draws it; the slots come from the materials' ways of drawing. `mesh_slots` is left
    /// empty for the caller, who knows the library's mesh order.
    pub fn finish(&self, atlas: u32) -> Result<(PartLook, Vec<Cell>), String> {
        if !(MIN_CELL..=MAX_ATLAS).contains(&atlas) || !atlas.is_power_of_two() {
            return Err(format!(
                "atlas side {atlas}: a power of two from {MIN_CELL} to {MAX_ATLAS}"
            ));
        }
        // Slots: each distinct way of drawing, in key order.
        let mut slots: Vec<Slot> = Vec::new();
        for s in &self.sources {
            let mine = Slot::of(&s.material);
            match slots.iter_mut().find(|k| k.key() == mine.key()) {
                Some(k) => k.glow = k.glow.max(mine.glow),
                None => slots.push(mine),
            }
        }
        slots.sort_by_key(Slot::key);
        if slots.len() > MAX_SLOTS {
            return Err(format!(
                "the parts' materials draw {} ways (opaque, cut out, see-through, both faces, unlit, glowing); a library holds at most {MAX_SLOTS}",
                slots.len()
            ));
        }
        let mut sides: Vec<u32> = self.sources.iter().map(|s| s.side).collect();
        // Each cell sits in a square twice its side: a border of half its side all round
        // repeats its edge texels, so a sample half a texel past its edge at any mip level
        // still reads the same material.
        let places = loop {
            let spaces: Vec<u32> = sides.iter().map(|s| 2 * s).collect();
            if let Some(p) = pack(&spaces, atlas) {
                break p;
            }
            if sides.iter().all(|&s| s <= MIN_CELL) {
                return Err(format!(
                    "{} materials do not fit an atlas of side {atlas}",
                    sides.len()
                ));
            }
            sides.iter_mut().for_each(|s| *s = (*s / 2).max(MIN_CELL));
        };
        let glows = slots.iter().any(|s| s.glow > 0.0);
        let bumpy = self.sources.iter().any(|s| s.normal.is_some());
        let blank = |fill: [u8; 4], srgb: bool| Image {
            width: atlas,
            height: atlas,
            rgba: fill.repeat((atlas * atlas) as usize),
            srgb,
        };
        let mut look = PartLook {
            mesh_slots: Vec::new(),
            color: blank([255; 4], true),
            surface: blank([255; 4], false),
            normal: bumpy.then(|| blank([128, 128, 255, 255], false)),
            glow: glows.then(|| blank([0, 0, 0, 255], true)),
            slots,
        };
        let lut = crate::mips::srgb_to_linear_table();
        let mut cells = Vec::with_capacity(self.sources.len());
        for (s, &(x, y)) in self.sources.iter().zip(&places) {
            let side = sides[cells.len()];
            let mine = Slot::of(&s.material).key();
            let slot = look.slots.iter().position(|k| k.key() == mine).unwrap_or(0);
            let glow_scale = look.slots.get(slot).map_or(0.0, |k| k.glow);
            let m = &s.material;
            let border = side / 2;
            let span = (side - 1).max(1) as f32;
            for ty in 0..2 * side {
                for tx in 0..2 * side {
                    // The cell texel this one repeats (itself inside the cell).
                    let at_cell = |t: u32| t.saturating_sub(border).min(side - 1) as f32 / span;
                    let uv = [at_cell(tx), at_cell(ty)];
                    let at = (((y + ty) * atlas + x + tx) * 4) as usize;
                    let c = s.color.as_ref().map_or([255.0; 4], |i| sample(i, uv));
                    let rgb = [0, 1, 2].map(|k| lut[c[k] as usize] * m.base_color[k]);
                    let color = [
                        crate::mips::linear_to_srgb8(rgb[0]),
                        crate::mips::linear_to_srgb8(rgb[1]),
                        crate::mips::linear_to_srgb8(rgb[2]),
                        unit8(c[3] / 255.0 * m.base_color[3]),
                    ];
                    let mr = s.surface.as_ref().map_or([255.0; 4], |i| sample(i, uv));
                    let surface = [
                        255,
                        unit8(mr[1] / 255.0 * m.roughness),
                        unit8(mr[2] / 255.0 * m.metallic),
                        255,
                    ];
                    let n = s
                        .normal
                        .as_ref()
                        .map_or([128.0, 128.0, 255.0, 255.0], |i| sample(i, uv));
                    look.color.rgba[at..at + 4].copy_from_slice(&color);
                    look.surface.rgba[at..at + 4].copy_from_slice(&surface);
                    if let Some(img) = look.normal.as_mut() {
                        img.rgba[at..at + 4].copy_from_slice(&scaled_normal(n, m.normal_scale));
                    }
                    if let Some(g) = look.glow.as_mut()
                        && glow_scale > 0.0
                    {
                        let e = s.glow.as_ref().map_or([255.0; 4], |i| sample(i, uv));
                        let light = [0, 1, 2].map(|k| {
                            crate::mips::linear_to_srgb8(lut[e[k] as usize] * m.emissive[k] / glow_scale)
                        });
                        g.rgba[at..at + 3].copy_from_slice(&light);
                    }
                }
            }
            cells.push(Cell {
                x: x + border,
                y: y + border,
                side,
                atlas,
                slot: slot as u8,
            });
        }
        Ok((look, cells))
    }
}

impl PartLook {
    /// Appends the look to a library file (format 2): slots, mesh slots, then the images as PNG.
    pub(crate) fn write(&self, out: &mut Vec<u8>) {
        let u = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        out.push(self.slots.len() as u8);
        for s in &self.slots {
            let (class, cutoff) = match s.alpha {
                AlphaMode::Opaque => (0u8, 0.0f32),
                AlphaMode::Mask { cutoff } => (1, cutoff),
                AlphaMode::Blend => (2, 0.0),
            };
            out.extend_from_slice(&[class, u8::from(s.double_sided), u8::from(s.unlit)]);
            u(out, cutoff.to_bits());
            u(out, s.glow.to_bits());
        }
        u(out, self.mesh_slots.len() as u32);
        out.extend_from_slice(&self.mesh_slots);
        let images = [
            Some(&self.color),
            Some(&self.surface),
            self.normal.as_ref(),
            self.glow.as_ref(),
        ];
        for img in images {
            match img {
                Some(i) => {
                    let png = crate::encode_png(i.width, i.height, &i.rgba);
                    u(out, png.len() as u32);
                    out.extend_from_slice(&png);
                }
                None => u(out, 0),
            }
        }
    }

    /// Reads what [`PartLook::write`] wrote, for a library of `meshes` meshes.
    pub(crate) fn read(r: &mut crate::crowd::Reader<'_>, meshes: usize) -> Result<Self, String> {
        let n = r.u8()? as usize;
        if n == 0 || n > MAX_SLOTS {
            return Err(format!("{n} material slots; a library holds 1 to {MAX_SLOTS}"));
        }
        let mut slots = Vec::with_capacity(n);
        for _ in 0..n {
            let (class, double_sided, unlit) = (r.u8()?, r.u8()? != 0, r.u8()? != 0);
            let cutoff = r.f32()?;
            let glow = r.f32()?;
            let alpha = match class {
                0 => AlphaMode::Opaque,
                1 => AlphaMode::Mask { cutoff },
                2 => AlphaMode::Blend,
                k => return Err(format!("material slot alpha mode {k}")),
            };
            if !glow.is_finite() || glow < 0.0 {
                return Err(format!("material slot glow {glow}"));
            }
            slots.push(Slot {
                alpha,
                double_sided,
                unlit,
                glow,
            });
        }
        let k = r.u32()? as usize;
        if k != meshes {
            return Err(format!("{k} mesh slots for {meshes} meshes"));
        }
        let mesh_slots = r.take(k)?.to_vec();
        if let Some(bad) = mesh_slots.iter().find(|&&s| s as usize >= n) {
            return Err(format!("a mesh names material slot {bad} of {n}"));
        }
        let mut images: [Option<Image>; 4] = Default::default();
        for (i, img) in images.iter_mut().enumerate() {
            let len = r.u32()? as usize;
            if len == 0 {
                continue;
            }
            let mut image = crate::decode_png(r.take(len)?)?;
            if image.width != image.height || !image.width.is_power_of_two() || image.width > MAX_ATLAS {
                return Err(format!("atlas image {i} is {}x{}", image.width, image.height));
            }
            // Colour and glow are sRGB, surface and normal data.
            image.srgb = i == 0 || i == 3;
            *img = Some(image);
        }
        let [Some(color), Some(surface), normal, glow] = images else {
            return Err("the atlas lacks its colour or surface image".into());
        };
        if std::iter::once(&surface)
            .chain(&normal)
            .chain(&glow)
            .any(|i| i.width != color.width)
        {
            return Err("atlas images differ in size".into());
        }
        Ok(Self {
            slots,
            mesh_slots,
            color,
            surface,
            normal,
            glow,
        })
    }
}

fn unit8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn prev_power_of_two(v: u32) -> u32 {
    if v == 0 { 0 } else { 1 << (31 - v.leading_zeros()) }
}

/// A normal texel with its xy scaled by `scale` (glTF `normalTexture.scale`), renormalized.
fn scaled_normal(n: [f32; 4], scale: f32) -> [u8; 4] {
    let mut v = [0, 1, 2].map(|k| n[k] / 255.0 * 2.0 - 1.0);
    v[0] *= scale;
    v[1] *= scale;
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    let e = |c: f32| unit8((c / len + 1.0) / 2.0);
    [e(v[0]), e(v[1]), e(v[2]), 255]
}

/// `image` at `uv` (0 to 1, clamped), bilinear, as byte values.
fn sample(image: &Image, uv: [f32; 2]) -> [f32; 4] {
    let (w, h) = (image.width.max(1), image.height.max(1));
    if image.rgba.len() < (w * h * 4) as usize {
        return [255.0; 4];
    }
    let fx = (uv[0].clamp(0.0, 1.0) * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (uv[1].clamp(0.0, 1.0) * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (fx as u32, fy as u32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [0, 1, 2, 3].map(|k| f32::from(image.rgba[i + k]))
    };
    let (a, b, c, d) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
    [0, 1, 2, 3].map(|k| {
        let top = a[k] + (b[k] - a[k]) * ax;
        let bottom = c[k] + (d[k] - c[k]) * ax;
        top + (bottom - top) * ay
    })
}

/// Corners of square cells of power-of-two `sides` in an atlas of side `atlas`, or `None`
/// when they do not fit. Larger cells go first, in rows; every corner is then a multiple of
/// its cell's side, so a cell's mip levels stay inside it down to one texel. Equal sides keep
/// their input order, so the same parts give the same atlas.
pub fn pack(sides: &[u32], atlas: u32) -> Option<Vec<(u32, u32)>> {
    let mut order: Vec<usize> = (0..sides.len()).collect();
    order.sort_by(|&a, &b| sides[b].cmp(&sides[a]));
    let mut out = vec![(0, 0); sides.len()];
    let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
    for i in order {
        let s = sides[i];
        if s > atlas {
            return None;
        }
        if x + s > atlas {
            x = 0;
            y += row;
            row = 0;
        }
        if y + s > atlas {
            return None;
        }
        out[i] = (x, y);
        x += s;
        row = row.max(s);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_pack_aligned_and_shrink_only_when_full() {
        let p = pack(&[4, 256, 64, 64, 256], 512).unwrap();
        assert_eq!(p[1], (0, 0));
        assert_eq!(p[4], (256, 0));
        assert_eq!(p[2], (0, 256));
        assert_eq!(p[3], (64, 256));
        assert_eq!(p[0], (128, 256));
        for (&(x, y), &s) in p.iter().zip(&[4u32, 256, 64, 64, 256]) {
            assert_eq!((x % s, y % s), (0, 0));
        }
        assert!(pack(&[256; 5], 512).is_none());
    }

    #[test]
    fn coordinates_land_on_their_cells_texel_centres_and_repeats_are_refused() {
        let cell = Cell {
            x: 8,
            y: 4,
            side: 4,
            atlas: 16,
            slot: 0,
        };
        let mut uvs = [[0.0, 0.0], [1.0, 1.0]];
        cell.map(&mut uvs, None, true).unwrap();
        assert_eq!(uvs, [[8.5 / 16.0, 4.5 / 16.0], [11.5 / 16.0, 7.5 / 16.0]]);
        assert!(cell.map(&mut [[2.0, 0.5]], None, true).is_err());
        cell.map(&mut [[2.0, 0.5]], None, false).unwrap();
    }

    #[test]
    fn factors_go_into_the_atlas_and_ways_of_drawing_become_slots() {
        let model = |m: MaterialData| ModelData {
            materials: vec![m],
            ..Default::default()
        };
        let red = MaterialData {
            base_color: [1.0, 0.0, 0.0, 1.0],
            roughness: 0.5,
            metallic: 0.0,
            ..Default::default()
        };
        let glass = MaterialData {
            alpha_mode: AlphaMode::Blend,
            base_color: [1.0, 1.0, 1.0, 0.5],
            ..Default::default()
        };
        let lamp = MaterialData {
            emissive: [4.0, 2.0, 0.0],
            ..Default::default()
        };
        let mut b = LookBuilder::default();
        let k = [
            b.add("a.glb", &model(red), 0),
            b.add("b.glb", &model(glass), 0),
            b.add("c.glb", &model(lamp), 0),
            b.add("a.glb", &model(MaterialData::default()), 0),
        ];
        assert_eq!(k, [0, 1, 2, 0]);
        let (look, cells) = b.finish(64).unwrap();
        // Opaque, opaque glowing, see-through.
        assert_eq!(look.slots.len(), 3);
        assert_eq!(look.slots[1].glow, 4.0);
        assert_eq!(look.slots[2].alpha, AlphaMode::Blend);
        assert_eq!(cells.iter().map(|c| c.slot).collect::<Vec<_>>(), [0, 2, 1]);
        let at = |img: &Image, c: &Cell| {
            let i = ((c.y * img.width + c.x) * 4) as usize;
            [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
        };
        assert_eq!(at(&look.color, &cells[0]), [255, 0, 0, 255]);
        assert_eq!(at(&look.surface, &cells[0])[1], 128);
        assert_eq!(at(&look.color, &cells[1])[3], 128);
        let glow = look.glow.as_ref().unwrap();
        assert_eq!(at(glow, &cells[2])[0], 255);
        assert_eq!(at(glow, &cells[0])[0], 0);
    }

    #[test]
    fn too_many_ways_of_drawing_are_refused() {
        let mut b = LookBuilder::default();
        for (i, (alpha, double_sided)) in [
            (AlphaMode::Opaque, false),
            (AlphaMode::Opaque, true),
            (AlphaMode::Blend, false),
            (AlphaMode::Blend, true),
            (AlphaMode::Mask { cutoff: 0.5 }, false),
        ]
        .into_iter()
        .enumerate()
        {
            let m = MaterialData {
                alpha_mode: alpha,
                double_sided,
                ..Default::default()
            };
            b.add(
                &format!("{i}.glb"),
                &ModelData {
                    materials: vec![m],
                    ..Default::default()
                },
                0,
            );
        }
        assert!(b.finish(64).unwrap_err().contains("at most 4"));
    }
}
