//! TypeScript to JavaScript by removing types (oxc). Nothing is type-checked here: an agent
//! that wants checking runs `tsc --noEmit` against the generated `sproutyard.d.ts`.
//!
//! One rewrite on top of type removal: `a ** b` becomes `Math.pow(a, b)`, so it uses the
//! engine's deterministic `Math.pow` instead of the C library's `pow`.
//!
//! [`strip_module`] also reports what the script loader needs (decision 0361): the files a
//! module imports, any `import()` call, top-level `let` and `var` (module state a save does not
//! keep), and a line table from the JavaScript back to the TypeScript, so errors name the
//! line the author wrote.

use oxc::allocator::Allocator;
use oxc::ast::ast::{
    Declaration, ImportExpression, Program, Statement, StringLiteral, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc::ast_visit::Visit;
use oxc::codegen::{Codegen, CodegenOptions};
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::SourceType;
use oxc::transformer::{TransformOptions, Transformer};
use std::path::Path;

/// A syntax error: message and 1-based line and column, where known.
#[derive(Debug, Clone, PartialEq)]
pub struct StripError {
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

pub(crate) fn position(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset.min(source.len())];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

fn first_error(source: &str, diags: &[OxcDiagnostic]) -> StripError {
    let d = &diags[0];
    let pos = d.labels.first().map(|l| position(source, l.offset() as usize));
    StripError {
        message: d.message.to_string(),
        line: pos.map(|p| p.0),
        column: pos.map(|p| p.1),
    }
}

/// One static `import` or `export ... from` left after type removal.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Import {
    /// The text between the quotes, as written.
    pub specifier: String,
    /// 1-based position of the specifier in the TypeScript file.
    pub line: usize,
    pub column: usize,
}

/// A stripped module and what the loader needs to know about it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stripped {
    pub js: String,
    /// Static imports and re-exports, in source order. Imports used only as types are gone.
    pub imports: Vec<Import>,
    /// 1-based line and column of the first `import()` call, if any.
    pub dynamic_import: Option<(usize, usize)>,
    /// Names and 1-based lines of top-level `let` and `var` declarations.
    pub module_state: Vec<(String, usize)>,
    /// Line table: `[js line, js column, ts line, ts column]`, all 0-based, sorted by
    /// JavaScript position. Read with [`source_position`].
    pub lines: Vec<[u32; 4]>,
}

/// The TypeScript position (1-based line and column) of a 1-based JavaScript position, from
/// the line table of [`Stripped`]. `None` when the table has nothing on that line.
pub fn source_position(lines: &[[u32; 4]], line: usize, column: usize) -> Option<(usize, usize)> {
    let l = u32::try_from(line.checked_sub(1)?).ok()?;
    let c = u32::try_from(column.saturating_sub(1)).unwrap_or(u32::MAX);
    let start = lines.partition_point(|t| t[0] < l);
    let on_line = lines[start..].iter().take_while(|t| t[0] == l);
    // The last token that starts at or before the column; else the first token of the line.
    let mut best = None;
    for t in on_line {
        if best.is_none() || t[1] <= c {
            best = Some(t);
        }
        if t[1] > c {
            break;
        }
    }
    let t = best?;
    Some((t[2] as usize + 1, (t[3] + c.saturating_sub(t[1])) as usize + 1))
}

/// Finds `import()` calls anywhere in a module.
struct DynamicImports(Option<u32>);

impl<'a> Visit<'a> for DynamicImports {
    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if self.0.is_none() {
            self.0 = Some(it.span.start);
        }
    }
}

fn state_names(d: &VariableDeclaration<'_>, source: &str, out: &mut Vec<(String, usize)>) {
    if !matches!(
        d.kind,
        VariableDeclarationKind::Var | VariableDeclarationKind::Let
    ) {
        return;
    }
    for v in &d.declarations {
        let name =
            v.id.get_binding_identifier()
                .map_or_else(|| "(pattern)".to_string(), |b| b.name.to_string());
        out.push((name, position(source, v.span.start as usize).0));
    }
}

fn scan(program: &Program<'_>, source: &str, out: &mut Stripped) {
    let mut add = |lit: &StringLiteral<'_>| {
        let (line, column) = position(source, lit.span.start as usize);
        out.imports.push(Import {
            specifier: lit.value.display().to_string(),
            line,
            column,
        });
    };
    for st in &program.body {
        match st {
            Statement::ImportDeclaration(d) => add(&d.source),
            Statement::ExportAllDeclaration(d) => add(&d.source),
            Statement::ExportFromDeclaration(d) => add(&d.source),
            _ => {}
        }
    }
    for st in &program.body {
        match st {
            Statement::VariableDeclaration(d) => state_names(d, source, &mut out.module_state),
            Statement::ExportDeclaration(e) => {
                if let Declaration::VariableDeclaration(d) = &e.declaration {
                    state_names(d, source, &mut out.module_state);
                }
            }
            _ => {}
        }
    }
    let mut dynamic = DynamicImports(None);
    dynamic.visit_program(program);
    out.dynamic_import = dynamic.0.map(|o| position(source, o as usize));
}

/// Converts one TypeScript module to JavaScript and reports its imports, module state and
/// line table.
pub fn strip_module(source: &str, file: &str) -> Result<Stripped, StripError> {
    convert(source, file, true)
}

/// What a pack names a prepared module (`js/<key>`, decision 0559).
pub const PREPARED: &str = "js";

/// The key of a module's prepared form: its source, and the engine version that strips it
/// (another oxc may write other JavaScript). The module's name is not in it: the output does
/// not depend on it (tested), and one file has another name from each scene's folder.
fn prepared_key(source: &str) -> String {
    engine_host::pack::key(&[env!("CARGO_PKG_VERSION").as_bytes(), source.as_bytes()])
}

/// [`strip_module`], taken from a mounted pack when the module was prepared at build time
/// (decision 0559).
pub fn strip_module_prepared(source: &str, file: &str) -> Result<Stripped, StripError> {
    if engine_host::files::mounted()
        && let Some(s) = engine_host::files::prepared(PREPARED, &prepared_key(source))
            .and_then(|b| serde_json::from_slice::<Stripped>(&b).ok())
    {
        return Ok(s);
    }
    strip_module(source, file)
}

/// The prepared form of a module for a pack: its key and bytes, or why it does not strip.
pub fn prepare(source: &str, file: &str) -> Result<(String, Vec<u8>), StripError> {
    let s = strip_module(source, file)?;
    // A plain struct of strings and numbers: serializing cannot fail.
    let bytes = serde_json::to_vec(&s).unwrap_or_default();
    Ok((prepared_key(source), bytes))
}

/// Converts one TypeScript module to JavaScript.
pub fn strip(source: &str, file: &str) -> Result<String, StripError> {
    convert(source, file, false).map(|s| s.js)
}

fn convert(source: &str, file: &str, full: bool) -> Result<Stripped, StripError> {
    let allocator = Allocator::default();
    let source_type = SourceType::ts().with_module(true);
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(first_error(source, &parsed.diagnostics));
    }
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&program);
    if !semantic.diagnostics.is_empty() {
        return Err(first_error(source, &semantic.diagnostics));
    }
    let scoping = semantic.semantic.into_scoping();
    let mut options = TransformOptions::default();
    options.env.es2016.exponentiation_operator = true;
    let ret =
        Transformer::new(&allocator, Path::new(file), &options).build_with_scoping(scoping, &mut program);
    if ret.diagnostics.has_errors() {
        let errors: Vec<OxcDiagnostic> = ret.diagnostics.errors().cloned().collect();
        return Err(first_error(source, &errors));
    }
    if !full {
        return Ok(Stripped {
            js: Codegen::new().build(&program).code,
            ..Stripped::default()
        });
    }
    let mut out = Stripped::default();
    scan(&program, source, &mut out);
    let options = CodegenOptions {
        source_map_path: Some(Path::new(file).to_path_buf()),
        ..CodegenOptions::default()
    };
    let generated = Codegen::new().with_options(options).build(&program);
    if let Some(map) = &generated.map {
        out.lines = map
            .get_tokens()
            .map(|t| {
                [
                    t.get_dst_line(),
                    t.get_dst_col(),
                    t.get_src_line(),
                    t.get_src_col(),
                ]
            })
            .collect();
        out.lines.sort_unstable();
    }
    out.js = generated.code;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_module_name_does_not_change_the_output() {
        // Prepared modules are keyed by their source alone (decision 0559).
        let src = "import { a } from './a.ts';\nlet n: number = a(2) ** 2;\nexport function f(x: string): string { return x + n; }\n";
        let one = strip_module(src, "scripts/one.ts").unwrap();
        assert_eq!(one, strip_module(src, "../other/two.ts").unwrap());
        let (key, bytes) = prepare(src, "x.ts").unwrap();
        assert_eq!(key, prepared_key(src));
        assert_eq!(serde_json::from_slice::<Stripped>(&bytes).unwrap(), one);
    }

    #[test]
    fn types_are_removed_and_power_uses_math_pow() {
        let js = strip("export function f(a: number): number { return a ** 2; }", "t.ts").unwrap();
        assert!(!js.contains(": number"), "{js}");
        assert!(js.contains("Math.pow"), "{js}");
    }

    #[test]
    fn syntax_errors_have_positions() {
        let e = strip("let a = 1;\nlet b = ;\n", "t.ts").unwrap_err();
        assert_eq!(e.line, Some(2), "{e:?}");
        assert!(e.column.is_some());
    }
}
