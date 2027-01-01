//! Text that copies by reference (decision 1006).
//!
//! A component whose saved state is long text (a fluid's chunks) is copied for every save and
//! rollback checkpoint while the tick waits. [`SharedText`] makes that copy a reference: in C
//! terms a pointer and a length to an immutable, reference-counted block of bytes. In files,
//! operations, scripts and the schema it is a plain string, byte for byte as a `String` is.

use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::ops::Deref;
use std::sync::Arc;

/// A string whose clones share the same bytes. To change one, make a new one.
#[derive(Reflect, Clone, Debug)]
#[reflect(opaque)]
#[reflect(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharedText(Arc<str>);

impl PartialEq for SharedText {
    fn eq(&self, other: &Self) -> bool {
        // Most comparisons are of a copy with its source: the same bytes, nothing to read.
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl Eq for SharedText {}

impl Default for SharedText {
    fn default() -> Self {
        Self(Arc::from(""))
    }
}

impl Deref for SharedText {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<String> for SharedText {
    fn from(text: String) -> Self {
        Self(Arc::from(text))
    }
}

impl From<&str> for SharedText {
    fn from(text: &str) -> Self {
        Self(Arc::from(text))
    }
}

impl Serialize for SharedText {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SharedText {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_shares_its_bytes_and_reads_and_writes_as_a_string() {
        let a = SharedText::from("0:\"é\"\n");
        let b = a.clone();
        assert!(std::ptr::eq(&*a, &*b));
        assert_eq!(a, SharedText::from(a.to_string()));
        assert_ne!(a, SharedText::default());
        let text = serde_json::to_string(&a).unwrap();
        assert_eq!(text, serde_json::to_string(&a.to_string()).unwrap());
        assert_eq!(serde_json::from_str::<SharedText>(&text).unwrap(), a);
    }
}
