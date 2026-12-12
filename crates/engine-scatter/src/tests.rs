use super::*;
use place::{Placed, place_cell, transform};

fn item(asset: &str, weight: f32) -> ScatterItem {
    ScatterItem {
        asset: asset.to_string(),
        weight,
        height_m: 0.5,
        sway: 0.0,
        collider_radius: 0.0,
        color: Color::default(),
    }
}

fn meadow() -> Scatter {
    Scatter {
        items: vec![item("mesh:scatter/grass", 3.0), item("primitive:sphere", 1.0)],
        size_x: 40.0,
        size_z: 30.0,
        density: 4.0,
        spacing: 0.2,
        seed: 9,
        ..Scatter::default()
    }
}

fn flat(_: f64, _: f64) -> Option<(f64, [f64; 3])> {
    Some((1.5, [0.0, 1.0, 0.0]))
}

fn all(s: &Scatter) -> Vec<Placed> {
    let lay = Layout::of(s, [3.0, -2.0]);
    let mut out = Vec::new();
    let mut cell = Vec::new();
    let mut dropped = Dropped::default();
    let mut surface = flat;
    for cz in 0..lay.cells_z {
        for cx in 0..lay.cells_x {
            place_cell(s, &lay, cx, cz, &mut surface, None, &mut cell, &mut dropped);
            out.extend_from_slice(&cell);
        }
    }
    out
}

fn bytes(v: &[Placed]) -> Vec<u8> {
    v.iter()
        .flat_map(|p| transform(p).into_iter().flat_map(|f| f.to_le_bytes()))
        .collect()
}

#[test]
fn the_same_seed_gives_the_same_bytes_and_another_seed_others() {
    let s = meadow();
    let a = all(&s);
    assert_eq!(bytes(&a), bytes(&all(&s)));
    let other = Scatter { seed: 10, ..meadow() };
    assert_ne!(bytes(&a), bytes(&all(&other)));
    // 40 x 30 m at 4 per square metre is 4,800 grid points, all on flat ground.
    assert_eq!(a.len(), 80 * 60);
    let spheres = a.iter().filter(|p| p.item == 1).count();
    assert!((1000..1400).contains(&spheres), "about a quarter: {spheres}");
}

/// Placement is pinned: a change to the hash, the jitter or the order shows here.
#[test]
fn placement_is_pinned() {
    let a = all(&meadow());
    let h = bytes(&a).iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    assert_eq!(format!("{h:016x}"), "97f5cd0e2b24bb7a", "placement changed");
}

#[test]
fn copies_keep_their_spacing() {
    let s = Scatter {
        density: 9.0,
        spacing: 0.25,
        size_x: 12.0,
        size_z: 12.0,
        ..meadow()
    };
    let a = all(&s);
    let mut least = f64::MAX;
    for (i, p) in a.iter().enumerate() {
        for q in &a[i + 1..] {
            let d = ((p.pos[0] - q.pos[0]).powi(2) + (p.pos[2] - q.pos[2]).powi(2)).sqrt();
            least = least.min(d);
        }
    }
    assert!(least >= 0.25 - 1e-9, "two copies {least} m apart");
}

#[test]
fn limits_and_the_mask_drop_candidates() {
    let s = Scatter {
        mask_m: 8.0,
        mask_cut: 0.0,
        ..meadow()
    };
    let lay = Layout::of(&s, [0.0, 0.0]);
    let (mut kept, mut dropped) = (0usize, Dropped::default());
    let mut cell = Vec::new();
    // A slope of 45 degrees on the left half, too high on the far rows.
    let mut surface = |x: f64, z: f64| {
        if z > 10.0 {
            Some((50.0, [0.0, 1.0, 0.0]))
        } else if x < 0.0 {
            Some((0.0, [0.0, 0.6, 0.8]))
        } else {
            Some((0.0, [0.0, 1.0, 0.0]))
        }
    };
    let s = Scatter {
        max_height: 20.0,
        max_slope_degrees: 30.0,
        ..s
    };
    for cz in 0..lay.cells_z {
        for cx in 0..lay.cells_x {
            place_cell(&s, &lay, cx, cz, &mut surface, None, &mut cell, &mut dropped);
            kept += cell.len();
            assert!(cell.iter().all(|p| p.pos[0] >= 0.0 && p.pos[2] <= 10.0));
        }
    }
    assert!(
        dropped.mask > 1000 && dropped.height > 200 && dropped.slope > 500,
        "{dropped:?}"
    );
    assert_eq!(
        kept as u64 + dropped.mask + dropped.height + dropped.slope,
        lay.candidates()
    );
}

#[test]
fn ranks_sort_each_cell_so_thinning_takes_a_prefix() {
    let s = meadow();
    let lay = Layout::of(&s, [0.0, 0.0]);
    let mut cell = Vec::new();
    let mut d = Dropped::default();
    place_cell(&s, &lay, 1, 1, &mut flat, None, &mut cell, &mut d);
    assert!(cell.windows(2).all(|w| w[0].rank <= w[1].rank));
    assert_eq!(keep_share(5.0, 10.0, 50.0), 1.0);
    assert_eq!(keep_share(30.0, 10.0, 50.0), 0.5);
    assert_eq!(keep_share(60.0, 10.0, 50.0), 0.0);
    assert_eq!(keep_share(1e6, 0.0, 0.0), 1.0);
}

#[test]
fn the_value_rule_refuses_what_cannot_be_placed() {
    assert!(check(&meadow()).is_ok());
    let bad = [
        Scatter {
            items: vec![],
            ..meadow()
        },
        Scatter {
            density: 0.0,
            ..meadow()
        },
        Scatter {
            scale_min: 2.0,
            scale_max: 1.0,
            ..meadow()
        },
        Scatter {
            size_x: 5000.0,
            size_z: 5000.0,
            ..meadow()
        },
        Scatter {
            cell_m: 0.5,
            ..meadow()
        },
        Scatter {
            mask_cut: 2.0,
            ..meadow()
        },
        Scatter {
            items: vec![item("a", 0.0)],
            ..meadow()
        },
        Scatter {
            spacing: f32::NAN,
            ..meadow()
        },
    ];
    for b in bad {
        assert!(check(&b).is_err(), "{b:?}");
    }
}

#[test]
fn the_tuft_is_a_valid_mesh_with_two_reduced_levels() {
    let m = grass::tuft();
    assert!(m.validate().is_ok());
    assert_eq!(m.lods.len(), 2);
    assert!(m.lods[1].len() < m.lods[0].len() && m.lods[0].len() < m.indices.len());
    let (lo, hi) = m.bounds().unwrap();
    assert!(lo[1] >= 0.0 && (hi[1] - grass::HEIGHT).abs() < 1e-6);
}
