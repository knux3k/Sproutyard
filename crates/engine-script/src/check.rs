//! `script_check` (decision 0368): the cheap mistakes in script files, found without running
//! the game. One pass per file with oxc: syntax errors, a string that should name a component
//! or resource but does not, a member of `engine` that does not exist, an entry script
//! without `update`, and the `script.module_state` warning. Whether `tsc` agrees is for the
//! agent crate (it starts the process); nothing here types expressions.
//!
//! Ownership: [`check_source`] borrows the text and the name sets and returns owned
//! [`Diagnostic`]s; [`check_files`] reads files and owns the walk over imports.

use crate::codes;
use crate::imports::Project;
use crate::strip;
use engine_core::Diagnostic;
use engine_core::scene::closest;
use oxc::allocator::Allocator;
use oxc::ast::ast::{
    Argument, CallExpression, Declaration, ExportDefaultDeclarationKind, Expression, ModuleExportName,
    Program, Statement,
};
use oxc::ast_visit::{Visit, walk};
use oxc::parser::Parser;
use oxc::span::SourceType;
use std::collections::BTreeSet;
use std::path::Path;

/// What names are valid in a script of this engine build.
#[derive(Debug, Default)]
pub struct Names {
    pub components: BTreeSet<String>,
    pub resources: BTreeSet<String>,
    /// Members of the global `engine` object ([`crate::typings::engine_members`]).
    pub engine: BTreeSet<String>,
}

impl Names {
    /// The names of `registry` and of the `engine` declaration.
    pub fn of(registry: &engine_core::Registry) -> Self {
        use engine_core::Kind;
        let names = |k| registry.of_kind(k).map(|e| e.name.to_string()).collect();
        let mut components: BTreeSet<String> = names(Kind::Component);
        // The game's declared components count as components (decision 0366).
        components.extend(registry.game().iter().map(|d| d.name.clone()));
        Self {
            components,
            resources: names(Kind::Resource),
            engine: crate::typings::engine_members()
                .into_iter()
                .map(str::to_string)
                .collect(),
        }
    }
}

/// Methods whose first argument names a component (any receiver: entity values are not
/// typed here). A literal that starts with an upper-case letter and is no component is
/// reported; `map.get("key")` is left alone.
const ENTITY_METHODS: [&str; 4] = ["get", "set", "has", "patch"];

struct Walk<'n> {
    source: String,
    names: &'n Names,
    out: Vec<Diagnostic>,
}

fn name_list(set: &BTreeSet<String>) -> Vec<&str> {
    set.iter().map(String::as_str).collect()
}

impl Walk<'_> {
    fn report(&mut self, code: &'static str, offset: u32, message: String, fix: String) {
        let (line, column) = strip::position(&self.source, offset as usize);
        self.out.push(
            Diagnostic::error(code, message)
                .at(Some(line), Some(column))
                .fix(fix),
        );
    }

    /// `literal` must be one of `valid`; reports it with the nearest name otherwise.
    fn require(
        &mut self,
        code: &'static str,
        what: &str,
        literal: &str,
        offset: u32,
        valid: &BTreeSet<String>,
    ) {
        if valid.contains(literal) {
            return;
        }
        let fix = match closest(literal, &name_list(valid)) {
            Some(best) => format!("did you mean `{best}`?"),
            None => format!("use one of the {what} names of `project_schema`"),
        };
        self.report(code, offset, format!("`{literal}` is not a {what}"), fix);
    }
}

impl<'a> Visit<'a> for Walk<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let (Expression::StaticMemberExpression(m), Some(Argument::StringLiteral(lit))) =
            (&call.callee, call.arguments.first())
        {
            let method = m.property.name.as_str();
            let literal = lit.value.display().to_string();
            let literal = literal.as_str();
            let on_engine = matches!(&m.object, Expression::Identifier(id) if id.name == "engine");
            let on_jobs = matches!(&m.object, Expression::StaticMemberExpression(o)
                if o.property.name == "jobs");
            if on_engine {
                let names = self.names;
                match method {
                    "query" => self.require(
                        codes::UNKNOWN_COMPONENT,
                        "component",
                        literal,
                        lit.span.start,
                        &names.components,
                    ),
                    "resource" | "setResource" => {
                        self.require(
                            codes::UNKNOWN_RESOURCE,
                            "resource",
                            literal,
                            lit.span.start,
                            &names.resources,
                        );
                    }
                    _ => {}
                }
            } else if !on_jobs
                && ENTITY_METHODS.contains(&method)
                && literal.starts_with(|c: char| c.is_ascii_uppercase())
            {
                let names = self.names;
                self.require(
                    codes::UNKNOWN_COMPONENT,
                    "component",
                    literal,
                    lit.span.start,
                    &names.components,
                );
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_static_member_expression(&mut self, m: &oxc::ast::ast::StaticMemberExpression<'a>) {
        if matches!(&m.object, Expression::Identifier(id) if id.name == "engine")
            && !self.names.engine.contains(m.property.name.as_str())
        {
            let fix = match closest(m.property.name.as_str(), &name_list(&self.names.engine)) {
                Some(best) => format!("did you mean `engine.{best}`?"),
                None => "see `engine` in sproutyard.d.ts (operation `script_types`)".to_string(),
            };
            self.report(
                codes::UNKNOWN_ENGINE_MEMBER,
                m.property.span.start,
                format!("`engine.{}` does not exist", m.property.name),
                fix,
            );
        }
        walk::walk_static_member_expression(self, m);
    }
}

/// Whether the module exports `update`, or may (a `export *` could bring it).
fn exports_update(program: &Program<'_>) -> bool {
    let named = |n: &ModuleExportName<'_>| match n {
        ModuleExportName::IdentifierName(i) => i.name == "update",
        ModuleExportName::IdentifierReference(i) => i.name == "update",
        ModuleExportName::StringLiteral(s) => s.value.display().to_string() == "update",
    };
    program.body.iter().any(|st| match st {
        Statement::ExportDeclaration(e) => match &e.declaration {
            Declaration::FunctionDeclaration(f) => f.id.as_ref().is_some_and(|i| i.name == "update"),
            Declaration::VariableDeclaration(v) => v
                .declarations
                .iter()
                .any(|d| d.id.get_binding_identifier().is_some_and(|b| b.name == "update")),
            _ => false,
        },
        Statement::ExportNamedDeclaration(e) => e.specifiers.iter().any(|s| named(&s.exported)),
        Statement::ExportFromDeclaration(e) => e.specifiers.iter().any(|s| named(&s.exported)),
        Statement::ExportAllDeclaration(_) => true,
        Statement::ExportDefaultDeclaration(d) => {
            matches!(&d.declaration, ExportDefaultDeclarationKind::FunctionDeclaration(f)
                if f.id.as_ref().is_some_and(|i| i.name == "update"))
        }
        _ => false,
    })
}

/// Everything wrong with one module. `entry` is true for a file a `Script` component names
/// (it must export `update`). The diagnostics carry no file name; the caller adds it.
pub fn check_source(source: &str, name: &str, names: &Names, entry: bool) -> Vec<Diagnostic> {
    // Syntax and module state come from the loader's own pass, so both agree with a run.
    let stripped = match strip::strip_module(source, name) {
        Ok(s) => s,
        Err(e) => {
            return vec![Diagnostic::error(codes::SYNTAX, e.message).at(e.line, e.column)];
        }
    };
    let mut out = Vec::new();
    for (var, line) in &stripped.module_state {
        out.push(
            Diagnostic::warning(
                codes::MODULE_STATE,
                format!("top-level `{var}` is module state: a save does not keep it, and every script that imports this file shares it"),
            )
            .at(Some(*line), None)
            .fix("keep changing values in `self.state` or a component; use `const` for fixed ones"),
        );
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts().with_module(true)).parse();
    let mut walk = Walk {
        source: source.to_string(),
        names,
        out: Vec::new(),
    };
    walk.visit_program(&parsed.program);
    out.append(&mut walk.out);
    if entry && !exports_update(&parsed.program) {
        out.push(
            Diagnostic::error(codes::NO_UPDATE, "the script does not export `update`")
                .fix("add `export function update(self: Entity): void { ... }`"),
        );
    }
    out.sort_by_key(|d| (d.line.unwrap_or(0), d.column.unwrap_or(0)));
    out
}

/// One file to check: `path` is relative to `scene_dir` (as in `Script.path`).
#[derive(Debug, Clone)]
pub struct Target<'a> {
    pub scene_dir: &'a Path,
    pub path: String,
    /// A scene names it in a `Script` component, so it must export `update`.
    pub entry: bool,
}

/// What [`check_files`] found.
#[derive(Debug, Default)]
pub struct Checked {
    /// Files read, relative to the project folder (`/`-separated), in the order checked.
    pub files: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Checks the targets and, when `follow` is set, every helper they import. A file already in
/// `seen` (project-relative path) is skipped, so one helper is reported once. Problems that
/// stop a file being read (missing, outside the project, bare import) are diagnostics too.
pub fn check_files(
    targets: &[Target<'_>],
    names: &Names,
    follow: bool,
    seen: &mut BTreeSet<String>,
) -> Checked {
    let mut done = Checked::default();
    for t in targets {
        let project = Project::find(t.scene_dir);
        let entry = project.entry_name(&t.path);
        // (module name, entry?, where it was imported from)
        let mut todo = vec![(entry, t.entry, None::<(String, usize, usize)>)];
        while let Some((name, is_entry, by)) = todo.pop() {
            let shown = project.shown(&name).unwrap_or_else(|| name.clone());
            if !seen.insert(shown.clone()) {
                continue;
            }
            let file = if by.is_none() {
                t.scene_dir.join(&t.path)
            } else {
                project.file(&name)
            };
            let source = match engine_host::files::read_to_string(&file) {
                Ok(s) => s,
                Err(e) => {
                    let mut d = match &by {
                        Some((importer, line, column)) => {
                            Diagnostic::error(codes::IMPORT_MISSING, format!("cannot read `{shown}`: {e}"))
                                .file(project.shown(importer).unwrap_or_else(|| importer.clone()))
                                .at(Some(*line), Some(*column))
                        }
                        None => Diagnostic::error(codes::READ, format!("cannot read script `{shown}`: {e}"))
                            .file(shown.clone()),
                    };
                    d = d.fix("check the path; imports are relative to the importing file");
                    done.diagnostics.push(d);
                    continue;
                }
            };
            done.files.push(shown.clone());
            let found = check_source(&source, &name, names, is_entry);
            done.diagnostics
                .extend(found.into_iter().map(|d| d.file(shown.clone())));
            if !follow {
                continue;
            }
            // Imports of a file that parsed; a syntax error was reported above.
            let Ok(stripped) = strip::strip_module(&source, &name) else {
                continue;
            };
            for imp in stripped.imports.iter().rev() {
                match project.resolve(&name, &imp.specifier) {
                    Ok(target) => todo.push((target, false, Some((name.clone(), imp.line, imp.column)))),
                    Err((code, why)) => done.diagnostics.push(
                        Diagnostic::error(code, why)
                            .file(shown.clone())
                            .at(Some(imp.line), Some(imp.column)),
                    ),
                }
            }
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        Names {
            components: ["Transform", "Collider"].map(String::from).into(),
            resources: ["SceneChange"].map(String::from).into(),
            engine: crate::typings::engine_members()
                .into_iter()
                .map(str::to_string)
                .collect(),
        }
    }

    fn codes_of(src: &str, entry: bool) -> Vec<(&'static str, Option<usize>)> {
        check_source(src, "a.ts", &names(), entry)
            .iter()
            .map(|d| (d.code, d.line))
            .collect()
    }

    #[test]
    fn engine_members_are_read_from_the_declaration() {
        let m = crate::typings::engine_members();
        for want in [
            "tick",
            "rand",
            "query",
            "setResource",
            "raycast",
            "jobs",
            "spawnPrefab",
        ] {
            assert!(m.contains(&want), "{want} in {m:?}");
        }
        assert!(!m.contains(&"Sees"), "{m:?}");
    }

    #[test]
    fn a_clean_script_has_no_findings() {
        let src = "export function update(self: Entity): void {\n  const t = self.get(\"Transform\");\n  const m = new Map<string, number>();\n  m.get(\"key\");\n  engine.query(\"Collider\");\n  engine.resource(\"SceneChange\");\n  engine.jobs.get(\"Pos\");\n  if (t) self.set(\"Transform\", t);\n}\n";
        assert_eq!(codes_of(src, true), vec![]);
    }

    #[test]
    fn each_problem_gets_its_code_and_line() {
        let src = "export function update(self: Entity): void {\n  self.get(\"Transfom\");\n  engine.query(\"Colider\");\n  engine.setResource(\"SceneChang\", {});\n  engine.rnd();\n}\n";
        assert_eq!(
            codes_of(src, true),
            vec![
                (codes::UNKNOWN_COMPONENT, Some(2)),
                (codes::UNKNOWN_COMPONENT, Some(3)),
                (codes::UNKNOWN_RESOURCE, Some(4)),
                (codes::UNKNOWN_ENGINE_MEMBER, Some(5)),
            ]
        );
        let d = check_source(src, "a.ts", &names(), true);
        assert!(
            d[0].fix.as_deref().unwrap_or("").contains("Transform"),
            "{:?}",
            d[0]
        );
        assert!(
            d[3].fix.as_deref().unwrap_or("").contains("engine.rand"),
            "{:?}",
            d[3]
        );
    }

    #[test]
    fn update_is_needed_only_by_entry_scripts() {
        let helper = "export function f(): number { return 1; }\n";
        assert_eq!(codes_of(helper, true), vec![(codes::NO_UPDATE, None)]);
        assert_eq!(codes_of(helper, false), vec![]);
        for ok in [
            "export const update = (self: Entity) => {};",
            "function update(self: Entity) {}\nexport { update };",
            "export { update } from \"./x\";",
        ] {
            assert_eq!(codes_of(ok, true), vec![], "{ok}");
        }
    }

    #[test]
    fn syntax_and_module_state_are_reported() {
        assert_eq!(codes_of("let a = ;\n", false), vec![(codes::SYNTAX, Some(1))]);
        assert_eq!(
            codes_of("let n = 0;\nexport function update() {}\n", true),
            vec![(codes::MODULE_STATE, Some(1))]
        );
    }
}
