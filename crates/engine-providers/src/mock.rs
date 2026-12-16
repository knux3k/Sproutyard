//! The mock provider: offline, free and deterministic. The output depends only on the model
//! name and the request, byte for byte on every platform (integer arithmetic only), so tests
//! and examples can use generated content without a network or a key.
//!
//! - Language: a short reply naming the model and a digest of the prompt, then the prompt's
//!   first line. A request with an `answer` schema gets one JSON object that fits it, every
//!   value picked from the digest (decision 0665).
//! - Image: a two-color checkerboard PNG at the requested size; colors and cell size come
//!   from the digest. A model whose name starts with `mock-sprite` draws a checkered subject
//!   on a plain background with uneven padding instead, the shape image providers give for a
//!   sprite (decision 0554).
//! - 3D: a GLB box; proportions and color come from the digest. A model whose name starts
//!   with `mock-figure` makes a body that floats above its origin, off center, with a nose on
//!   its +X side, the shape 3D providers give before measuring and placing (decision 0554).
//!   A request for a rig gets a skinned humanoid box figure instead ([`crate::rigged`],
//!   decision 0459).

use crate::{Ctx, Generated, Kind, Output, Provider, ProviderInfo, Request, Usage, glb, sha256, sha256_hex};
use engine_core::Errors;

pub struct Mock;

static INFO: ProviderInfo = ProviderInfo {
    name: "mock",
    title: "Mock (offline, deterministic)",
    kinds: &[Kind::Language, Kind::Image, Kind::Model3d],
    key_env: None,
    network: false,
    default_models: &[
        (Kind::Language, "mock-text"),
        (Kind::Image, "mock-image"),
        (Kind::Model3d, "mock-model"),
    ],
    verified: true,
    rigging: true,
    notes: "Default for every kind. Free, needs no key or network; any model name is accepted and changes the output.",
};

/// An object that fits `schema` (the subset `TextRequest::answer` names), each property's
/// value from one byte of the digest: an enum member, an integer in range, a boolean, or
/// `text` cut to the property's `maxLength`. Properties in name order (a JSON object's keys
/// are kept sorted), so the bytes are the same on every platform.
fn answer_for(d: &[u8; 32], schema: &serde_json::Value, text: &str) -> serde_json::Value {
    use serde_json::{Map, Value};
    let mut out = Map::new();
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return Value::Object(out);
    };
    for (i, (name, p)) in props.iter().enumerate() {
        let b = i64::from(d[i % d.len()]);
        let value = if let Some(list) = p.get("enum").and_then(Value::as_array).filter(|l| !l.is_empty()) {
            list[(b as usize) % list.len()].clone()
        } else {
            match p.get("type").and_then(Value::as_str) {
                Some("integer") => {
                    let lo = p.get("minimum").and_then(Value::as_i64).unwrap_or(0);
                    let hi = p
                        .get("maximum")
                        .and_then(Value::as_i64)
                        .unwrap_or(lo + 255)
                        .max(lo);
                    // The span as i128: a range of the whole i64 must not overflow.
                    let span = i128::from(hi) - i128::from(lo) + 1;
                    let v = i128::from(lo) + i128::from(b) % span;
                    Value::from(i64::try_from(v).unwrap_or(lo))
                }
                Some("boolean") => Value::Bool(b % 2 == 1),
                _ => {
                    let max = p.get("maxLength").and_then(Value::as_u64).unwrap_or(120) as usize;
                    Value::String(text.chars().take(max).collect())
                }
            }
        };
        out.insert(name.clone(), value);
    }
    Value::Object(out)
}

/// The digest that drives every mock output.
fn digest(model: &str, kind: Kind, text: &str) -> [u8; 32] {
    sha256(format!("{model}\n{}\n{text}", kind.as_str()).as_bytes())
}

/// A plain light background with a dark checkered rectangle on it (colours from the digest),
/// padded 6 to 25 percent on each side by different amounts. Integer arithmetic only.
fn sprite_png(d: &[u8; 32], w: u32, h: u32) -> Vec<u8> {
    // A light background and a dark subject: every subject pixel differs from the key colour
    // by at least 112 in each channel, so a cut-out keeps it fully opaque.
    let bg = [192 + d[0] / 4, 192 + d[1] / 4, 192 + d[2] / 4, 255];
    let a = [d[0] / 4, d[1] / 4, d[2] / 4, 255];
    let b = [80 - d[0] / 4, 80 - d[1] / 4, 80 - d[2] / 4, 255];
    let pad = |v: u8, n: u32| n * (6 + u32::from(v) % 20) / 100;
    let (x0, x1) = (pad(d[7], w), w - pad(d[8], w));
    let (y0, y1) = (pad(d[9], h), h - pad(d[10], h));
    let cell = 4 + u32::from(d[6]) % 13;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = if !(x0..x1).contains(&x) || !(y0..y1).contains(&y) {
                bg
            } else if ((x / cell) + (y / cell)).is_multiple_of(2) {
                a
            } else {
                b
            };
            rgba.extend_from_slice(&c);
        }
    }
    engine_assets::encode_png(w, h, &rgba)
}

/// A body lifted 0.2 to 0.5 m above the origin and moved off center, and a nose on its +X
/// side, all sizes from the digest.
fn figure(d: &[u8; 32]) -> [glb::BoxPart; 2] {
    let f = |i: usize, lo: f32, span: f32| lo + f32::from(d[i]) * (span / 255.0);
    let half = [f(0, 0.25, 0.25), f(1, 0.4, 0.4), f(2, 0.2, 0.2)];
    let lift = f(6, 0.2, 0.3);
    let center = [f(7, -0.5, 1.0), lift + half[1], f(8, -0.5, 1.0)];
    let nose_half = [half[0] * 0.3, half[1] * 0.15, half[2] * 0.3];
    let nose = [
        center[0] + half[0] + nose_half[0],
        center[1] + half[1] * 0.5,
        center[2],
    ];
    [
        glb::BoxPart { center, half },
        glb::BoxPart {
            center: nose,
            half: nose_half,
        },
    ]
}

impl Provider for Mock {
    fn info(&self) -> &'static ProviderInfo {
        &INFO
    }

    fn estimate_usd(&self, _: &str, _: &Request) -> f64 {
        0.0
    }

    fn run(&self, ctx: &Ctx, request: &Request) -> Result<Generated, Errors> {
        let model = ctx.model;
        Ok(match request {
            Request::Text(t) => {
                let input = format!("{}\n{}", t.system.as_deref().unwrap_or(""), t.prompt);
                let tag = &sha256_hex(input.as_bytes())[..12];
                let first = t.prompt.lines().next().unwrap_or("").trim();
                let first: String = first.chars().take(120).collect();
                let reply = match &t.answer {
                    Some(schema) => {
                        let d = digest(model, Kind::Language, &input);
                        answer_for(&d, schema, &format!("[{model}] {tag}: {first}")).to_string()
                    }
                    None => format!("[{model}] reply {tag}: {first}"),
                };
                // Rough counts: words, so they stay integers and platform independent.
                let usage = Usage {
                    input_tokens: input.split_whitespace().count() as u64,
                    output_tokens: reply.split_whitespace().count() as u64,
                };
                Generated {
                    output: Output::Text(reply),
                    cost_usd: 0.0,
                    usage: Some(usage),
                }
            }
            Request::Image(i) if model.starts_with("mock-sprite") => {
                let d = digest(model, Kind::Image, &i.prompt);
                Generated {
                    output: Output::Image(sprite_png(&d, i.width, i.height)),
                    cost_usd: 0.0,
                    usage: None,
                }
            }
            Request::Image(i) => {
                let d = digest(model, Kind::Image, &i.prompt);
                let a = [d[0], d[1], d[2], 255];
                let b = [d[3], d[4], d[5], 255];
                let cell = 4 + (d[6] as u32 % 29);
                let mut rgba = Vec::with_capacity((i.width * i.height * 4) as usize);
                for y in 0..i.height {
                    for x in 0..i.width {
                        let c = if ((x / cell) + (y / cell)).is_multiple_of(2) {
                            a
                        } else {
                            b
                        };
                        rgba.extend_from_slice(&c);
                    }
                }
                Generated {
                    output: Output::Image(engine_assets::encode_png(i.width, i.height, &rgba)),
                    cost_usd: 0.0,
                    usage: None,
                }
            }
            Request::Model(m) => {
                let mut text = format!(
                    "{}\n{}",
                    m.prompt.as_deref().unwrap_or(""),
                    m.image_url.as_deref().unwrap_or("")
                );
                // Only present when a local image is given, so text and URL requests keep
                // their pinned output.
                if let Some(png) = &m.image_png {
                    text.push_str("\nimage:");
                    text.push_str(&sha256_hex(png));
                }
                if m.rig {
                    // Only present when a rig is asked for, so other requests keep their
                    // pinned output.
                    text.push_str("\nrig");
                }
                let d = digest(model, Kind::Model3d, &text);
                if m.rig {
                    let color = [d[3] as f32 / 255.0, d[4] as f32 / 255.0, d[5] as f32 / 255.0, 1.0];
                    let name = format!("mock-{}", &sha256_hex(text.as_bytes())[..8]);
                    let leg = 0.85 + f32::from(d[9]) * (0.3 / 255.0);
                    return Ok(Generated {
                        output: Output::Model(crate::rigged::rigged_glb(leg, color, &name)),
                        cost_usd: 0.0,
                        usage: None,
                    });
                }
                if model.starts_with("mock-figure") {
                    let color = [d[3] as f32 / 255.0, d[4] as f32 / 255.0, d[5] as f32 / 255.0, 1.0];
                    let name = format!("mock-{}", &sha256_hex(text.as_bytes())[..8]);
                    return Ok(Generated {
                        output: Output::Model(glb::boxes_glb(&figure(&d), color, &name)),
                        cost_usd: 0.0,
                        usage: None,
                    });
                }
                // Half extents 0.25 to 1.0 m in 1/256 steps; color channels from bytes.
                let half = [0, 1, 2].map(|i| 0.25 + (d[i] as f32) * (0.75 / 255.0));
                let color = [d[3] as f32 / 255.0, d[4] as f32 / 255.0, d[5] as f32 / 255.0, 1.0];
                let name = format!("mock-{}", &sha256_hex(text.as_bytes())[..8]);
                Generated {
                    output: Output::Model(glb::box_glb(half, color, &name)),
                    cost_usd: 0.0,
                    usage: None,
                }
            }
        })
    }
}
