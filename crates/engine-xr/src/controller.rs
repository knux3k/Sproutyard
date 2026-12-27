//! Which controller family is in each hand (decision 0912), so a game can tune per controller
//! (a grip threshold, a button hint) without knowing OpenXR paths.
//!
//! The headset sets the directly set actions `xr.left.controller` and `xr.right.controller`
//! to a family number when the runtime reports a change, so recordings and replays carry it
//! like any other input. 0 means no controller in that hand (none yet, hands only, or a
//! family this table does not know). Numbers never change meaning; new families get new
//! numbers at the end.

use crate::Hand;
use engine_core::actions::ActionState;

/// The action that holds the family number of the controller in `hand`.
pub fn key(hand: Hand) -> &'static str {
    match hand {
        Hand::Left => "xr.left.controller",
        Hand::Right => "xr.right.controller",
    }
}

/// (OpenXR interaction profile, family number, short name). Two paths may share a number when
/// the same controller has an extension path and an OpenXR 1.1 core path.
pub const FAMILIES: [(&str, u8, &str); 14] = [
    ("/interaction_profiles/khr/simple_controller", 1, "simple"),
    ("/interaction_profiles/oculus/touch_controller", 2, "touch"),
    ("/interaction_profiles/valve/index_controller", 3, "index"),
    ("/interaction_profiles/htc/vive_controller", 4, "vive"),
    (
        "/interaction_profiles/microsoft/motion_controller",
        5,
        "windows_mr",
    ),
    (
        "/interaction_profiles/valve/frame_controller_valve",
        6,
        "steam_frame",
    ),
    (
        "/interaction_profiles/hp/mixed_reality_controller",
        7,
        "hp_reverb_g2",
    ),
    (
        "/interaction_profiles/htc/vive_cosmos_controller",
        8,
        "vive_cosmos",
    ),
    (
        "/interaction_profiles/htc/vive_focus3_controller",
        9,
        "vive_focus3",
    ),
    ("/interaction_profiles/bytedance/pico4_controller", 10, "pico4"),
    (
        "/interaction_profiles/meta/touch_controller_plus",
        11,
        "touch_plus",
    ),
    (
        "/interaction_profiles/meta/touch_plus_controller",
        11,
        "touch_plus",
    ),
    (
        "/interaction_profiles/facebook/touch_controller_pro",
        12,
        "touch_pro",
    ),
    ("/interaction_profiles/meta/touch_pro_controller", 12, "touch_pro"),
];

/// The family number of an interaction profile path; 0 for none or an unknown one.
pub fn number(profile: &str) -> u8 {
    FAMILIES
        .iter()
        .find(|(p, _, _)| *p == profile)
        .map_or(0, |(_, n, _)| *n)
}

/// The short name of a family number (`index`, `touch`, ...); `none` for 0 or unknown.
pub fn name(number: u8) -> &'static str {
    FAMILIES
        .iter()
        .find(|(_, n, _)| *n == number)
        .map_or("none", |(_, _, s)| s)
}

/// The family number of the controller in `hand` this tick (0 when never set).
pub fn read(actions: &ActionState, hand: Hand) -> u8 {
    let v = actions.values.get(key(hand)).copied().unwrap_or(0.0);
    // Set only from whole numbers 0..=255, so this cast is exact.
    v.clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_unique_per_controller_and_never_zero() {
        for (i, (p, n, s)) in FAMILIES.iter().enumerate() {
            assert!(*n > 0, "{p}");
            for (q, m, t) in &FAMILIES[i + 1..] {
                assert_ne!(p, q);
                // A shared number means the same controller, so the same name.
                assert_eq!(n == m, s == t, "{p} {q}");
            }
        }
    }

    #[test]
    fn known_and_unknown_profiles() {
        assert_eq!(number("/interaction_profiles/valve/index_controller"), 3);
        assert_eq!(number("/interaction_profiles/meta/touch_pro_controller"), 12);
        assert_eq!(number(""), 0);
        assert_eq!(number("/interaction_profiles/ext/hand_interaction_ext"), 0);
        assert_eq!(name(3), "index");
        assert_eq!(name(0), "none");
    }

    #[test]
    fn an_unset_hand_reads_as_none() {
        let mut a = ActionState::default();
        assert_eq!(read(&a, Hand::Left), 0);
        a.values.insert(key(Hand::Right).to_string(), 6.0);
        assert_eq!(read(&a, Hand::Right), 6);
        assert_eq!(read(&a, Hand::Left), 0);
    }
}
