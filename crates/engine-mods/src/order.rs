//! The load order of the active packs (decision 0625): the same on every machine, whatever
//! order the player listed them in.
//!
//! A pack loads after every pack it `needs` and every active pack it loads `after`; among the
//! packs that may load next, the smallest id goes first. A pack whose need is not active is
//! refused ([`codes::NEEDS`]), and so, in turn, is every pack that needs it. Packs left when
//! nothing more may load wait on a loop of rules, and are refused ([`codes::CYCLE`]) with the
//! loop's members named.

use crate::{ActiveMod, codes};
use engine_core::Diagnostic;
use std::collections::BTreeSet;

/// Puts `packs` in load order; the ones that cannot load go to `refused` (one diagnostic
/// each). Ids in `packs` are unique.
pub fn order(mut packs: Vec<ActiveMod>, refused: &mut Vec<Diagnostic>) -> Vec<ActiveMod> {
    // Needs first: drop packs whose need is not here, until none is dropped (a dropped pack
    // may be another's need).
    loop {
        let missing = packs.iter().position(|m| {
            m.manifest
                .needs
                .iter()
                .any(|n| !packs.iter().any(|o| o.manifest.id == *n))
        });
        let Some(i) = missing else { break };
        let m = packs.remove(i);
        let need = m
            .manifest
            .needs
            .iter()
            .find(|n| !packs.iter().any(|o| o.manifest.id == **n))
            .map_or("", String::as_str);
        refused.push(needs_refusal(&m.manifest.id, need));
    }
    // Sorting by id first makes every index below the same on every machine.
    packs.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    let n = packs.len();
    // before[i]: the packs that must load before pack i (indices into `packs`).
    let before: Vec<Vec<usize>> = packs
        .iter()
        .map(|m| {
            let mut deps: Vec<usize> = m
                .manifest
                .needs
                .iter()
                .chain(&m.manifest.after)
                .filter_map(|d| packs.iter().position(|o| o.manifest.id == *d))
                .collect();
            deps.sort_unstable();
            deps.dedup();
            deps
        })
        .collect();
    let mut waiting: Vec<usize> = before.iter().map(Vec::len).collect();
    // Ready packs by index, which is id order: the first is the smallest id.
    let mut ready: BTreeSet<usize> = (0..n).filter(|&i| waiting[i] == 0).collect();
    let mut placed: Vec<usize> = Vec::with_capacity(n);
    while let Some(i) = ready.pop_first() {
        placed.push(i);
        for (j, deps) in before.iter().enumerate() {
            if deps.contains(&i) {
                waiting[j] -= 1;
                if waiting[j] == 0 {
                    ready.insert(j);
                }
            }
        }
    }
    let stuck: Vec<usize> = (0..n).filter(|i| !placed.contains(i)).collect();
    if !stuck.is_empty() {
        let names: Vec<&str> = stuck.iter().map(|&i| packs[i].manifest.id.as_str()).collect();
        let list = names.join(", ");
        for id in &names {
            refused.push(
                Diagnostic::error(
                    codes::CYCLE,
                    format!("pack `{id}` is refused: the load rules (`needs`, `after`) of {list} form a loop or wait on one"),
                )
                .file(format!("{id}/{}", crate::MANIFEST))
                .fix("take one of the packs out of the loop's `needs` or `after`"),
            );
        }
    }
    // Move the packs out in placed order; `Option` lets each be taken once without a copy.
    let mut slots: Vec<Option<ActiveMod>> = packs.into_iter().map(Some).collect();
    placed.iter().filter_map(|&i| slots[i].take()).collect()
}

/// The refusal of pack `id` whose need `need` is not active.
pub fn needs_refusal(id: &str, need: &str) -> Diagnostic {
    Diagnostic::error(
        codes::NEEDS,
        format!("pack `{id}` is refused: it needs `{need}`, which is not active"),
    )
    .file(format!("{id}/{}", crate::MANIFEST))
    .fix(format!("enable `{need}` too, or install it"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Manifest;

    fn pack(id: &str, needs: &[&str], after: &[&str]) -> ActiveMod {
        ActiveMod {
            manifest: Manifest {
                id: id.into(),
                title: id.into(),
                needs: needs.iter().map(|s| s.to_string()).collect(),
                after: after.iter().map(|s| s.to_string()).collect(),
                ..Manifest::default()
            },
            folder: id.into(),
            source: crate::Source::Folder,
            files: Vec::new(),
            replaces: Vec::new(),
            patches: Vec::new(),
            hash: String::new(),
        }
    }

    fn ids(list: &[ActiveMod]) -> Vec<&str> {
        list.iter().map(|m| m.manifest.id.as_str()).collect()
    }

    #[test]
    fn rules_then_ids_decide_the_order() {
        let mut refused = Vec::new();
        // Listed in any order, the result is the same.
        for list in [["c", "b", "a", "d"], ["a", "b", "c", "d"], ["d", "c", "b", "a"]] {
            let packs = list
                .iter()
                .map(|&id| match id {
                    "a" => pack("a", &["d"], &[]),
                    "b" => pack("b", &[], &["zz"]),
                    "c" => pack("c", &[], &["b"]),
                    _ => pack(id, &[], &[]),
                })
                .collect();
            assert_eq!(ids(&order(packs, &mut refused)), vec!["b", "c", "d", "a"]);
        }
        assert!(refused.is_empty());
    }

    #[test]
    fn missing_needs_and_loops_are_refused() {
        let mut refused = Vec::new();
        let packs = vec![
            pack("a", &["gone"], &[]),
            pack("b", &["a"], &[]),
            pack("c", &[], &["d"]),
            pack("d", &["c"], &[]),
            pack("e", &["d"], &[]),
            pack("f", &[], &[]),
        ];
        assert_eq!(ids(&order(packs, &mut refused)), vec!["f"]);
        let got: Vec<(&str, bool)> = refused
            .iter()
            .map(|d| (d.code, d.message.contains("c, d, e")))
            .collect();
        assert_eq!(
            got,
            vec![
                (codes::NEEDS, false),
                (codes::NEEDS, false),
                (codes::CYCLE, true),
                (codes::CYCLE, true),
                (codes::CYCLE, true)
            ]
        );
    }
}
