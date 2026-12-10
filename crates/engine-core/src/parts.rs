//! Save parts (decision 0623): how a module with large state lets a save write only what
//! changed.
//!
//! A module registers one [`PartFns`] with [`crate::Registry::add_parts`]. When a save is
//! written, `split` takes data out of the scene being saved (a kept cell's entities, a
//! terrain tile, a crowd's rows) and returns it as keyed [`Part`]s; the save crate stores
//! each part as its own file and writes only parts whose bytes are not on disk yet. When a
//! save is loaded, `join` puts the parts back into the scene before the world is built, so
//! the restored world, and its state hash, are what was saved.
//!
//! Both functions work on the scene value, not on the ECS world: they run on the save
//! writer's thread and at load, never inside a tick. A module that splits nothing costs
//! nothing, and a world whose modules split nothing saves the same single file as before.
//!
//! In C terms: [`PartFns`] is a struct of two function pointers plus a name, kept in a
//! plain array inside the registry. Parts own their bytes (`Vec<u8>`, one heap buffer each),
//! moved from `split` to the writer and from the reader to `join` without copies.

use crate::error::Result;
use crate::scene::Scene;

/// One part of a save: a key unique within its module's parts, the save version its bytes
/// are in, and the bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// 1 to 64 of `a-z 0-9 _ -` (it becomes part of a file name).
    pub key: String,
    /// Save version (`SaveFormat.version`) the bytes were written at. `split` leaves it 0;
    /// the save crate sets it.
    pub version: u32,
    pub bytes: Vec<u8>,
}

/// What `join` gets to bring an old part up to the running game's version.
pub struct PartMigrate<'a> {
    /// The running game's save version. A part with a lower `version` needs migrating.
    pub current: u32,
    /// Migrates a scene fragment (the part's entities or resources as a scene) from the
    /// given version to `current`, with the game's data and Rust steps. A Rust step sees the
    /// fragment, not the whole world.
    pub run: &'a dyn Fn(&mut Scene, u32) -> Result<()>,
}

/// Takes the parted data out of `scene` (leaving a placeholder `join` recognises) and
/// appends one [`Part`] per piece to the list.
pub type SplitFn = fn(scene: &mut Scene, out: &mut Vec<Part>);

/// Puts `parts` (all of this module's parts of one save, sorted by key) back into `scene`.
/// A placeholder without its part, or a part that cannot be read, is an error.
pub type JoinFn = fn(scene: &mut Scene, parts: Vec<Part>, migrate: &PartMigrate) -> Result<()>;

/// A module's part functions.
#[derive(Debug, Clone, Copy)]
pub struct PartFns {
    /// 1 to 32 of `a-z 0-9 _ -`, unique among modules; the first part of every part's name.
    pub name: &'static str,
    pub split: SplitFn,
    pub join: JoinFn,
}

/// Whether `s` is 1 to `max` of `a-z 0-9 _ -` (part and module names become file names).
pub fn valid_name(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn names_are_short_file_safe_words() {
        assert!(valid_name("cells", 32));
        assert!(valid_name("-3_12", 64));
        assert!(!valid_name("", 32));
        assert!(!valid_name("a.b", 32));
        assert!(!valid_name("A", 32));
        assert!(!valid_name(&"a".repeat(33), 32));
    }
}
