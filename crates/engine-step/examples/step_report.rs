//! Reads a STEP file and prints what it holds: parts, failures, triangles and time.
//! `cargo run --release -p engine-step --example step_report -- <file.step> [chord_mm]`

use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: step_report <file.step> [chord_mm]")?;
    let mut settings = engine_step::Settings::default();
    if let Ok(a) = std::env::var("SMOOTH") {
        settings.smooth_angle_rad = a.parse()?;
    }
    if let Some(c) = args.next() {
        settings.chord_mm = c.parse()?;
    }
    let bytes = std::fs::read(&path)?;
    let start = Instant::now();
    let model = engine_step::read(&bytes, &settings)?;
    let took = start.elapsed();
    let tris: usize = model.parts.iter().map(|p| p.indices.len() / 3).sum();
    let verts: usize = model.parts.iter().map(|p| p.positions.len()).sum();
    // Normals that face away from their triangle's winding: flipped shading.
    let mut against = 0usize;
    let mut visible_against = 0usize;
    for p in &model.parts {
        for t in p.indices.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| p.positions[i as usize]);
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let m = t.iter().fold([0.0f32; 3], |s, &i| {
                let v = p.normals[i as usize];
                [s[0] + v[0], s[1] + v[1], s[2] + v[2]]
            });
            if n[0] * m[0] + n[1] * m[1] + n[2] * m[2] < 0.0 {
                against += 1;
                // Twice the area; a triangle under 0.0001 mm² is far below a pixel, and its
                // winding is within the rounding of f32 positions.
                let a2 = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if a2 > 2.0e-4 {
                    visible_against += 1;
                }
                if std::env::var("AGAINST").is_ok() {
                    let area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0;
                    let l = |u: [f32; 3], v: [f32; 3]| {
                        ((u[0] - v[0]).powi(2) + (u[1] - v[1]).powi(2) + (u[2] - v[2]).powi(2)).sqrt()
                    };
                    let (ab, bc, ca) = (l(a, b), l(b, c), l(c, a));
                    println!(
                        "  against: {} area {area:.6} mm2 edges {ab:.5} {bc:.5} {ca:.5}",
                        p.path
                    );
                }
            }
        }
    }
    println!(
        "{path}: {} parts, {} failed, {tris} triangles, {verts} vertices, {against} triangles against their normals ({visible_against} over 0.0001 mm2), {:.2} s",
        model.parts.len(),
        model.failed.len(),
        took.as_secs_f64()
    );
    // Cracks: edges not shared by exactly two triangles once points within 0.1 um are joined.
    let mut open_parts = 0usize;
    let mut open_edges = 0usize;
    let mut stages: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut odd_names = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut no_colour = 0usize;
    let mut small = 0usize;
    for p in &model.parts {
        let mut weld: std::collections::HashMap<[i64; 3], u32> = std::collections::HashMap::new();
        let ids: Vec<u32> = p
            .positions
            .iter()
            .map(|v| {
                let n = weld.len() as u32;
                *weld
                    .entry(v.map(|c| (f64::from(c) * 1.0e4).round() as i64))
                    .or_insert(n)
            })
            .collect();
        let mut edges: std::collections::HashMap<(u32, u32), i32> = std::collections::HashMap::new();
        for t in p.indices.as_chunks::<3>().0 {
            for k in 0..3 {
                let (a, b) = (ids[t[k] as usize], ids[t[(k + 1) % 3] as usize]);
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        let open = edges.values().filter(|&&n| n != 2).count();
        if open > 0 {
            open_parts += 1;
            open_edges += open;
            if std::env::var("OPEN").is_ok() {
                let once = edges.values().filter(|&&n| n == 1).count();
                let many = edges.values().filter(|&&n| n > 2).count();
                let mut pos = vec![[0.0f32; 3]; weld.len()];
                for (i, &id) in ids.iter().enumerate() {
                    pos[id as usize] = p.positions[i];
                }
                let longest = edges
                    .iter()
                    .filter(|(_, n)| **n != 2)
                    .map(|((a, b), _)| {
                        let (u, v) = (pos[*a as usize], pos[*b as usize]);
                        ((u[0] - v[0]).powi(2) + (u[1] - v[1]).powi(2) + (u[2] - v[2]).powi(2)).sqrt()
                    })
                    .fold(0.0f32, f32::max);
                println!(
                    "  open: {} {open} edges ({once} once, {many} more than twice, longest {longest:.4} mm)",
                    p.path
                );
            }
        }
        let (stage, name) = p.path.split_once('/').unwrap_or(("", &p.path));
        *stages.entry(stage).or_insert(0) += 1;
        let ok = name
            .split_once('.')
            .is_some_and(|(m, n)| !m.is_empty() && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
        if !ok || name.contains('/') {
            odd_names.push(p.path.clone());
        }
        if !seen.insert(p.path.as_str()) {
            odd_names.push(format!("{} (twice)", p.path));
        }
        no_colour += usize::from(p.colour.is_none());
        small += usize::from(p.volume_mm3 <= 0.0);
    }
    println!("  stages {stages:?}");
    println!(
        "  cracks: {open_edges} open edges in {open_parts} parts; {} odd or repeated names; {no_colour} without colour; {small} with volume <= 0",
        odd_names.len()
    );
    for n in odd_names.iter().take(8) {
        println!("  name: {n}");
    }
    if std::env::var("VOLUMES").is_ok() {
        for p in &model.parts {
            println!("VOL {} {:.4}", p.path, p.volume_mm3);
        }
    }
    for p in model.parts.iter().take(4) {
        println!(
            "  {} colour {:?} volume {:.1} mm3",
            p.path, p.colour, p.volume_mm3
        );
    }
    for f in model.failed.iter().take(40) {
        println!("  failed {}: {} ({})", f.path, f.reason, f.code);
    }
    Ok(())
}
