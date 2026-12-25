//! Import of the common open tile-editor JSON map format (decision 0446, package TWO-4): the
//! text a map editor saves as JSON becomes the entities of a scene, as plain JSON values the
//! `tilemap_import` operation hands to `entity_create`.
//!
//! What is read: orthogonal, finite maps with one embedded tileset image and plain number
//! arrays for tile layers; tile properties `solid` and `one_way`; tile animations; layer
//! parallax; object layers. What is refused names the editor setting that fixes it.
//!
//! - Each run of tile layers with the same parallax becomes one `TileMap` entity (and a
//!   `Parallax` when the layers move against the camera, and a `TileRules` for animated
//!   tiles). Draw layers count up in map order.
//! - Each distinct tile (with its flips) in use gets one palette symbol, assigned in tile
//!   order from a fixed list; `.` is the empty cell. At most 93 distinct tiles.
//! - Each object becomes an entity named like the object, placed in world units, with a
//!   [`crate::TileObject`] that keeps its class, size and properties.
//!
//! Ownership: the input text is parsed once into a `serde_json::Value` that this module
//! borrows while reading; the result owns new `Value`s and strings.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Most objects one import creates.
pub const MAX_OBJECTS: usize = 2000;
/// Most distinct tiles (with flips) in one map: printable ASCII except the space and `.`.
pub const MAX_TILES: usize = 93;

const FLIP_X: u64 = 0x8000_0000;
const FLIP_Y: u64 = 0x4000_0000;
const FLIP_DIAGONAL: u64 = 0x2000_0000;
const GID_MASK: u64 = 0x0fff_ffff;

/// How to place the import.
#[derive(Debug, Clone)]
pub struct Options {
    /// Name of the first map entity (later ones add their first layer's name).
    pub name: String,
    /// World units per cell, x and y.
    pub cell: [f32; 2],
    /// World position of the map's top-left corner.
    pub at: [f32; 3],
    /// Tileset image path as the scene should name it; default: as the map file names it.
    pub tileset: Option<String>,
    /// Ticks per second that animation durations in milliseconds are turned into.
    pub ticks_per_second: f32,
}

/// One entity to create.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedEntity {
    pub name: String,
    pub components: Map<String, Value>,
}

/// What an import made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Imported {
    pub entities: Vec<ImportedEntity>,
    pub width: usize,
    pub height: usize,
    /// Tile layers read.
    pub layers: usize,
    pub objects: usize,
    /// Things read differently from the file.
    pub notes: Vec<String>,
}

struct TileInfo {
    solid: bool,
    one_way: bool,
    /// (tile id, milliseconds) per frame.
    frames: Vec<(u32, f64)>,
}

struct Group {
    parallax: (f64, f64),
    name: String,
    /// (draw layer, cells of gid) per layer.
    layers: Vec<(i32, Vec<u64>)>,
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn uint(v: &Value, key: &str) -> Option<usize> {
    v.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
}

/// Properties as a name to value map: the list form (`[{name, type, value}]`) or an object.
fn properties(v: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    match v.get("properties") {
        Some(Value::Array(list)) => {
            for p in list {
                if let (Some(n), Some(val)) = (p.get("name").and_then(Value::as_str), p.get("value")) {
                    out.insert(n.to_string(), val.clone());
                }
            }
        }
        Some(Value::Object(map)) => out.extend(map.iter().map(|(k, v)| (k.clone(), v.clone()))),
        _ => {}
    }
    out
}

fn flag(props: &BTreeMap<String, Value>, name: &str) -> bool {
    props.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// Symbols for tiles, in the order they are handed out.
fn symbol_pool() -> Vec<char> {
    let first = "#=+*%@&$";
    let mut pool: Vec<char> = first.chars().collect();
    pool.extend(('A'..='Z').chain('a'..='z').chain('0'..='9'));
    let rest: Vec<char> = (b'!'..=b'~')
        .map(char::from)
        .filter(|c| *c != '.' && !pool.contains(c))
        .collect();
    pool.extend(rest);
    pool
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Reads one map file's text. `o` places it.
pub fn tiled(text: &str, o: &Options) -> Result<Imported, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    let (width, height) = (
        uint(&root, "width").ok_or("the map has no `width`")?,
        uint(&root, "height").ok_or("the map has no `height`")?,
    );
    let (tw, th) = (
        num(&root, "tilewidth").ok_or("the map has no `tilewidth`")?,
        num(&root, "tileheight").ok_or("the map has no `tileheight`")?,
    );
    if width == 0 || height == 0 || tw <= 0.0 || th <= 0.0 {
        return Err("the map has no cells".into());
    }
    if root.get("infinite").and_then(Value::as_bool) == Some(true) {
        return Err("infinite maps are not read: in the editor use Map > Map Properties, untick Infinite and set a size".into());
    }
    if let Some(orientation) = root.get("orientation").and_then(Value::as_str)
        && orientation != "orthogonal"
    {
        return Err(format!(
            "only orthogonal maps are read, this one is {orientation}"
        ));
    }
    if width.saturating_mul(height) > crate::build::MAX_EDGE * 64 {
        return Err(format!("{width} x {height} cells is more than an import reads"));
    }
    let mut notes = Vec::new();
    // The one tileset.
    let sets = root
        .get("tilesets")
        .and_then(Value::as_array)
        .ok_or("the map has no `tilesets`")?;
    let [set] = sets.as_slice() else {
        return Err(format!(
            "the map has {} tilesets, one is read: pack the tiles into one image (Tiled: Embed Tileset, one image)",
            sets.len()
        ));
    };
    if set.get("source").is_some() && set.get("image").is_none() {
        return Err("the tileset is an external file: in the editor use Embed Tileset".into());
    }
    let image = set
        .get("image")
        .and_then(Value::as_str)
        .ok_or("the tileset has no single `image` (collection-of-images tilesets are not read)")?;
    if uint(set, "margin").unwrap_or(0) != 0 || uint(set, "spacing").unwrap_or(0) != 0 {
        return Err("the tileset has margin or spacing: set both to 0 or repack the image".into());
    }
    let first_gid = uint(set, "firstgid").unwrap_or(1) as u64;
    let (set_w, set_h) = (
        num(set, "tilewidth").unwrap_or(tw),
        num(set, "tileheight").unwrap_or(th),
    );
    let tile_count = uint(set, "tilecount");
    let mut infos: BTreeMap<u32, TileInfo> = BTreeMap::new();
    for t in set.get("tiles").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = uint(t, "id").and_then(|i| u32::try_from(i).ok()) else {
            continue;
        };
        let props = properties(t);
        let frames = t
            .get("animation")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| Some((uint(f, "tileid")? as u32, num(f, "duration")?)))
            .collect();
        infos.insert(
            id,
            TileInfo {
                solid: flag(&props, "solid") || flag(&props, "collides"),
                one_way: flag(&props, "one_way"),
                frames,
            },
        );
    }

    // Layers: tile layers grouped by parallax, objects collected.
    let mut groups: Vec<Group> = Vec::new();
    let mut objects: Vec<(String, &Value)> = Vec::new();
    let mut draw = 0;
    let mut layers_read = 0;
    for layer in root.get("layers").and_then(Value::as_array).into_iter().flatten() {
        let name = layer
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("layer")
            .to_string();
        if layer.get("visible").and_then(Value::as_bool) == Some(false) {
            notes.push(format!("layer `{name}` is hidden in the file and was left out"));
            continue;
        }
        if layer
            .get("offsetx")
            .is_some_and(|v| v.as_f64().unwrap_or(0.0) != 0.0)
            || layer
                .get("offsety")
                .is_some_and(|v| v.as_f64().unwrap_or(0.0) != 0.0)
        {
            notes.push(format!("layer `{name}` has an offset, which is ignored"));
        }
        match layer.get("type").and_then(Value::as_str) {
            Some("tilelayer") => {
                if uint(layer, "width").unwrap_or(width) != width
                    || uint(layer, "height").unwrap_or(height) != height
                {
                    return Err(format!("layer `{name}` is not as big as the map"));
                }
                let data = layer.get("data").and_then(Value::as_array).ok_or_else(|| {
                    format!(
                        "layer `{name}` keeps its tiles encoded: in the editor set Tile Layer Format to CSV"
                    )
                })?;
                if data.len() != width * height {
                    return Err(format!(
                        "layer `{name}` has {} cells, the map {}",
                        data.len(),
                        width * height
                    ));
                }
                let gids: Vec<u64> = data.iter().map(|v| v.as_u64().unwrap_or(0)).collect();
                let parallax = (
                    num(layer, "parallaxx").unwrap_or(1.0),
                    num(layer, "parallaxy").unwrap_or(1.0),
                );
                match groups.last_mut() {
                    Some(g) if g.parallax == parallax => g.layers.push((draw, gids)),
                    _ => groups.push(Group {
                        parallax,
                        name,
                        layers: vec![(draw, gids)],
                    }),
                }
                draw += 1;
                layers_read += 1;
            }
            Some("objectgroup") => objects.push((name, layer)),
            other => notes.push(format!(
                "layer `{name}` is a {} layer, which is not read",
                other.unwrap_or("unknown")
            )),
        }
    }
    if groups.is_empty() && objects.is_empty() {
        return Err("the map has no tile layers and no objects".into());
    }

    // Distinct tiles in use: (tile id, flip x, flip y), numbered in order.
    let mut used: BTreeSet<(u32, bool, bool)> = BTreeSet::new();
    let mut diagonal = 0usize;
    for g in &groups {
        for (_, gids) in &g.layers {
            for &raw in gids {
                if raw == 0 {
                    continue;
                }
                if raw & FLIP_DIAGONAL != 0 {
                    diagonal += 1;
                }
                let gid = raw & GID_MASK;
                let id = gid
                    .checked_sub(first_gid)
                    .and_then(|i| u32::try_from(i).ok())
                    .filter(|i| tile_count.is_none_or(|n| (*i as usize) < n))
                    .ok_or_else(|| format!("a cell names tile {gid}, which the tileset does not have"))?;
                used.insert((id, raw & FLIP_X != 0, raw & FLIP_Y != 0));
            }
        }
    }
    if diagonal > 0 {
        notes.push(format!(
            "{diagonal} cells are rotated by a diagonal flip, which is drawn unrotated"
        ));
    }
    if used.len() > MAX_TILES {
        return Err(format!(
            "the map uses {} different tiles (with flips); a map holds {MAX_TILES}: split it or flip fewer tiles",
            used.len()
        ));
    }
    let pool = symbol_pool();
    let symbols: BTreeMap<(u32, bool, bool), char> = used.iter().copied().zip(pool).collect();

    let tileset = o.tileset.clone().unwrap_or_else(|| image.to_string());
    let cell = o.cell;
    let mut entities = Vec::new();
    for (gi, g) in groups.iter().enumerate() {
        let mut here: BTreeSet<(u32, bool, bool)> = BTreeSet::new();
        let mut layers = Vec::new();
        for (draw, gids) in &g.layers {
            let mut rows = Vec::with_capacity(height);
            for y in 0..height {
                let mut row = String::with_capacity(width);
                for &raw in &gids[y * width..(y + 1) * width] {
                    if raw == 0 {
                        row.push('.');
                        continue;
                    }
                    let id = ((raw & GID_MASK) - first_gid) as u32;
                    let key = (id, raw & FLIP_X != 0, raw & FLIP_Y != 0);
                    here.insert(key);
                    row.push(symbols.get(&key).copied().unwrap_or('.'));
                }
                rows.push(Value::String(row));
            }
            layers.push(json!({ "rows": rows, "layer": draw }));
        }
        let mut palette = Vec::new();
        let mut animations = Vec::new();
        for key in &here {
            let Some(sym) = symbols.get(key) else { continue };
            let info = infos.get(&key.0);
            palette.push(json!({
                "symbol": sym.to_string(),
                "tile": key.0,
                "solid": info.is_some_and(|i| i.solid || i.one_way),
                "one_way": info.is_some_and(|i| i.one_way),
                "flip_x": key.1,
                "flip_y": key.2,
            }));
            if let Some(i) = info.filter(|i| i.frames.len() > 1) {
                animations.push(animation(sym, &i.frames, o.ticks_per_second, &mut notes)?);
            }
        }
        let mut c = Map::new();
        c.insert(
            "TileMap".into(),
            json!({
                "tileset": tileset,
                "tile_size": { "width": set_w as u32, "height": set_h as u32 },
                "cell_size": { "x": cell[0], "y": cell[1] },
                "depth": 0.0,
                "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 },
                "palette": palette,
                "layers": layers,
            }),
        );
        c.insert("Transform".into(), transform(o.at[0], o.at[1], o.at[2]));
        if g.parallax != (1.0, 1.0) {
            // The editor's 1 is "moves with the world"; the engine's 0 is the same.
            c.insert(
                "Parallax".into(),
                json!({ "factor": { "x": 1.0 - g.parallax.0, "y": 1.0 - g.parallax.1 } }),
            );
        }
        if !animations.is_empty() {
            c.insert(
                "TileRules".into(),
                json!({ "animations": animations, "edges": [] }),
            );
        }
        let name = if gi == 0 {
            o.name.clone()
        } else {
            format!("{} {}", o.name, g.name)
        };
        entities.push(ImportedEntity { name, components: c });
    }

    let mut count = 0;
    for (layer_name, layer) in objects {
        for ob in layer
            .get("objects")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            count += 1;
            if count > MAX_OBJECTS {
                return Err(format!("the map has more than {MAX_OBJECTS} objects"));
            }
            let (x, y) = (num(ob, "x").unwrap_or(0.0), num(ob, "y").unwrap_or(0.0));
            let (w, h) = (num(ob, "width").unwrap_or(0.0), num(ob, "height").unwrap_or(0.0));
            // A rectangle is placed by its middle; a point or a tile object by its corner.
            let tile_object = ob.get("gid").is_some();
            let (cx, cy) = if w > 0.0 && h > 0.0 && !tile_object {
                (x + w / 2.0, y + h / 2.0)
            } else {
                (x, y)
            };
            if num(ob, "rotation").is_some_and(|r| r != 0.0) {
                notes.push(format!(
                    "object {} is rotated; the rotation is not kept",
                    ob.get("id").unwrap_or(&Value::Null)
                ));
            }
            let at = [
                o.at[0] + (cx / tw) as f32 * cell[0],
                o.at[1] - (cy / th) as f32 * cell[1],
            ];
            let id = ob.get("id").and_then(Value::as_u64).unwrap_or(count as u64);
            let given = ob.get("name").and_then(Value::as_str).unwrap_or("");
            let name = if given.is_empty() {
                format!("{layer_name}-{id}")
            } else {
                given.to_string()
            };
            let class = ob
                .get("class")
                .or_else(|| ob.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let props = properties(ob);
            let mut c = Map::new();
            c.insert("Transform".into(), transform(at[0], at[1], o.at[2]));
            c.insert(
                "TileObject".into(),
                json!({
                    "class": class,
                    "layer": layer_name,
                    "size": { "x": (w / tw) as f32 * cell[0], "y": (h / th) as f32 * cell[1] },
                    "properties": serde_json::to_string(&props).unwrap_or_default(),
                }),
            );
            entities.push(ImportedEntity { name, components: c });
        }
    }
    Ok(Imported {
        entities,
        width,
        height,
        layers: layers_read,
        objects: count.min(MAX_OBJECTS),
        notes,
    })
}

fn transform(x: f32, y: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 },
    })
}

/// A `TileAnim` from frames in milliseconds: the frame length is the greatest common step,
/// longer frames repeat.
fn animation(sym: &char, frames: &[(u32, f64)], tps: f32, notes: &mut Vec<String>) -> Result<Value, String> {
    let ticks: Vec<u64> = frames
        .iter()
        .map(|(_, ms)| ((ms * f64::from(tps) / 1000.0).round() as u64).max(1))
        .collect();
    let step = ticks.iter().copied().fold(0, gcd).max(1);
    // Counted first: frame lengths far apart would make more steps than memory holds.
    let steps: u64 = ticks
        .iter()
        .map(|t| (t / step).max(1))
        .fold(0, u64::saturating_add);
    let mut tiles = Vec::new();
    for ((id, _), t) in frames.iter().zip(&ticks) {
        let room = crate::rules::MAX_FRAMES - tiles.len();
        let n = usize::try_from((t / step).max(1)).unwrap_or(usize::MAX).min(room);
        tiles.extend(std::iter::repeat_n(*id, n));
    }
    if steps > crate::rules::MAX_FRAMES as u64 {
        notes.push(format!(
            "the animation of tile `{sym}` has {steps} steps; it was cut to {}",
            crate::rules::MAX_FRAMES
        ));
    }
    Ok(json!({ "symbol": sym.to_string(), "tiles": tiles, "ticks": step }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        Options {
            name: "level".into(),
            cell: [1.0, 1.0],
            at: [0.0, 0.0, 0.0],
            tileset: Some("tiles.png".into()),
            ticks_per_second: 60.0,
        }
    }

    const MAP: &str = r#"{
      "width": 3, "height": 2, "tilewidth": 16, "tileheight": 16, "orientation": "orthogonal",
      "tilesets": [{ "firstgid": 1, "image": "tiles.png", "tilewidth": 16, "tileheight": 16, "tilecount": 8,
        "tiles": [
          { "id": 0, "properties": [{ "name": "solid", "type": "bool", "value": true }] },
          { "id": 3, "animation": [{ "tileid": 3, "duration": 100 }, { "tileid": 4, "duration": 200 }] }
        ] }],
      "layers": [
        { "type": "tilelayer", "name": "ground", "width": 3, "height": 2, "data": [1, 0, 2, 1, 1, 2147483649] },
        { "type": "tilelayer", "name": "far", "width": 3, "height": 2, "parallaxx": 0.5, "data": [4, 4, 4, 0, 0, 0] },
        { "type": "objectgroup", "name": "things", "objects": [
          { "id": 7, "name": "start", "type": "spawn", "x": 16, "y": 16, "width": 0, "height": 0,
            "properties": [{ "name": "hp", "type": "int", "value": 3 }] },
          { "id": 8, "name": "", "x": 0, "y": 0, "width": 32, "height": 16 } ] }
      ] }"#;

    /// Frame lengths far apart (1 ms and 10^15 ms) make no more steps than a tile animation
    /// keeps: the steps are counted, not pushed until memory ends.
    #[test]
    fn far_apart_frame_lengths_are_cut_before_they_are_made() {
        let mut notes = Vec::new();
        let v = animation(&'a', &[(1, 1.0), (2, 1.0e15)], 1000.0, &mut notes).unwrap();
        assert_eq!(v["tiles"].as_array().unwrap().len(), crate::rules::MAX_FRAMES);
        assert_eq!(notes.len(), 1, "{notes:?}");
    }

    #[test]
    fn a_map_becomes_entities() {
        let r = tiled(MAP, &options()).unwrap();
        assert_eq!((r.width, r.height, r.layers, r.objects), (3, 2, 2, 2));
        assert_eq!(r.entities.len(), 4);
        let ground = &r.entities[0];
        assert_eq!(ground.name, "level");
        let map = &ground.components["TileMap"];
        // Tile 0 (solid), tile 0 flipped x and tile 1: symbols follow tile order.
        let rows: Vec<&str> = map["layers"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect();
        assert_eq!(rows, ["#.+", "##="]);
        assert_eq!(map["palette"][0]["solid"], true);
        assert!(!ground.components.contains_key("Parallax"));
        let far = &r.entities[1];
        assert_eq!(far.name, "level far");
        assert_eq!(far.components["Parallax"]["factor"]["x"], 0.5);
        // 100 ms and 200 ms at 60 ticks a second: steps of 6 ticks, the second tile twice.
        let anim = &far.components["TileRules"]["animations"][0];
        assert_eq!(anim["ticks"], 6);
        assert_eq!(anim["tiles"], json!([3, 4, 4]));
    }

    #[test]
    fn objects_are_placed_in_world_units() {
        let r = tiled(MAP, &options()).unwrap();
        let start = &r.entities[2];
        assert_eq!(start.name, "start");
        assert_eq!(start.components["Transform"]["translation"]["x"], 1.0);
        assert_eq!(start.components["Transform"]["translation"]["y"], -1.0);
        assert_eq!(start.components["TileObject"]["class"], "spawn");
        let props: Value =
            serde_json::from_str(start.components["TileObject"]["properties"].as_str().unwrap()).unwrap();
        assert_eq!(props["hp"], 3);
        // A rectangle sits by its middle; an empty name becomes layer and id.
        let rect = &r.entities[3];
        assert_eq!(rect.name, "things-8");
        assert_eq!(rect.components["Transform"]["translation"]["x"], 1.0);
        assert_eq!(rect.components["Transform"]["translation"]["y"], -0.5);
    }

    #[test]
    fn what_cannot_be_read_says_how_to_fix_it() {
        let bad = |s: &str| tiled(s, &options()).unwrap_err();
        assert!(
            bad(r#"{"width":1,"height":1,"tilewidth":1,"tileheight":1,"infinite":true}"#)
                .contains("Infinite")
        );
        let encoded = MAP.replace(r#""data": [1, 0, 2, 1, 1, 2147483649]"#, r#""data": "AAAA""#);
        assert!(bad(&encoded).contains("CSV"));
        let two = MAP.replace(
            r#""tilesets": ["#,
            r#""tilesets": [{"firstgid":99,"image":"x.png"},"#,
        );
        assert!(bad(&two).contains("one is read"));
    }
}
