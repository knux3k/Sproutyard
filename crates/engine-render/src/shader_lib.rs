//! The shader snippet library and `// @include` (decision 0751).
//!
//! A game, post or sky shader names snippets in option lines (`// @include color`). Each named
//! snippet is pasted once, in the order first named (a snippet's own includes before it),
//! into a block that goes between the engine's code and the game's source. The game's own
//! lines therefore keep the numbers they had: "the game source starts at line N" stays true,
//! and an error that falls inside the block is told by snippet name and line.
//!
//! Where a name is looked up: a bare name (`color`) in [`LIBRARY`], the engine's own
//! snippets; `game:<name>` in `GameShaders` (a module's own snippets); a name ending in
//! `.wgsl` as a file relative to the scene. Library snippets keep every top-level name under
//! their own prefix (`color_luma`) and carry no bindings, so they cannot collide with each
//! other or with a game; the unit tests hold them to that.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// The engine's snippets: name and WGSL source. The table in `docs/ai/SHADERS.md`
/// ("Snippet library") lists the same names.
pub const LIBRARY: &[(&str, &str)] = &[
    ("color", include_str!("shaders/lib/color.wgsl")),
    ("dissolve", include_str!("shaders/lib/dissolve.wgsl")),
    ("gradient", include_str!("shaders/lib/gradient.wgsl")),
    ("matcap", include_str!("shaders/lib/matcap.wgsl")),
    ("noise", include_str!("shaders/lib/noise.wgsl")),
    ("outline", include_str!("shaders/lib/outline.wgsl")),
    ("rim", include_str!("shaders/lib/rim.wgsl")),
    ("sdf", include_str!("shaders/lib/sdf.wgsl")),
    ("toon", include_str!("shaders/lib/toon.wgsl")),
];

/// The source of a library snippet.
pub fn library(name: &str) -> Option<&'static str> {
    LIBRARY.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

/// Most snippets one shader may pull in (counting nested ones). A guard against a runaway
/// chain; real shaders use a handful.
const MAX_SNIPPETS: usize = 32;

/// One pasted snippet: where it sits in [`Included::block`].
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    /// First line of the snippet in the block, counted from 1.
    pub first: usize,
    pub lines: usize,
}

/// The snippets a source includes, ready to paste.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Included {
    /// Every snippet's text in order, each ending with a newline; empty without includes.
    pub block: String,
    pub parts: Vec<Part>,
}

/// The `game:` snippets a source reaches (through other `game:` snippets), each with the text
/// it had, `None` when it was missing. A cache keeps this beside a built shader and checks it
/// each frame with [`stamp_is_current`]: storing, changing or removing such a snippet must
/// rebuild every shader that includes it. Library snippets never change, and a `.wgsl` file
/// is read once, as game shader files are (a reload of the shader reads it again).
pub type Stamp = Vec<(String, Option<Arc<str>>)>;

/// The [`Stamp`] of `source` against the frame's `GameShaders`. Empty (no allocation) for a
/// source without `game:` includes, the common case.
pub fn stamp(source: &str, stored: &BTreeMap<String, Arc<str>>) -> Stamp {
    let mut out: Stamp = Vec::new();
    if !source.contains("// @include game:") {
        return out;
    }
    // A work list instead of recursion: each name is visited once, so a loop ends here and is
    // reported by `resolve`.
    let mut todo: Vec<&str> = vec![source];
    while let Some(text) = todo.pop() {
        for name in text.lines().filter_map(include_name) {
            let Some(game) = name.strip_prefix("game:") else {
                continue;
            };
            if out.iter().any(|(n, _)| n == game) {
                continue;
            }
            let now = stored.get(game);
            if let Some(src) = now {
                todo.push(src.as_ref());
            }
            // A reference count, not a text copy: the stamp must outlive this frame's map.
            out.push((game.to_string(), now.cloned()));
        }
    }
    out
}

/// True while every `game:` snippet in `stamp` is as it was.
pub fn stamp_is_current(stamp: &Stamp, stored: &BTreeMap<String, Arc<str>>) -> bool {
    stamp.iter().all(|(name, old)| match (old, stored.get(name)) {
        (None, None) => true,
        (Some(old), Some(now)) => Arc::ptr_eq(old, now) || **old == **now,
        _ => false,
    })
}

/// The name on a `// @include <name>` line, `None` for any other line. Shared with
/// `ShaderOptions::parse`, which skips these lines.
pub fn include_name(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("// @include")?;
    // `// @includes` is not an include line; a bare `// @include` names nothing (an error
    // below).
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest.trim())
}

/// The `.wgsl` files `source` includes directly, so a change to one reloads the shader.
pub fn files(source: &str) -> impl Iterator<Item = &str> {
    source
        .lines()
        .filter_map(include_name)
        .filter(|n| n.ends_with(".wgsl"))
}

/// Resolves the `// @include` lines of `source` (and of the snippets it names). `stored` is
/// the frame's `GameShaders`; `base_dir` is the scene's folder, for `.wgsl` files.
pub fn resolve(
    source: &str,
    stored: &BTreeMap<String, Arc<str>>,
    base_dir: &Path,
) -> Result<Included, String> {
    let mut out = Included::default();
    // Fast path: most shaders include nothing, and this runs on every compile.
    if !source.contains("// @include") {
        return Ok(out);
    }
    // The chain of snippets being expanded, to name a loop.
    let mut chain: Vec<String> = Vec::new();
    add_includes(source, None, stored, base_dir, &mut chain, &mut out)?;
    Ok(out)
}

/// Pastes every snippet `text` names (each once, its own includes first). `within` is the
/// snippet `text` belongs to, `None` for the game's source.
fn add_includes(
    text: &str,
    within: Option<&str>,
    stored: &BTreeMap<String, Arc<str>>,
    base_dir: &Path,
    chain: &mut Vec<String>,
    out: &mut Included,
) -> Result<(), String> {
    for (n, line) in text.lines().enumerate() {
        let Some(name) = include_name(line) else {
            if within.is_some() && line.trim().starts_with("// @") {
                return Err(format!(
                    "snippet `{}` line {}: a snippet takes only `// @include` lines; options belong to the shader that includes it",
                    within.unwrap_or_default(),
                    n + 1
                ));
            }
            continue;
        };
        let place = match within {
            Some(s) => format!("snippet `{s}` line {}", n + 1),
            None => format!("line {}", n + 1),
        };
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Err(format!(
                "{place}: `// @include` takes one name: a library snippet, game:<name> or a .wgsl file"
            ));
        }
        if out.parts.iter().any(|p| p.name == name) {
            continue;
        }
        if chain.iter().any(|c| c == name) {
            return Err(format!(
                "{place}: `// @include {name}` makes a loop ({} -> {name})",
                chain.join(" -> ")
            ));
        }
        if out.parts.len() >= MAX_SNIPPETS {
            return Err(format!(
                "{place}: more than {MAX_SNIPPETS} snippets in one shader"
            ));
        }
        // An owned copy of the stored text is not needed: the Arc is shared, and the library
        // text is static. Only a file is read into a new String.
        let text: Arc<str> = if let Some(game) = name.strip_prefix("game:") {
            let src = stored.get(game).ok_or_else(|| {
                format!("{place}: no snippet `{name}` (store it with GameShaders::set under `{game}`)")
            })?;
            Arc::clone(src)
        } else if name.ends_with(".wgsl") {
            let path = base_dir.join(name);
            engine_host::files::read_to_string(&path)
                .map(Arc::from)
                .map_err(|e| format!("{place}: cannot read snippet {}: {e}", path.display()))?
        } else {
            library(name).map(Arc::from).ok_or_else(|| {
                let names: Vec<&str> = LIBRARY.iter().map(|(n, _)| *n).collect();
                format!(
                    "{place}: no library snippet `{name}` (the library has {}; a game's own: game:<name> or a .wgsl file)",
                    names.join(", ")
                )
            })?
        };
        chain.push(name.to_string());
        add_includes(&text, Some(name), stored, base_dir, chain, out)?;
        chain.pop();
        let first = out.block.lines().count() + 1;
        let lines = text.lines().count();
        out.block.push_str(&text);
        if !text.ends_with('\n') {
            out.block.push('\n');
        }
        out.parts.push(Part {
            name: name.to_string(),
            first,
            lines,
        });
    }
    Ok(())
}

impl Included {
    /// Adds to a compile error which snippet its line falls in. `block_line` is the line of
    /// the composed shader where the block starts.
    pub fn explain(&self, err: &str, block_line: usize) -> String {
        let Some(at) = error_line(err) else {
            return err.to_string();
        };
        for p in &self.parts {
            let start = block_line + p.first - 1;
            if at >= start && at < start + p.lines {
                return format!(
                    "{err} (line {at} is line {} of snippet `{}`)",
                    at - start + 1,
                    p.name
                );
            }
        }
        err.to_string()
    }
}

/// The line a compile error points at. The report quotes numbered source lines (`1752 │
/// ...`) and marks the fault with `^` under one of them: that line, else the first
/// `┌─ <label>:LINE:COLUMN` position.
fn error_line(err: &str) -> Option<usize> {
    let mut last_numbered = None;
    for line in err.lines() {
        let t = line.trim_start();
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && t[digits..].trim_start().starts_with('│') {
            last_numbered = t[..digits].parse().ok();
        } else if t.starts_with('│') && t.contains('^') && last_numbered.is_some() {
            return last_numbered;
        }
    }
    let at = err.find("┌─ ")?;
    let head = err[at..].lines().next()?;
    let mut parts = head.rsplit(':');
    let _column = parts.next()?;
    parts.next()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> BTreeMap<String, Arc<str>> {
        BTreeMap::new()
    }

    /// Every top-level declaration name of a snippet (fn, const, struct, alias, override).
    fn top_level_names(src: &str) -> Vec<String> {
        let mut names = Vec::new();
        let mut depth = 0i32;
        for line in src.lines() {
            let code = line.split("//").next().unwrap_or("");
            if depth == 0 {
                let t = code.trim_start();
                for kw in ["fn ", "const ", "struct ", "alias ", "override ", "var", "@group"] {
                    if let Some(rest) = t.strip_prefix(kw) {
                        let name: String = rest
                            .trim_start_matches(['<', '>'])
                            .trim_start()
                            .chars()
                            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                            .collect();
                        names.push(format!("{kw}{name}"));
                    }
                }
            }
            depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        }
        names
    }

    #[test]
    fn library_snippets_keep_the_rules() {
        let doc =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ai/SHADERS.md"))
                .unwrap();
        for (name, src) in LIBRARY {
            let mut lines = src.lines();
            assert_eq!(
                lines.next(),
                Some(format!("// snippet: {name}").as_str()),
                "{name}: first line"
            );
            assert!(
                lines.next().unwrap().starts_with("// cost: "),
                "{name}: cost line"
            );
            assert!(lines.next().unwrap().starts_with("// use: "), "{name}: use line");
            assert!(
                name.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'),
                "{name}: names are lower case"
            );
            for decl in top_level_names(src) {
                assert!(
                    !decl.starts_with("var") && !decl.starts_with("@group"),
                    "{name}: no bindings or module variables in a snippet ({decl})"
                );
                let ident = decl.split(' ').nth(1).unwrap_or("");
                assert!(
                    ident.starts_with(&format!("{name}_")),
                    "{name}: `{ident}` must start with `{name}_`"
                );
            }
            assert!(
                doc.contains(&format!("| `{name}` |")),
                "{name}: list it in the Snippet library table of docs/ai/SHADERS.md"
            );
            assert!(src.len() < 8 * 1024, "{name}: keep a snippet short (token focus)");
        }
    }

    /// Parses and validates composed WGSL on the CPU (naga, as wgpu does), no GPU needed.
    fn validate(wgsl: &str) {
        use wgpu::naga;
        let module =
            naga::front::wgsl::parse_str(wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(wgsl)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(wgsl)));
    }

    fn surface_with(includes: &[&str]) -> String {
        let mut src = String::new();
        for name in includes {
            src.push_str(&format!("// @include {name}\n"));
        }
        src.push_str("fn surface(s: ptr<function, Surface>, i: SurfaceIn) {}\n");
        let o = engine_core::shader::ShaderOptions::parse(&src).unwrap();
        let inc = resolve(&src, &none(), Path::new(".")).unwrap();
        crate::renderer::game_shader::compose(&src, &inc.block, &o)
            .unwrap()
            .0
    }

    #[test]
    fn every_snippet_compiles_in_a_surface_shader() {
        for (name, _) in LIBRARY {
            validate(&surface_with(&[name]));
        }
        let all: Vec<&str> = LIBRARY.iter().map(|(n, _)| *n).collect();
        validate(&surface_with(&all));
        // Post shaders take includes the same way (snippets that read lights do not fit there).
        let post =
            "// @include color\nfn post(i: PostIn) -> vec3<f32> { return vec3<f32>(color_luma(i.color)); }\n";
        let inc = resolve(post, &none(), Path::new(".")).unwrap();
        let (wgsl, line, block) = crate::effects::compose_shader(post, &inc.block, false);
        assert_eq!(line, block + inc.block.lines().count());
        validate(&wgsl);
    }

    #[test]
    fn a_shader_without_includes_composes_as_before() {
        let src = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {}";
        let o = engine_core::shader::ShaderOptions::parse(src).unwrap();
        let (with, line, block) = crate::renderer::game_shader::compose(src, "", &o).unwrap();
        assert_eq!(line, block, "nothing between the engine's code and the game's");
        assert!(with.ends_with(&format!("{src}\n")));
    }

    #[test]
    fn no_include_means_nothing_pasted() {
        let inc = resolve("fn surface() {}\n// @blend alpha", &none(), Path::new(".")).unwrap();
        assert_eq!(inc, Included::default());
    }

    #[test]
    fn each_snippet_once_and_its_includes_first() {
        let mut stored = none();
        stored.insert(
            "a".into(),
            Arc::from("// @include game:b\n// @include color\nfn a_x() {}"),
        );
        stored.insert("b".into(), Arc::from("fn b_y() {}\n"));
        let src = "// @include game:a\n// @include color\n// @include game:b\nfn surface() {}";
        let inc = resolve(src, &stored, Path::new(".")).unwrap();
        let names: Vec<&str> = inc.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["game:b", "color", "game:a"]);
        assert_eq!(inc.block.matches("fn color_luma").count(), 1);
        assert_eq!(inc.parts[0].first, 1);
        assert_eq!(inc.parts[1].first, 2);
        assert_eq!(inc.parts[2].first, 2 + library("color").unwrap().lines().count());
        let st = stamp(src, &stored);
        assert_eq!(st.len(), 2);
        assert!(stamp_is_current(&st, &stored));
        stored.insert("b".into(), Arc::from("fn b_y() { }\n"));
        assert!(
            !stamp_is_current(&st, &stored),
            "a changed game snippet is noticed"
        );
        let missing = stamp("// @include game:later", &stored);
        assert!(stamp_is_current(&missing, &stored));
        stored.insert("later".into(), Arc::from(""));
        assert!(
            !stamp_is_current(&missing, &stored),
            "a snippet stored later is noticed"
        );
        assert!(stamp("// @include color", &stored).is_empty());
    }

    #[test]
    fn mistakes_are_named() {
        let mut stored = none();
        stored.insert("a".into(), Arc::from("// @include game:b\n"));
        stored.insert("b".into(), Arc::from("// @include game:a\n"));
        stored.insert("opt".into(), Arc::from("// @blend alpha\n"));
        let err = |s: &str| resolve(s, &stored, Path::new(".")).unwrap_err();
        let looped = err("// @include game:a");
        assert!(
            looped.contains("makes a loop (game:a -> game:b -> game:a)"),
            "{looped}"
        );
        assert!(err("// @include nope").contains("no library snippet `nope`"));
        assert!(err("// @include nope").contains("color"), "lists what there is");
        assert!(err("// @include game:zz").contains("GameShaders::set"));
        assert!(err("// @include").contains("takes one name"));
        assert!(err("// @include game:opt").contains("options belong"));
        assert!(err("// @include missing.wgsl").contains("cannot read snippet"));
        assert_eq!(include_name("// @includes x"), None);
    }

    #[test]
    fn errors_name_the_snippet_and_its_line() {
        let inc = resolve("// @include color", &none(), Path::new(".")).unwrap();
        let msg = inc.explain("error: bad\n   ┌─ wgsl:103:5\n", 100);
        assert!(msg.ends_with("(line 103 is line 4 of snippet `color`)"), "{msg}");
        // The marked line wins over the span's first line.
        let report = "  ┌─ game shader:101:1\n   │\n101 │ ╭ fn x() {\n102 │ │   return true;\n    │ │          ^^^^ here\n103 │ │ }\n";
        assert_eq!(error_line(report), Some(102));
        let past = 100 + inc.parts[0].lines;
        let msg = inc.explain(&format!("┌─ wgsl:{past}:1"), 100);
        assert!(
            !msg.contains("snippet"),
            "a line after the block is the game's: {msg}"
        );
    }
}
