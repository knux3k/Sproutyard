//! Materials with a game's own shader code (decision 0181).
//!
//! A game shader is a short piece of WGSL with a `surface` function (and optionally a
//! `vertex` function) that the engine splices into its PBR shader, so the result still goes
//! through the engine's lights, shadows, environment, fog, tone mapping and bloom. The
//! contract (types, bindings, options) is in `docs/ai/SHADERS.md`.
//!
//! Where the code comes from: [`ShaderMaterial::shader`] is either a name a module stored in
//! [`GameShaders`] (code shipped inside the game binary) or a `.wgsl` file relative to the
//! scene file.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Most numbers a [`ShaderMaterial`] passes to its shader (`game.params`, 4 vec4s).
pub const MAX_SHADER_PARAMS: usize = 16;
/// Most images a [`ShaderMaterial`] binds (`tex0` to `tex3` in the shader).
pub const MAX_SHADER_TEXTURES: usize = 4;

/// Draws the entity's `Model` with a game shader. `Material` (if present) still sets the
/// base color, metallic and roughness the shader starts from.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct ShaderMaterial {
    /// A name stored in `GameShaders`, or a `.wgsl` file relative to the scene file.
    pub shader: String,
    /// Up to 16 numbers, read in the shader as `game.params[i / 4][i % 4]`; missing
    /// ones are zero.
    pub params: Vec<f32>,
    /// Up to 4 images (PNG paths relative to the scene file, or `builtin:` images), bound as
    /// `tex0` to `tex3`; missing ones are white.
    pub textures: Vec<String>,
}

/// Draws the entity's `Model` through a material map (AST-20, decision 0795): a
/// `.materials.json` file, relative to the scene file, that says by material name which
/// material or game shader each part draws with. Parts that share an entry draw as one call.
/// Presentation only: no system reads it, so a map's contents change no state hash. With a
/// `ShaderMaterial` too, the `ShaderMaterial` draws every part.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct MaterialMap {
    /// The map file, relative to the scene file (`maps/town.materials.json`).
    pub map: String,
}

/// Where a model asset string carries its map (`shed.step?map=town.materials.json`);
/// `engine_assets::material_map::MARK` spells the same.
pub const MAP_MARK: &str = "?map=";

/// Refuses a map that is not a `.materials.json` file.
pub fn check_material_map(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(m) = value.downcast_mut::<MaterialMap>() else {
        return Err("a value of another type was given for `MaterialMap`".to_string());
    };
    if !m.map.ends_with(".materials.json") || m.map.contains(MAP_MARK) {
        return Err(format!(
            "map is `{}`; name a `.materials.json` file relative to the scene file",
            m.map
        ));
    }
    Ok(())
}

/// Shader sources stored by game code under names (decision 0181). Render data: not in
/// scenes or the state hash. Changing a source rebuilds its pipelines on the next frame.
#[derive(Resource, Debug, Clone, Default)]
pub struct GameShaders {
    map: Arc<BTreeMap<String, Arc<str>>>,
}

impl GameShaders {
    /// Stores WGSL `source` under `name` (replacing an earlier one).
    pub fn set(&mut self, name: &str, source: &str) {
        Arc::make_mut(&mut self.map).insert(name.to_string(), Arc::from(source));
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.map.contains_key(name) && Arc::make_mut(&mut self.map).remove(name).is_some()
    }

    pub fn get(&self, name: &str) -> Option<&Arc<str>> {
        self.map.get(name)
    }

    /// A cheap copy of every source for one frame.
    pub fn snapshot(&self) -> Arc<BTreeMap<String, Arc<str>>> {
        Arc::clone(&self.map)
    }

    /// Convenience for modules: stores into the world's resource, creating it.
    pub fn set_in(world: &mut World, name: &str, source: &str) {
        world
            .get_resource_or_insert_with(GameShaders::default)
            .set(name, source);
    }
}

/// How many four-number values [`GameShaderFrame`] holds (`game_frame.values` in WGSL).
pub const MAX_FRAME_VALUES: usize = 64;

/// Values a game sets once per frame that every game shader reads, in its `vertex` and
/// `surface` functions alike, as `game_frame.values[i]` (decision 0706): the time of day, a
/// planet's centre, a lamp the camera carries. Render data: not in scenes or the state hash.
/// Missing, every value is zero. 64 values (1 KiB) leave room for a short list, such as up to
/// 32 points a shader loops over (decision 0709).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct GameShaderFrame {
    pub values: [[f32; 4]; MAX_FRAME_VALUES],
}

impl Default for GameShaderFrame {
    fn default() -> Self {
        Self {
            values: [[0.0; 4]; MAX_FRAME_VALUES],
        }
    }
}

/// How a shader's result is combined with what is behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ShaderBlend {
    /// Writes depth and replaces the color (the default).
    #[default]
    Opaque,
    /// Mixed by `base_color.a`, drawn after opaque models without writing depth.
    Alpha,
    /// Added to what is behind (glows, holograms), drawn after opaque models.
    Additive,
}

/// Options a shader source declares in comment lines starting with `// @`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShaderOptions {
    /// `// @blend alpha` or `// @blend additive`.
    pub blend: ShaderBlend,
    /// `// @double_sided`: draw back faces too (leaves, water seen from below).
    pub double_sided: bool,
    /// `// @no_shadows`: does not cast shadows. Blended shaders never cast.
    pub no_shadows: bool,
    /// `// @cull front`: draw only back faces (decision 0711): inverted-hull outlines, where
    /// the model's own front hides the hull's inside. Not with `double_sided`.
    pub cull_front: bool,
    /// `// @no_fog`: distance fog leaves it alone (sky domes and far backdrops that paint
    /// their own horizon, decision 0182).
    pub no_fog: bool,
    /// `// @backdrop`: an opaque backdrop (a sky dome, far scenery) whose draws come after
    /// every other opaque draw, so the depth test drops its hidden pixels before the shader
    /// runs (decision 0714). The picture is the same; only the cost changes.
    pub backdrop: bool,
    /// `// @cut_shadows` (REN-15, decision 0596): an opaque shader whose shadow is cut where
    /// its `surface` function discards or its alpha falls under the material's cutoff, so a
    /// leaf casts a leaf-shaped shadow. Costs a fragment stage in shadow maps.
    pub cut_shadows: bool,
    /// `// @sorted` (decision 0596): a blended shader whose draws are sorted back to front by
    /// distance from the view, one copy at a time, together with the standard see-through
    /// draws. Without it they follow those in group order (one draw per group, cheaper).
    pub sorted: bool,
    /// `// @scene_depth`: a blended shader that reads the depth of the opaque scene behind
    /// it through `scene_gap(i.world_pos)` (meters along the eye ray from the surface to
    /// what is behind it), to fade where it meets the ground. A frame that draws one keeps a
    /// depth copy of its opaque half, as soft particles do; one without costs nothing more.
    /// The depth takes the place of `tex3`, so such a shader has three texture slots.
    pub scene_depth: bool,
    /// `// @still` (decision 0955): the `vertex` function moves nothing (it works out colours,
    /// normals, uvs). The model keeps its place in depth passes, contact shade among them, and
    /// casts its shadow through the standard pipeline. The renderer holds the shader to it: a
    /// position the function writes is put back.
    pub still: bool,
    /// `// @own_material` (decision 0994): `surface` makes the material itself. It starts from
    /// the instance's numbers (color, metallic, roughness, light given off); none of the
    /// material's images are read and its alpha cutoff cuts nothing, so an opaque shader that
    /// does not `discard` settles its depth before it runs.
    pub own_material: bool,
    /// `// @texture texN data` (decision 0596): slot N is read as numbers with `textureLoad`
    /// (any image, 32-bit floats included); `game_samp` may not sample it.
    pub data: [bool; MAX_SHADER_TEXTURES],
    /// `// @texture texN layers` (decision 0596): slot N is a `texture_2d_array<f32>`.
    pub layers: [bool; MAX_SHADER_TEXTURES],
    /// The source has a `vertex` function (found by name).
    pub has_vertex: bool,
    /// The source has a `surface` function.
    pub has_surface: bool,
}

impl ShaderOptions {
    /// Reads the options from `source`. Unknown `// @` words are errors, so a typo does not
    /// silently change nothing.
    pub fn parse(source: &str) -> Result<Self, String> {
        let mut o = ShaderOptions::default();
        for (n, line) in source.lines().enumerate() {
            let Some(rest) = line.trim().strip_prefix("// @") else {
                continue;
            };
            let mut words = rest.split_whitespace();
            match (words.next(), words.next()) {
                (Some("blend"), Some("opaque")) => o.blend = ShaderBlend::Opaque,
                (Some("blend"), Some("alpha")) => o.blend = ShaderBlend::Alpha,
                (Some("blend"), Some("additive")) => o.blend = ShaderBlend::Additive,
                (Some("double_sided"), None) => o.double_sided = true,
                (Some("no_shadows"), None) => o.no_shadows = true,
                (Some("no_fog"), None) => o.no_fog = true,
                (Some("backdrop"), None) => o.backdrop = true,
                (Some("cull"), Some("front")) => o.cull_front = true,
                (Some("cull"), Some("back")) => o.cull_front = false,
                (Some("cut_shadows"), None) => o.cut_shadows = true,
                (Some("sorted"), None) => o.sorted = true,
                (Some("scene_depth"), None) => o.scene_depth = true,
                (Some("still"), None) => o.still = true,
                (Some("own_material"), None) => o.own_material = true,
                // Snippets (decision 0751): the renderer pastes them; nothing to set here.
                (Some("include"), _) => continue,
                (Some("texture"), Some(slot)) => {
                    let k = ["tex0", "tex1", "tex2", "tex3"]
                        .iter()
                        .position(|t| *t == slot)
                        .ok_or_else(|| {
                            format!("line {}: `// @texture {slot}`: the slots are tex0 to tex3", n + 1)
                        })?;
                    let mut any = false;
                    for word in words.by_ref() {
                        match word {
                            "data" => o.data[k] = true,
                            "layers" => o.layers[k] = true,
                            _ => {
                                return Err(format!(
                                    "line {}: `// @texture {slot} {word}`: use data, layers or both",
                                    n + 1
                                ));
                            }
                        }
                        any = true;
                    }
                    if !any {
                        return Err(format!(
                            "line {}: `// @texture {slot}` needs data, layers or both",
                            n + 1
                        ));
                    }
                    continue;
                }
                _ => {
                    return Err(format!(
                        "line {}: unknown option `// @{rest}` (use blend opaque|alpha|additive, double_sided, cull front|back, no_shadows, no_fog, backdrop, cut_shadows, sorted, scene_depth, still, own_material, texture texN data|layers, include <snippet>)",
                        n + 1
                    ));
                }
            }
        }
        if o.cut_shadows && !o.casts_shadows() {
            return Err("`// @cut_shadows` needs an opaque shader that casts shadows".into());
        }
        if o.sorted && o.blend == ShaderBlend::Opaque {
            return Err(
                "`// @sorted` sorts blended draws: add `// @blend alpha` or `// @blend additive`".into(),
            );
        }
        if o.scene_depth && o.blend == ShaderBlend::Opaque {
            return Err(
                "`// @scene_depth` reads the opaque scene behind a blended draw: add `// @blend alpha` or `// @blend additive`".into(),
            );
        }
        if o.scene_depth && (o.data[3] || o.layers[3]) {
            return Err("`// @scene_depth` takes the place of tex3: use tex0 to tex2".into());
        }
        if o.cull_front && o.double_sided {
            return Err(
                "`// @cull front` and `// @double_sided` together draw nothing useful: pick one".into(),
            );
        }
        o.has_vertex = has_fn(source, "vertex");
        o.has_surface = has_fn(source, "surface");
        if o.still && !o.has_vertex {
            return Err(
                "`// @still` says that `fn vertex` moves nothing, and this shader has none: leave the line out"
                    .into(),
            );
        }
        if o.own_material && !o.has_surface {
            return Err(
                "`// @own_material` says that `fn surface` makes the material, and this shader has none: leave the line out"
                    .into(),
            );
        }
        if !o.has_surface && !o.has_vertex {
            return Err("a game shader needs `fn surface(s: ptr<function, Surface>, i: SurfaceIn)` or `fn vertex(v: ptr<function, Vertex>)`".into());
        }
        Ok(o)
    }

    /// How many texture slots the shader has: `MAX_SHADER_TEXTURES`, one fewer with
    /// `scene_depth` (the depth takes the last slot's place).
    pub fn texture_slots(&self) -> usize {
        MAX_SHADER_TEXTURES - usize::from(self.scene_depth)
    }

    /// Whether the shader draws into shadow maps.
    pub fn casts_shadows(&self) -> bool {
        self.blend == ShaderBlend::Opaque && !self.no_shadows
    }

    /// Whether the `vertex` function may move the model: it has one, and it is not `still`.
    pub fn moves_vertices(&self) -> bool {
        self.has_vertex && !self.still
    }

    /// The texture slots' kinds as bits: slot k's `data` is bit k, its `layers` bit k + 4.
    /// Zero for a shader that declares none (the layout every shader had before 0596).
    pub fn slot_bits(&self) -> u8 {
        let mut bits = 0;
        for k in 0..MAX_SHADER_TEXTURES {
            bits |= u8::from(self.data[k]) << k;
            bits |= u8::from(self.layers[k]) << (k + 4);
        }
        bits
    }
}

/// `fn <name>(` appears in `source` outside comments.
pub fn has_fn(source: &str, name: &str) -> bool {
    source.lines().any(|line| {
        let code = line.split("//").next().unwrap_or("");
        let mut rest = code;
        while let Some(at) = rest.find("fn ") {
            let after = rest[at + 3..].trim_start();
            if let Some(tail) = after.strip_prefix(name)
                && tail.trim_start().starts_with('(')
                && (at == 0 || !rest.as_bytes()[at - 1].is_ascii_alphanumeric())
            {
                return true;
            }
            rest = &rest[at + 3..];
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_come_from_comment_lines() {
        let src =
            "// @blend additive\n// @double_sided\nfn surface(s: ptr<function, Surface>, i: SurfaceIn) {}\n";
        let o = ShaderOptions::parse(src).unwrap();
        assert_eq!(o.blend, ShaderBlend::Additive);
        assert!(o.double_sided && !o.has_vertex && !o.casts_shadows());
        assert!(ShaderOptions::parse("// @blend glass\nfn surface() {}").is_err());
        assert!(ShaderOptions::parse("fn other() {}").is_err());
        let v = ShaderOptions::parse("fn vertex (v: ptr<function, Vertex>) {}").unwrap();
        assert!(v.has_vertex && v.casts_shadows() && !v.no_fog);
        let f = ShaderOptions::parse("// @no_fog\nfn surface() {}").unwrap();
        assert!(f.no_fog && f.casts_shadows() && !f.backdrop);
        // Snippet lines (decision 0751) set no option; the renderer pastes the snippet.
        let inc = ShaderOptions::parse("// @include color\nfn surface() {}").unwrap();
        assert_eq!(inc, ShaderOptions::parse("fn surface() {}").unwrap());
        let b = ShaderOptions::parse("// @backdrop\n// @no_fog\nfn surface() {}").unwrap();
        assert!(b.backdrop && b.no_fog);
        assert!(!has_fn("// fn surface(\nfn my_surface() {}", "surface"));
        let c = ShaderOptions::parse("// @cull front\nfn vertex() {}").unwrap();
        assert!(c.cull_front && !c.double_sided);
        assert!(ShaderOptions::parse("// @cull front\n// @double_sided\nfn vertex() {}").is_err());
        assert!(ShaderOptions::parse("// @cull sideways\nfn vertex() {}").is_err());
        // A `vertex` that moves nothing (decision 0955).
        let still = ShaderOptions::parse("// @still\nfn vertex() {}").unwrap();
        assert!(still.has_vertex && still.still && !still.moves_vertices());
        assert!(v.moves_vertices() && !f.moves_vertices());
        assert!(ShaderOptions::parse("// @still\nfn surface() {}").is_err());
        assert!(ShaderOptions::parse("// @still life\nfn vertex() {}").is_err());
        let own = ShaderOptions::parse("// @own_material\nfn surface() {}").unwrap();
        assert!(own.own_material);
        assert!(ShaderOptions::parse("// @own_material\nfn vertex() {}").is_err());
        // REN-15 (decision 0596).
        let t = ShaderOptions::parse(
            "// @cut_shadows\n// @texture tex1 data\n// @texture tex3 data layers\nfn surface() {}",
        )
        .unwrap();
        assert!(t.cut_shadows && t.data[1] && t.data[3] && t.layers[3] && !t.layers[1]);
        assert_eq!(t.slot_bits(), 0b1000_1010);
        assert_eq!(ShaderOptions::default().slot_bits(), 0);
        assert!(ShaderOptions::parse("// @texture tex4 data\nfn surface() {}").is_err());
        assert!(ShaderOptions::parse("// @texture tex0\nfn surface() {}").is_err());
        assert!(ShaderOptions::parse("// @texture tex0 floats\nfn surface() {}").is_err());
        assert!(ShaderOptions::parse("// @cut_shadows\n// @no_shadows\nfn surface() {}").is_err());
        assert!(ShaderOptions::parse("// @sorted\nfn surface() {}").is_err());
        // A blended shader may read the scene's depth; an opaque one draws before the copy.
        let d = ShaderOptions::parse("// @blend alpha\n// @scene_depth\nfn surface() {}").unwrap();
        assert!(d.scene_depth && !d.sorted);
        assert!(ShaderOptions::parse("// @scene_depth\nfn surface() {}").is_err());
        assert_eq!((d.texture_slots(), t.texture_slots()), (3, 4));
        assert!(
            ShaderOptions::parse("// @blend alpha\n// @scene_depth\n// @texture tex3 data\nfn surface() {}")
                .is_err()
        );
        assert!(
            ShaderOptions::parse("// @sorted\n// @blend alpha\nfn surface() {}")
                .unwrap()
                .sorted
        );
    }

    #[test]
    fn sources_are_stored_by_name() {
        let mut s = GameShaders::default();
        s.set("water", "fn surface() {}");
        let snap = s.snapshot();
        s.set("water", "fn surface() { }");
        assert_eq!(&*snap["water"], "fn surface() {}");
        assert!(s.remove("water") && !s.remove("water"));
    }
}
