//! Errors as data. Every failure is a [`Diagnostic`] with a stable code, an optional
//! location (file, line), the entity involved, and a suggested fix. All of it serializes
//! to JSON so agents can act on it without parsing prose.

use serde::Serialize;
use std::fmt;

/// Stable error codes. Codes never change meaning once released; new ones are added.
pub mod codes {
    /// Stable error code `io.read`.
    pub const IO_READ: &str = "io.read";
    /// Stable error code `io.write`.
    pub const IO_WRITE: &str = "io.write";
    /// Stable error code `scene.parse`.
    pub const SCENE_PARSE: &str = "scene.parse";
    /// Stable error code `scene.format`.
    pub const SCENE_FORMAT: &str = "scene.format";
    /// Stable error code `scene.version`.
    pub const SCENE_VERSION: &str = "scene.version";
    /// Stable error code `scene.shape`.
    pub const SCENE_SHAPE: &str = "scene.shape";
    /// Stable error code `scene.duplicate_id`.
    pub const SCENE_DUPLICATE_ID: &str = "scene.duplicate_id";
    /// Stable error code `scene.invalid_id`.
    pub const SCENE_INVALID_ID: &str = "scene.invalid_id";
    /// Stable error code `scene.unknown_component`.
    pub const SCENE_UNKNOWN_COMPONENT: &str = "scene.unknown_component";
    /// Stable error code `scene.unknown_resource`.
    pub const SCENE_UNKNOWN_RESOURCE: &str = "scene.unknown_resource";
    /// Stable error code `scene.missing_field`.
    pub const SCENE_MISSING_FIELD: &str = "scene.missing_field";
    /// Stable error code `scene.unknown_field`.
    pub const SCENE_UNKNOWN_FIELD: &str = "scene.unknown_field";
    /// Stable error code `scene.field_type`.
    pub const SCENE_FIELD_TYPE: &str = "scene.field_type";
    /// Stable error code `scene.dangling_ref`.
    pub const SCENE_DANGLING_REF: &str = "scene.dangling_ref";
    /// Stable error code `scene.parent_cycle`.
    pub const SCENE_PARENT_CYCLE: &str = "scene.parent_cycle";
    /// Stable error code `scene.not_canonical`.
    pub const SCENE_NOT_CANONICAL: &str = "scene.not_canonical";
    /// Stable error code `registry.duplicate`.
    pub const REGISTRY_DUPLICATE: &str = "registry.duplicate";
    /// A save part name a module registered is not a short file-safe word (decision 0623).
    pub const REGISTRY_BAD_NAME: &str = "registry.bad_name";
    /// A validated value could not be put into the world (an engine bug, never bad input).
    pub const SCENE_INSERT: &str = "scene.insert";
    // Prefab files and copies (decision 0345).
    /// Stable error code `prefab.parse`.
    pub const PREFAB_PARSE: &str = "prefab.parse";
    /// Stable error code `prefab.shape`.
    pub const PREFAB_SHAPE: &str = "prefab.shape";
    /// Stable error code `prefab.missing_file`.
    pub const PREFAB_MISSING_FILE: &str = "prefab.missing_file";
    /// Stable error code `prefab.cycle`.
    pub const PREFAB_CYCLE: &str = "prefab.cycle";
    /// Stable error code `prefab.missing_key`.
    pub const PREFAB_MISSING_KEY: &str = "prefab.missing_key";
    /// Stable error code `prefab.outside_ref`.
    pub const PREFAB_OUTSIDE_REF: &str = "prefab.outside_ref";
    /// Stable error code `prefab.not_in_set`.
    pub const PREFAB_NOT_IN_SET: &str = "prefab.not_in_set";
    /// Stable error code `prefab.stale`.
    pub const PREFAB_STALE: &str = "prefab.stale";
    // A game's declared components, `components.json` (decision 0365).
    /// Stable error code `components.parse`.
    pub const GAME_PARSE: &str = "components.parse";
    /// Stable error code `components.shape`.
    pub const GAME_SHAPE: &str = "components.shape";
    /// Stable error code `components.name`.
    pub const GAME_NAME: &str = "components.name";
    /// A declared name is already an engine type.
    pub const GAME_SHADOWS: &str = "components.shadows";
    /// Stable error code `components.type`.
    pub const GAME_TYPE: &str = "components.type";
    /// Stable error code `components.default`.
    pub const GAME_DEFAULT: &str = "components.default";
    /// A file used old names, read as their replacements (decision 0696).
    pub const MIGRATE_DEPRECATED: &str = "migrate.deprecated";
    /// A file had an older format version, upgraded in memory (decision 0696).
    pub const MIGRATE_OLD_VERSION: &str = "migrate.old_version";
}

/// How serious a [`Diagnostic`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The work was refused or failed.
    Error,
    /// The work went on; something should be fixed.
    Warning,
}

/// One structured error or warning.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diagnostic {
    /// Stable code from a `codes` module; match on this, never on the message.
    pub code: &'static str,
    /// Error or warning.
    pub severity: Severity,
    /// Plain-language description. Its wording may change between releases.
    pub message: String,
    /// File the problem is in, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// 1-based line in `file`, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// 1-based column in `file`, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    /// Stable scene id of the entity involved, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<u64>,
    /// Component or resource type name involved, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    /// Field name involved, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// JSON Pointer (RFC 6901) to the value involved, e.g. `/entities/2/components/Follow`.
    /// Present when the problem is in a document; stable even when no text exists yet
    /// (for example an edit that was refused before it was written).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
    /// A concrete suggestion for fixing the problem.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl Diagnostic {
    /// An error with a code and a message; add detail with the builder methods below.
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: Severity::Error,
            message: message.into(),
            file: None,
            line: None,
            column: None,
            entity: None,
            component: None,
            field: None,
            pointer: None,
            fix: None,
        }
    }
    /// Like [`Diagnostic::error`], with severity [`Severity::Warning`].
    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(code, message)
        }
    }
    /// Sets the file.
    pub fn file(mut self, file: impl Into<String>) -> Self {
        self.file = Some(file.into());
        self
    }
    /// Sets line and column.
    pub fn at(mut self, line: Option<usize>, column: Option<usize>) -> Self {
        self.line = line;
        self.column = column;
        self
    }
    /// Sets line and column from a `(line, column)` pair, if known.
    pub fn at_pos(self, pos: Option<(usize, usize)>) -> Self {
        self.at(pos.map(|p| p.0), pos.map(|p| p.1))
    }
    /// Sets the scene id of the entity involved.
    pub fn entity(mut self, id: u64) -> Self {
        self.entity = Some(id);
        self
    }
    /// Sets the component or resource type name involved.
    pub fn component(mut self, name: impl Into<String>) -> Self {
        self.component = Some(name.into());
        self
    }
    /// Sets the field name involved.
    pub fn field(mut self, name: impl Into<String>) -> Self {
        self.field = Some(name.into());
        self
    }
    /// Sets the JSON Pointer to the value involved.
    pub fn pointer(mut self, pointer: impl Into<String>) -> Self {
        self.pointer = Some(pointer.into());
        self
    }
    /// Sets the suggested fix; give every error one.
    pub fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(file) = &self.file {
            write!(f, "{file}")?;
            if let Some(line) = self.line {
                write!(f, ":{line}")?;
                if let Some(col) = self.column {
                    write!(f, ":{col}")?;
                }
            }
            write!(f, ": ")?;
        }
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{sev}[{}]: {}", self.code, self.message)?;
        if let Some(id) = self.entity {
            write!(f, " (entity {id})")?;
        }
        if let Some(fix) = &self.fix {
            write!(f, "\n  fix: {fix}")?;
        }
        Ok(())
    }
}

/// A list of diagnostics; the error type of every fallible core operation.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Errors(pub Vec<Diagnostic>);

impl Errors {
    /// True when any diagnostic has severity [`Severity::Error`].
    pub fn has_errors(&self) -> bool {
        self.0.iter().any(|d| d.severity == Severity::Error)
    }
    /// Sets `file` on every diagnostic that does not have one yet.
    pub fn with_file(mut self, file: &str) -> Self {
        for d in &mut self.0 {
            if d.file.is_none() {
                d.file = Some(file.to_string());
            }
        }
        self
    }
}

impl From<Diagnostic> for Errors {
    fn from(d: Diagnostic) -> Self {
        Errors(vec![d])
    }
}

impl fmt::Display for Errors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, d) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{d}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Errors {}

/// `Result` whose error is [`Errors`].
pub type Result<T> = std::result::Result<T, Errors>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_is_not_an_error() {
        assert_eq!(Diagnostic::warning("W", "m").severity, Severity::Warning);
    }
}
