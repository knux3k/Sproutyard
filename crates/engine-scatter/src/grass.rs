//! The built-in grass tuft and the sway shader (decision 0432).
//!
//! Ownership: [`tuft`] returns an owned mesh that the module moves into `GameMeshes`; the
//! shader source is a `&'static str` stored once in `GameShaders`.

use engine_core::mesh::GameMesh;

/// Game mesh name of the tuft (`mesh:scatter/grass` in an item's `asset`).
pub const MESH: &str = "scatter/grass";
/// Height of the tuft at scale 1, metres.
pub const HEIGHT: f32 = 0.5;
/// Name of the sway shader in `GameShaders`.
pub const SHADER: &str = "engine/scatter-sway";

/// Blades of the tuft: (turn in degrees, lean outward in metres, height share, half width).
/// A fixed table, so the mesh is the same bytes everywhere without trigonometry at load.
const BLADES: [(f32, f32, f32, f32); 7] = [
    (0.0, 0.10, 1.00, 0.020),
    (103.0, 0.12, 0.85, 0.018),
    (205.0, 0.09, 0.92, 0.022),
    (290.0, 0.13, 0.78, 0.017),
    (52.0, 0.06, 0.70, 0.020),
    (154.0, 0.07, 0.95, 0.019),
    (250.0, 0.05, 0.66, 0.021),
];

/// Rows of vertices up a blade (the last is the tip, one vertex).
const ROWS: usize = 4;

/// Seven tapered blades leaning out from the centre, both faces as triangles so the standard
/// shader draws them from either side; vertex colours from a dark base to a light tip. The
/// reduced levels keep the first four, then the first two blades.
pub fn tuft() -> GameMesh {
    let mut m = GameMesh::default();
    let mut blade_tris: Vec<Vec<u32>> = Vec::with_capacity(BLADES.len());
    for &(turn, lean, tall, half) in &BLADES {
        let a = turn.to_radians();
        let (sin, cos) = (libm::sinf(a), libm::cosf(a));
        // Out is the way the blade leans; side is across it.
        let (out, side) = ([cos, sin], [-sin, cos]);
        let first = m.positions.len() as u32;
        let height = HEIGHT * tall;
        for r in 0..ROWS {
            let t = r as f32 / (ROWS - 1) as f32;
            // The lean grows with the square of the height share: a blade curves outward.
            let o = lean * t * t;
            let y = height * t;
            let w = half * (1.0 - t);
            let shade = 0.35 + 0.65 * t;
            let color = [0.16 * shade + 0.04, 0.42 * shade + 0.08, 0.08 * shade + 0.02, 1.0];
            let normal = [out[0] * 0.4, 0.9, out[1] * 0.4];
            if r + 1 == ROWS {
                m.positions.push([out[0] * o, y, out[1] * o]);
                m.normals.push(normal);
                m.uvs.push([0.5, 1.0]);
                m.colors.push(color);
            } else {
                for s in [-1.0f32, 1.0] {
                    m.positions
                        .push([out[0] * o + side[0] * w * s, y, out[1] * o + side[1] * w * s]);
                    m.normals.push(normal);
                    m.uvs.push([0.5 + 0.5 * s, t]);
                    m.colors.push(color);
                }
            }
        }
        let mut tris = Vec::new();
        for r in 0..ROWS - 2 {
            let a = first + 2 * r as u32;
            let (b, c, d) = (a + 1, a + 2, a + 3);
            tris.extend_from_slice(&[a, b, d, a, d, c]);
        }
        let a = first + 2 * (ROWS - 2) as u32;
        tris.extend_from_slice(&[a, a + 1, a + 2]);
        // The back face: the same triangles wound the other way.
        let back: Vec<u32> = tris.chunks(3).flat_map(|t| [t[0], t[2], t[1]]).collect();
        tris.extend(back);
        blade_tris.push(tris);
    }
    m.indices = blade_tris.iter().flatten().copied().collect();
    m.lods = vec![
        blade_tris[..4].iter().flatten().copied().collect(),
        blade_tris[..2].iter().flatten().copied().collect(),
    ];
    m
}

/// Bends a copy along the wind (decision 0432). Material numbers: `params[0]` is the wind
/// direction and speed in m/s, `params[1].x` its gustiness and `.y` the item's sway. A copy's
/// value is its base point and height. The gust is `Wind::at`'s, at the copy's base.
pub const SHADER_SOURCE: &str = r#"
fn vertex(v: ptr<function, Vertex>) {
    let base = (*v).value.xyz;
    let h = max((*v).value.w, 0.001);
    let f = clamp(((*v).position.y - base.y) / h, 0.0, 1.0);
    let t = (*v).time % 6283.185;
    let a = sin(0.9 * t + 0.13 * base.x + 0.07 * base.z);
    let b = sin(0.33 * t + 0.21 * base.z - 0.09 * base.x + 1.7);
    let speed = game.params[0].w * (1.0 + game.params[1].x * 0.5 * (a + b));
    let flutter = 1.0 + 0.15 * sin(2.7 * t + 1.3 * base.x + 1.9 * base.z);
    let lean = min(game.params[1].y * speed * 0.1 * flutter, 0.9);
    let off = lean * f * f * h;
    let dir = game.params[0].xyz;
    // Lower the tip as it bends, so the blade keeps about its length.
    (*v).position = (*v).position + vec3<f32>(dir.x * off, dir.y * off - 0.5 * off * off / h, dir.z * off);
}
"#;
