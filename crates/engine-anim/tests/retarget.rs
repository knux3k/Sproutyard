//! Humanoid descriptions and retargeting (decisions 0458, 0459, roadmap ANI-5) on the clip
//! library `examples/assets/humanoid-clips.glb` and two CC0 characters: the KayKit skeleton
//! minion (the library's bone layout, another body) and the code-made puppet (other names,
//! arms down at rest, legs 3.6 times as long). The operations, the generated model and the
//! picture are checked in `crates/engine-cli/tests/retarget.rs`.

use engine_anim::humanoid::{FOOT_L, HAND_L, ROLES, describe};
use engine_anim::retarget::{Map, retarget};
use engine_anim::sample::{LocalPose, sample_clip};
use engine_assets::rig::{Rig, load_rig};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn assets() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

fn rig(name: &str) -> Rig {
    load_rig(name, &assets()).unwrap()
}

fn pos(rig: &Rig, pose: &LocalPose, node: usize) -> [f32; 3] {
    let m = pose.model_space(rig)[node];
    [m[12], m[13], m[14]]
}

#[test]
fn bones_are_found_by_name_on_three_rigs() {
    let none = BTreeMap::new();
    for (file, hand_l, missing) in [
        (
            "humanoid-clips.glb",
            Some("wrist.l"),
            vec!["neck", "shoulder_l", "shoulder_r"],
        ),
        (
            "skeleton-minion.glb",
            Some("wrist.l"),
            vec!["neck", "shoulder_l", "shoulder_r"],
        ),
        (
            "puppet.glb",
            None,
            vec!["shoulder_l", "hand_l", "shoulder_r", "hand_r", "toes_l", "toes_r"],
        ),
    ] {
        let r = rig(file);
        let (h, problems) = describe(&r, &none);
        assert!(problems.is_empty(), "{file}: {problems:?}");
        assert_eq!(h.bone(HAND_L).map(|n| r.nodes[n].name.as_str()), hand_l, "{file}");
        let gaps: Vec<&str> = (0..ROLES.len())
            .filter(|&i| h.bone(i).is_none())
            .map(|i| ROLES[i])
            .collect();
        assert_eq!(gaps, missing, "{file}");
        assert_eq!(h.up, [0.0, 1.0, 0.0], "{file}");
        assert_eq!(h.forward, [0.0, 0.0, 1.0], "{file}");
    }
    // A correction file can move a role and take one away.
    let r = rig("puppet.glb");
    let fixes: BTreeMap<String, String> = [
        ("foot_l".to_string(), "lower_leg.L".to_string()),
        ("spine".to_string(), String::new()),
    ]
    .into();
    let (h, problems) = describe(&r, &fixes);
    assert_eq!(h.bone(FOOT_L), r.node("lower_leg.L"));
    assert_eq!(h.bone(1), None);
    // The foot now sits where the lower leg is, so the leg role above it is not above it.
    assert!(problems.iter().any(|d| d.code == "anim.humanoid"), "{problems:?}");
}

#[test]
fn the_same_skeleton_gets_the_same_motion() {
    let none = BTreeMap::new();
    let (lib, minion) = (rig("humanoid-clips.glb"), rig("skeleton-minion.glb"));
    let (lh, _) = describe(&lib, &none);
    let (mh, _) = describe(&minion, &none);
    let map = Map::new(&lib, &lh, &minion, &mh);
    assert!((map.scale - 1.0).abs() < 1e-6);
    for clip in &lib.clips {
        let (out, stats) = retarget(&lib, &minion, &map, clip, 30.0, &clip.name);
        assert!(stats.slide < 1e-4, "{}: {}", clip.name, stats.slide);
        for t in [0.0, 0.2, 0.4] {
            let mut a = LocalPose::rest(&lib);
            sample_clip(clip, t, &mut a);
            let mut b = LocalPose::rest(&minion);
            sample_clip(&out, t, &mut b);
            for (role, role_name) in ROLES.iter().enumerate() {
                let (Some(s), Some(d)) = (lh.bone(role), mh.bone(role)) else {
                    continue;
                };
                let (p, q) = (pos(&lib, &a, s), pos(&minion, &b, d));
                let err = (0..3).map(|k| (p[k] - q[k]).abs()).fold(0.0, f32::max);
                // Keys fall on the source's 30 fps frames, so only rounding is left.
                assert!(err < 1e-3, "{} {t} {}: {p:?} vs {q:?}", clip.name, role_name);
            }
        }
    }
}

#[test]
fn a_longer_body_in_another_rest_pose_keeps_its_feet_planted() {
    let none = BTreeMap::new();
    let (lib, puppet) = (rig("humanoid-clips.glb"), rig("puppet.glb"));
    let (lh, _) = describe(&lib, &none);
    let (ph, _) = describe(&puppet, &none);
    let map = Map::new(&lib, &lh, &puppet, &ph);
    assert!((map.scale - 3.609).abs() < 1e-3, "{}", map.scale);
    let walk = lib.clip("walk").unwrap();
    let (out, stats) = retarget(&lib, &puppet, &map, walk, 30.0, "walk");
    // Within 3 % of the puppet's 0.94 m legs.
    assert!(stats.slide < 0.03, "{}", stats.slide);
    // Same input, same keys.
    let (again, _) = retarget(&lib, &puppet, &map, walk, 30.0, "walk");
    assert_eq!(out, again);
    // Without the leg reach, the long legs cover a different stride and the feet slide.
    let mut loose = map.clone();
    loose.plant_feet = false;
    let (_, unplanted) = retarget(&lib, &puppet, &loose, walk, 30.0, "walk");
    assert!(unplanted.slide > 0.1, "{}", unplanted.slide);
    // The puppet's arms hang down at rest; the library's first idle frame lifts them as far
    // as the knight's, so the upper arm points the same way in both.
    let idle = lib.clip("idle").unwrap();
    let (pid, _) = retarget(&lib, &puppet, &map, idle, 30.0, "idle");
    let mut a = LocalPose::rest(&lib);
    sample_clip(idle, 0.0, &mut a);
    let mut b = LocalPose::rest(&puppet);
    sample_clip(&pid, 0.0, &mut b);
    let dir = |r: &Rig, p: &LocalPose, h: &engine_anim::humanoid::Humanoid| {
        let (u, l) = (pos(r, p, h.bone(6).unwrap()), pos(r, p, h.bone(7).unwrap()));
        let d = [l[0] - u[0], l[1] - u[1], l[2] - u[2]];
        let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        [d[0] / n, d[1] / n, d[2] / n]
    };
    let (da, db) = (dir(&lib, &a, &lh), dir(&puppet, &b, &ph));
    let cos = da[0] * db[0] + da[1] * db[1] + da[2] * db[2];
    assert!(cos > 0.999, "{da:?} vs {db:?}");
}
