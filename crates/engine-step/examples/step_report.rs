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
    for p in &model.parts {
        for t in p.indices.chunks_exact(3) {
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
                if std::env::var("AGAINST").is_ok() {
                    let area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0;
                    println!("  against: {} area {area:.6} mm2", p.path);
                }
            }
        }
    }
    println!(
        "{path}: {} parts, {} failed, {tris} triangles, {verts} vertices, {against} triangles against their normals, {:.2} s",
        model.parts.len(),
        model.failed.len(),
        took.as_secs_f64()
    );
    for p in model.parts.iter().take(4) {
        println!(
            "  {} colour {:?} volume {:.1} mm3",
            p.path, p.colour, p.volume_mm3
        );
    }
    for f in model.failed.iter().take(8) {
        println!("  failed {}: {} ({})", f.path, f.reason, f.code);
    }
    Ok(())
}
