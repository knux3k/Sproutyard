//! Reads the made-for-purpose `shed.step` (tools/cad/make_fixtures.py) and damaged copies of it.

use engine_step::{CadModel, Settings, read};

const SHED: &[u8] = include_bytes!("fixtures/shed.step");

/// Volumes of the twelve solids as OpenCASCADE 7.9 measures them, in file order, mm³.
const VOLUMES: [(&str, f64); 12] = [
    ("1_footing/stone_grey.001", 24256.0),
    ("1_footing/stone_grey.002", 4803.0),
    ("2_frame/wood_oak.001", 7845.5),
    ("2_frame/wood_oak.002", 7845.5),
    ("2_frame/wood_oak.003", 6343.5),
    ("4_roof/felt_blue.001", 17600.0),
    ("4_roof/felt_blue.002", 17600.0),
    ("5_fittings/iron_dark.001", 69.6),
    ("5_fittings/iron_dark.002", 134.0),
    ("5_fittings/iron_dark.003", 50.5),
    ("5_fittings/clay_red.004", 1531.8),
    ("5_fittings/clay_red.005", 1649.3),
];

fn shed() -> CadModel {
    read(SHED, &Settings::default()).unwrap()
}

#[test]
fn every_part_is_read_with_its_path_colour_and_volume() {
    let m = shed();
    assert!(
        m.failed.is_empty(),
        "{:?}",
        m.failed.iter().map(|f| &f.reason).collect::<Vec<_>>()
    );
    let paths: Vec<&str> = m.parts.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths, VOLUMES.map(|v| v.0));
    for (p, (_, v)) in m.parts.iter().zip(VOLUMES) {
        // The mesh lies inside the curved faces it samples, so it is a little small and never
        // larger. The thin torus is curved both ways and loses most: 5 % at the default 20°.
        let ratio = p.volume_mm3 / v;
        assert!(
            (0.94..=1.001).contains(&ratio),
            "{} volume {} against {v}",
            p.path,
            p.volume_mm3
        );
        assert!(p.colour.is_some(), "{} has no colour", p.path);
        assert_eq!(p.positions.len(), p.normals.len());
        assert_eq!(p.indices.len() % 3, 0);
    }
    assert_eq!(m.parts[2].colour, Some([0.55, 0.38, 0.2]));
}

/// Every edge of every part is shared by exactly two triangles once points closer than 0.1 µm
/// are joined: no cracks between faces.
#[test]
fn every_part_is_closed() {
    use std::collections::HashMap;
    for p in shed().parts {
        let key = |i: u32| {
            let v = p.positions[i as usize];
            v.map(|c| (f64::from(c) * 1.0e4).round() as i64)
        };
        let mut weld: HashMap<[i64; 3], u32> = HashMap::new();
        let ids: Vec<u32> = (0..p.positions.len() as u32)
            .map(|i| {
                let n = weld.len() as u32;
                *weld.entry(key(i)).or_insert(n)
            })
            .collect();
        let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
        for t in p.indices.chunks_exact(3) {
            for k in 0..3 {
                let (a, b) = (ids[t[k] as usize], ids[t[(k + 1) % 3] as usize]);
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        let open = edges.values().filter(|&&n| n != 2).count();
        assert_eq!(open, 0, "{} has {open} edges not shared by two triangles", p.path);
    }
}

/// The part's frame is its placement: the beam's grain (local Z) lies along the model's X.
#[test]
fn a_part_keeps_its_frame() {
    let m = shed();
    let beam = &m.parts[2..5]
        .iter()
        .find(|p| p.path.ends_with("003"))
        .unwrap()
        .frame;
    let z = [beam[0][2], beam[1][2], beam[2][2]];
    assert!(
        (z[0] - 1.0).abs() < 1e-9 && z[1].abs() < 1e-9 && z[2].abs() < 1e-9,
        "{z:?}"
    );
    assert!((beam[0][3] + 50.0).abs() < 1e-9 && (beam[2][3] - 114.0).abs() < 1e-9);
}

#[test]
fn the_same_file_gives_the_same_bytes() {
    let (a, b) = (shed(), shed());
    for (p, q) in a.parts.iter().zip(&b.parts) {
        assert_eq!(p.positions, q.positions);
        assert_eq!(p.normals, q.normals);
        assert_eq!(p.indices, q.indices);
    }
}

#[test]
fn normals_follow_the_surface() {
    for p in shed().parts {
        for t in p.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|k| p.positions[t[k] as usize].map(f64::from));
            let n = cross(sub(b, a), sub(c, a));
            for k in 0..3 {
                let v = p.normals[t[k] as usize].map(f64::from);
                assert!(dot(n, v) > 0.0, "{}: a normal faces against its triangle", p.path);
            }
        }
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn text() -> String {
    String::from_utf8(SHED.to_vec()).unwrap()
}

/// Replaces the first match of `find` (up to the next `,` after `upto`) in the shed's text.
fn damaged(find: &str, with: &str) -> Vec<u8> {
    let s = text();
    let at = s.find(find).unwrap();
    let mut out = s[..at].to_string();
    out.push_str(with);
    out.push_str(&s[at + find.len()..]);
    out.into_bytes()
}

/// One part with a broken face is skipped and named; the other eleven load.
fn one_part_fails(bytes: &[u8]) {
    let m = read(bytes, &Settings::default()).unwrap();
    assert_eq!(
        m.parts.len(),
        11,
        "{:?}",
        m.failed.iter().map(|f| &f.reason).collect::<Vec<_>>()
    );
    assert_eq!(m.failed.len(), 1);
    let f = &m.failed[0];
    assert!(VOLUMES.iter().any(|v| v.0 == f.path), "{}", f.path);
    assert!(f.code.starts_with("step."), "{}", f.code);
}

#[test]
fn a_face_pointing_nowhere_costs_its_part_only() {
    let s = text();
    let at = s.find("ADVANCED_FACE('',(#").unwrap() + "ADVANCED_FACE('',(".len();
    let end = at + s[at..].find(')').unwrap();
    let mut b = s[..at].to_string();
    b.push_str("#99999999");
    b.push_str(&s[end..]);
    one_part_fails(b.as_bytes());
}

#[test]
fn a_huge_spline_degree_costs_its_part_only() {
    let s = text();
    let key = "B_SPLINE_SURFACE_WITH_KNOTS('',";
    let at = s.find(key).unwrap() + key.len();
    let mut rest = s[at..].splitn(3, ',');
    let (du, dv) = (rest.next().unwrap(), rest.next().unwrap());
    let b = damaged(&format!("{key}{du},{dv},"), &format!("{key}60000,60000,"));
    one_part_fails(&b);
}

#[test]
fn a_face_on_itself_costs_its_part_only() {
    let s = text();
    let at = s.find(" = ADVANCED_FACE('',(").unwrap();
    let id = &s[s[..at].rfind('#').unwrap()..at];
    let after = at + " = ADVANCED_FACE('',(".len();
    let bound_end = after + s[after..].find(')').unwrap() + 2;
    let surf_end = bound_end + s[bound_end..].find(',').unwrap();
    let mut b = s[..bound_end].to_string();
    b.push_str(id);
    b.push_str(&s[surf_end..]);
    one_part_fails(b.as_bytes());
}

fn refused(bytes: &[u8]) -> &'static str {
    match read(bytes, &Settings::default()) {
        Ok(m) => panic!("read {} parts", m.parts.len()),
        Err(e) => e.code(),
    }
}

#[test]
fn a_cut_short_file_is_an_error() {
    assert_eq!(refused(&SHED[..SHED.len() / 2]), "step.syntax");
}

#[test]
fn a_deep_nest_is_an_error() {
    let mut b = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=FOO(".to_vec();
    b.extend(std::iter::repeat_n(b'(', 20_000));
    b.extend(std::iter::repeat_n(b')', 20_000));
    b.extend(b");\nENDSEC;\nEND-ISO-10303-21;\n");
    assert_eq!(refused(&b), "step.syntax");
}

#[test]
fn other_files_are_errors() {
    assert_eq!(refused(b"solid cube\nendsolid cube\n"), "step.not_step");
    assert_eq!(refused(b""), "step.not_step");
    let noise: Vec<u8> = (0..4096u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    assert_eq!(refused(&noise), "step.not_step");
}

#[test]
fn a_triangle_limit_stops_a_file() {
    let s = Settings {
        max_triangles: 1000,
        ..Settings::default()
    };
    assert_eq!(
        read(SHED, &s).err().map(|e| e.code()),
        Some("step.triangle_limit")
    );
}

#[test]
fn bad_settings_are_errors() {
    let s = Settings {
        chord_mm: -1.0,
        ..Settings::default()
    };
    assert_eq!(read(SHED, &s).err().map(|e| e.code()), Some("step.settings"));
}

#[test]
fn huge_knot_counts_cost_their_part_only() {
    let s = text();
    let key = ".UNSPECIFIED.,.F.,.F.,.F.,(";
    let at = s.find(key).unwrap() + key.len();
    let end = at + s[at..].find(')').unwrap();
    let mut b = s[..at].to_string();
    b.push_str("2000000000,2000000000");
    b.push_str(&s[end..]);
    one_part_fails(b.as_bytes());
}

/// The same shed drawn in inches: every length is 25.4 mm, so every part is 25.4 times larger
/// and still closed.
#[test]
fn inch_parts_are_read_in_millimetres() {
    let mm = "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )";
    let inch = "( CONVERSION_BASED_UNIT('INCH',#9999990) LENGTH_UNIT() NAMED_UNIT(*) )";
    let s = text().replace(mm, inch).replacen(
        "ENDSEC;\nEND-ISO-10303-21;",
        &format!(
            "#9999990 = LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#9999991);\n\
             #9999991 = {mm};\nENDSEC;\nEND-ISO-10303-21;"
        ),
        1,
    );
    let settings = Settings {
        chord_mm: 1.0,
        ..Settings::default()
    };
    let m = read(s.as_bytes(), &settings).unwrap();
    assert!(m.failed.is_empty());
    assert_eq!(m.parts.len(), 12);
    let hollow = m.parts[0].volume_mm3 / (24256.0 * 25.4f64.powi(3));
    assert!((0.999..1.001).contains(&hollow), "{hollow}");
    assert!((m.parts[0].frame[0][3] + 40.0 * 25.4).abs() < 1e-6);
}
