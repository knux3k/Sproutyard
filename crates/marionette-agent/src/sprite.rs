//! Sprite operations (decision 0443, package TWO-2): pack PNG files into one atlas with a
//! regions file, and read a sprite-sheet JSON export into a `SpriteAnim`.
//!
//! Ownership: every image is decoded into an owned buffer, copied into the atlas buffer this
//! module owns, and dropped; the atlas and the regions file are written once each. Nothing is
//! kept between calls.

use crate::{Agent, Op, codes, op};
use marionette_core::sprite::{AtlasFile, AtlasRegion, SpriteAnim, SpriteAnimFrame, SpriteClip};
use marionette_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "atlas_pack",
            "Pack PNG files into one atlas PNG (`out`) and a regions file beside it \
             (`<name>.atlas.json`: image, size, a rectangle per file named by its file stem). \
             Use a region with `SpriteFrame { atlas, name }`, or its rectangle in `SpriteRegion` \
             or `SpriteAnim` frames. Deterministic: same files, same bytes.",
            true,
            atlas_pack,
        ),
        op(
            "sprite_sheet_import",
            "Read a sprite-sheet JSON export (frame rectangles and durations in milliseconds, \
             as a `frames` array or object, and `meta.frameTags` as clips; forward, reverse and \
             pingpong) into a `SpriteAnim`. With `id` and `scene` or `session` it is set on that \
             entity; without, the value is returned when it is small.",
            true,
            sprite_sheet_import,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// Most files one atlas takes.
const MAX_IMAGES: usize = 4096;
/// Names listed in an answer at most.
const LISTED: usize = 24;

#[derive(Deserialize, JsonSchema)]
pub struct PackInput {
    /// PNG files, relative to the project root. Each region is named by its file stem, so
    /// stems must differ.
    pub images: Vec<String>,
    /// The atlas PNG to write, e.g. `art/hero.png`; the regions file is written beside it as
    /// `art/hero.atlas.json`.
    pub out: String,
    /// Transparent pixels between regions (default 1).
    #[serde(default = "one")]
    pub padding: u32,
    /// Largest atlas side in pixels (default 4096).
    #[serde(default = "max_side")]
    pub max_size: u32,
}

fn one() -> u32 {
    1
}

fn max_side() -> u32 {
    4096
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct PackOutput {
    /// The atlas PNG written.
    pub atlas: String,
    /// The regions file written (give it to `SpriteFrame.atlas`, relative to the scene).
    pub regions_file: String,
    pub width: u32,
    pub height: u32,
    /// Regions packed.
    pub count: usize,
    /// The first region names, sorted.
    pub names: Vec<String>,
}

/// Places rectangles of `sizes` (width, height) on shelves in an atlas `side` pixels wide,
/// tallest first (ties by index, so the result is fixed). Returns each rectangle's corner and
/// the height used, or `None` when they do not fit in `side` x `side`.
pub fn shelf_pack(sizes: &[(u32, u32)], side: u32, padding: u32) -> Option<(Vec<(u32, u32)>, u32)> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(sizes[i].1), std::cmp::Reverse(sizes[i].0), i));
    let mut at = vec![(0u32, 0u32); sizes.len()];
    let (mut x, mut y, mut shelf) = (0u32, 0u32, 0u32);
    for i in order {
        let (w, h) = sizes[i];
        if w > side {
            return None;
        }
        if x > 0 && x.checked_add(w)? > side {
            y = y.checked_add(shelf)?.checked_add(padding)?;
            x = 0;
            shelf = 0;
        }
        if y.checked_add(h)? > side {
            return None;
        }
        at[i] = (x, y);
        x = x.checked_add(w)?.checked_add(padding)?;
        shelf = shelf.max(h);
    }
    Some((at, y + shelf))
}

/// `dir/name.png` becomes `dir/name.atlas.json`.
fn regions_path(out: &str) -> String {
    let stem = out.strip_suffix(".png").unwrap_or(out);
    format!("{stem}.atlas.json")
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn atlas_pack(agent: &mut Agent, input: PackInput) -> Result<PackOutput, Errors> {
    if input.images.is_empty() || input.images.len() > MAX_IMAGES {
        return Err(bad(
            format!("{} images given; give 1 to {MAX_IMAGES}", input.images.len()),
            "list the PNG files to pack in `images`",
        ));
    }
    if !input.out.ends_with(".png") {
        return Err(bad("`out` must end in .png", "e.g. `art/hero.png`"));
    }
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    let mut images = Vec::with_capacity(input.images.len());
    for (i, path) in input.images.iter().enumerate() {
        let name = file_name(path);
        let name = name.strip_suffix(".png").unwrap_or(name).to_string();
        if let Some(j) = names.insert(name.clone(), i) {
            return Err(bad(
                format!("`{}` and `{path}` both make the region `{name}`", input.images[j]),
                "rename one file: regions are named by file stem",
            ));
        }
        let bytes = std::fs::read(agent.resolve(path)?).map_err(|e| {
            Errors::from(
                Diagnostic::error(codes::NOT_FOUND, format!("cannot read `{path}`: {e}"))
                    .fix("give PNG files relative to the project root"),
            )
        })?;
        let img = marionette_assets::decode_png(&bytes).map_err(|e| {
            bad(
                format!("`{path}` is not a PNG this engine reads: {e}"),
                "save it as an 8-bit PNG",
            )
        })?;
        images.push(img);
    }
    let sizes: Vec<(u32, u32)> = images.iter().map(|i| (i.width, i.height)).collect();
    let area: u64 = sizes
        .iter()
        .map(|&(w, h)| u64::from(w + input.padding) * u64::from(h + input.padding))
        .sum();
    // The smallest power-of-two square that might hold them, doubled until it does.
    let mut side = 16u32;
    while u64::from(side) * u64::from(side) < area && side < input.max_size {
        side *= 2;
    }
    let (at, used) = loop {
        if let Some(found) = shelf_pack(&sizes, side.min(input.max_size), input.padding) {
            break found;
        }
        if side >= input.max_size {
            return Err(bad(
                format!("the images do not fit in {0} x {0} pixels", input.max_size),
                "raise `max_size`, lower `padding` or pack fewer images per atlas",
            ));
        }
        side *= 2;
    };
    let width = side.min(input.max_size);
    let height = used.max(1);
    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    let mut regions = BTreeMap::new();
    for (name, &i) in &names {
        let (img, (x, y)) = (&images[i], at[i]);
        for row in 0..img.height as usize {
            let src = &img.rgba[row * img.width as usize * 4..(row + 1) * img.width as usize * 4];
            let start = ((y as usize + row) * width as usize + x as usize) * 4;
            rgba[start..start + src.len()].copy_from_slice(src);
        }
        regions.insert(
            name.clone(),
            AtlasRegion {
                x,
                y,
                width: img.width,
                height: img.height,
            },
        );
    }
    let file = AtlasFile {
        image: file_name(&input.out).to_string(),
        width,
        height,
        regions,
    };
    let regions_file = regions_path(&input.out);
    let text = serde_json::to_string_pretty(&file)
        .map_err(|e| Errors::from(Diagnostic::error(codes::INTERNAL, e.to_string())))?;
    agent.write_file(&input.out, &marionette_assets::encode_png(width, height, &rgba))?;
    agent.write_file(&regions_file, text.as_bytes())?;
    Ok(PackOutput {
        atlas: input.out,
        regions_file,
        width,
        height,
        count: file.regions.len(),
        names: file.regions.keys().take(LISTED).cloned().collect(),
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct SheetInput {
    /// The sprite-sheet JSON file, relative to the project root.
    pub file: String,
    /// Seconds per tick for turning milliseconds into ticks (default the scene's 1/60).
    pub dt: Option<f32>,
    /// Entity to set the `SpriteAnim` on (with `scene` or `session`).
    pub id: Option<u64>,
    /// Scene file to edit.
    pub scene: Option<String>,
    /// Live session to edit instead.
    pub session: Option<String>,
    /// Clip to start with (default the first tag, or every frame without tags).
    pub clip: Option<String>,
    /// Whether the clip loops (default true).
    pub looping: Option<bool>,
    /// Game tick the clip starts at (default 0).
    pub start_tick: Option<u64>,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct SheetOutput {
    /// The image the sheet names (`meta.image`), for `Sprite.image`.
    pub image: Option<String>,
    pub frames: usize,
    /// Clip names (the first few).
    pub clips: Vec<String>,
    /// True when the component was set on `id`.
    pub set: bool,
    /// The component, when not set and small enough to return.
    pub anim: Option<Value>,
    /// What was read differently from the file.
    pub notes: Vec<String>,
}

#[derive(Deserialize)]
struct SheetRect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct SheetFrame {
    #[serde(default)]
    filename: String,
    frame: SheetRect,
    #[serde(default)]
    duration: Option<f64>,
}

#[derive(Deserialize)]
struct SheetTag {
    name: String,
    from: u32,
    to: u32,
    #[serde(default)]
    direction: String,
}

/// Orders names with numbers by value: `walk 2` before `walk 10`.
fn natural_key(s: &str) -> Vec<(u8, u64, String)> {
    let mut key = Vec::new();
    let mut digits = String::new();
    let mut text = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !text.is_empty() {
                key.push((0, 0, std::mem::take(&mut text)));
            }
            digits.push(c);
        } else {
            if !digits.is_empty() {
                key.push((1, digits.parse().unwrap_or(u64::MAX), std::mem::take(&mut digits)));
            }
            text.push(c);
        }
    }
    if !digits.is_empty() {
        key.push((1, digits.parse().unwrap_or(u64::MAX), digits));
    }
    if !text.is_empty() {
        key.push((0, 0, text));
    }
    key
}

/// Reads a sheet's JSON text into a `SpriteAnim` and the image it names. `dt` is seconds per
/// tick.
pub fn read_sheet(text: &str, dt: f32) -> Result<(SpriteAnim, Option<String>, Vec<String>), String> {
    let root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut notes = Vec::new();
    let frames_v = root.get("frames").ok_or("no `frames`")?;
    let mut frames: Vec<SheetFrame> = match frames_v {
        Value::Array(list) => list
            .iter()
            .map(|f| serde_json::from_value(f.clone()).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?,
        Value::Object(map) => {
            let mut list: Vec<SheetFrame> = map
                .iter()
                .map(|(name, f)| {
                    let mut f: SheetFrame = serde_json::from_value(f.clone()).map_err(|e| e.to_string())?;
                    f.filename = name.clone();
                    Ok::<_, String>(f)
                })
                .collect::<Result<_, _>>()?;
            // Object keys come back sorted as text; frame numbers are put in number order.
            list.sort_by_key(|f| natural_key(&f.filename));
            notes.push("`frames` is an object: frames ordered by name, numbers by value".into());
            list
        }
        _ => return Err("`frames` is neither an array nor an object".into()),
    };
    if frames.is_empty() || frames.len() > marionette_core::sprite::MAX_FRAMES {
        return Err(format!(
            "{} frames; give 1 to {}",
            frames.len(),
            marionette_core::sprite::MAX_FRAMES
        ));
    }
    let dt = if dt.is_finite() && dt > 0.0 {
        f64::from(dt)
    } else {
        1.0 / 60.0
    };
    let ticks = |ms: Option<f64>| -> u32 {
        let ms = ms.filter(|m| m.is_finite() && *m > 0.0).unwrap_or(100.0);
        (ms / 1000.0 / dt).round().clamp(1.0, f64::from(u32::MAX)) as u32
    };
    let mut anim = SpriteAnim {
        frames: frames
            .drain(..)
            .map(|f| SpriteAnimFrame {
                x: f.frame.x,
                y: f.frame.y,
                width: f.frame.w.max(1),
                height: f.frame.h.max(1),
                ticks: ticks(f.duration),
            })
            .collect(),
        speed: 1.0,
        looping: true,
        ..Default::default()
    };
    let tags: Vec<SheetTag> = match root.pointer("/meta/frameTags") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("`meta.frameTags`: {e}"))?,
        None => Vec::new(),
    };
    let base = anim.frames.len() as u32;
    for t in tags {
        if t.from > t.to || t.to >= base {
            notes.push(format!(
                "tag `{}` names frames outside the sheet; left out",
                t.name
            ));
            continue;
        }
        let forward: Vec<u32> = (t.from..=t.to).collect();
        let order: Vec<u32> = match t.direction.as_str() {
            "reverse" => forward.iter().rev().copied().collect(),
            "pingpong" => {
                let back = forward.iter().rev().skip(1).take(forward.len().saturating_sub(2));
                forward.iter().chain(back).copied().collect()
            }
            _ => forward,
        };
        let contiguous = order.windows(2).all(|w| w[1] == w[0] + 1);
        let from = if contiguous {
            order[0]
        } else {
            // A clip is a run of frames: reverse and pingpong get their own copies at the end.
            let from = anim.frames.len() as u32;
            let copies: Vec<SpriteAnimFrame> = order.iter().map(|&i| anim.frames[i as usize]).collect();
            anim.frames.extend(copies);
            from
        };
        anim.clips.push(SpriteClip {
            name: t.name,
            from,
            count: order.len() as u32,
        });
    }
    if anim.frames.len() > marionette_core::sprite::MAX_FRAMES {
        return Err("too many frames after expanding reverse and pingpong clips".into());
    }
    anim.clip = anim.clips.first().map(|c| c.name.clone()).unwrap_or_default();
    let image = root
        .pointer("/meta/image")
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok((anim, image, notes))
}

/// The JSON value of a `SpriteAnim`, as scenes write it.
fn anim_value(a: &SpriteAnim) -> Value {
    json!({
        "frames": a.frames.iter().map(|f| json!({
            "x": f.x, "y": f.y, "width": f.width, "height": f.height, "ticks": f.ticks,
        })).collect::<Vec<_>>(),
        "clips": a.clips.iter().map(|c| json!({ "name": c.name, "from": c.from, "count": c.count })).collect::<Vec<_>>(),
        "clip": a.clip,
        "start_tick": a.start_tick,
        "speed": a.speed,
        "looping": a.looping,
    })
}

fn sprite_sheet_import(agent: &mut Agent, input: SheetInput) -> Result<SheetOutput, Errors> {
    let path = agent.resolve(&input.file)?;
    let text = std::fs::read_to_string(&path).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::NOT_FOUND, format!("cannot read `{}`: {e}", input.file))
                .fix("give the sheet's JSON file relative to the project root"),
        )
    })?;
    let (mut anim, image, notes) = read_sheet(&text, input.dt.unwrap_or(1.0 / 60.0)).map_err(|e| {
        bad(
            format!("`{}` is not a sprite-sheet JSON this reads: {e}", input.file),
            "export frames with rectangles (`frame: {x, y, w, h}`) and `duration` in milliseconds",
        )
    })?;
    if let Some(clip) = input.clip {
        if !anim.clips.iter().any(|c| c.name == clip) {
            return Err(bad(
                format!("the sheet has no clip `{clip}`"),
                "leave `clip` out to start with the first tag",
            ));
        }
        anim.clip = clip;
    }
    anim.looping = input.looping.unwrap_or(true);
    anim.start_tick = input.start_tick.unwrap_or(0);
    let value = anim_value(&anim);
    let frames = anim.frames.len();
    let clips = anim.clips.iter().take(LISTED).map(|c| c.name.clone()).collect();
    let set = match input.id {
        Some(id) => {
            let mut call = json!({ "id": id, "component": "SpriteAnim", "value": value });
            if let Some(scene) = &input.scene {
                call["scene"] = json!(scene);
            }
            if let Some(session) = &input.session {
                call["session"] = json!(session);
            }
            agent.call("component_set", call)?;
            true
        }
        None => false,
    };
    // Answers stay near 2 KB: a large clip set is written to an entity instead.
    let anim = (!set && value.to_string().len() <= 1500).then_some(value);
    Ok(SheetOutput {
        image,
        frames,
        clips,
        set,
        anim,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_are_fixed_and_padded() {
        let (at, used) = shelf_pack(&[(8, 8), (16, 4), (4, 16)], 32, 1).unwrap();
        // Tallest first: the 4x16 at the origin, then 8x8, then 16x4 on the same shelf.
        assert_eq!(at, vec![(5, 0), (14, 0), (0, 0)]);
        assert_eq!(used, 16);
        assert!(shelf_pack(&[(40, 1)], 32, 1).is_none());
    }

    #[test]
    fn natural_order_puts_numbers_by_value() {
        let mut names = vec!["walk 10", "walk 2", "walk 1"];
        names.sort_by_key(|n| natural_key(n));
        assert_eq!(names, ["walk 1", "walk 2", "walk 10"]);
    }

    #[test]
    fn a_sheet_becomes_frames_and_clips() {
        let text = r#"{
            "frames": [
                {"filename": "a", "frame": {"x": 0, "y": 0, "w": 16, "h": 16}, "duration": 100},
                {"filename": "b", "frame": {"x": 16, "y": 0, "w": 16, "h": 16}, "duration": 50},
                {"filename": "c", "frame": {"x": 32, "y": 0, "w": 16, "h": 16}, "duration": 50}
            ],
            "meta": {"image": "hero.png", "frameTags": [
                {"name": "walk", "from": 0, "to": 2, "direction": "forward"},
                {"name": "back", "from": 0, "to": 2, "direction": "pingpong"}
            ]}
        }"#;
        let (a, image, _) = read_sheet(text, 1.0 / 60.0).unwrap();
        assert_eq!(image.as_deref(), Some("hero.png"));
        assert_eq!(
            a.frames.iter().map(|f| f.ticks).collect::<Vec<_>>()[..3],
            [6, 3, 3]
        );
        assert_eq!(a.clips[0].from, 0);
        assert_eq!(a.clips[0].count, 3);
        // Pingpong 0,1,2,1 is not a run: copied to the end.
        assert_eq!((a.clips[1].from, a.clips[1].count), (3, 4));
        assert_eq!(a.frames[6].x, 16);
        assert_eq!(a.clip, "walk");
        let mut a = a;
        assert!(marionette_core::sprite::check_anim(&mut a).is_ok());
    }

    #[test]
    fn object_frames_are_ordered_by_number() {
        let text = r#"{"frames": {
            "f 10": {"frame": {"x": 10, "y": 0, "w": 1, "h": 1}},
            "f 2": {"frame": {"x": 2, "y": 0, "w": 1, "h": 1}}
        }}"#;
        let (a, _, notes) = read_sheet(text, 1.0 / 60.0).unwrap();
        assert_eq!(a.frames[0].x, 2);
        assert_eq!(a.frames[1].ticks, 6);
        assert_eq!(notes.len(), 1);
    }
}
