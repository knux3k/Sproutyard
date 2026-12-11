//! Edited blocks as scene text (decision 0428): `"<block>:<base64>"`, one string per block
//! of [`BLOCK`] x [`BLOCK`] vertices that differs from the source. The bytes are unsigned
//! LEB128 numbers: for heights, then for each of the four weights, pairs of (vertices
//! skipped, zigzag difference from the source) until the block ends, closed by a skip that
//! reaches the end. The same grid always gives the same bytes, so the state hash needs no
//! special case.
//!
//! Ownership: encoding borrows the grid and returns an owned `String`; decoding writes into
//! the grid it is given.

use crate::grid::{BLOCK, Grid};
use std::collections::BTreeMap;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Vertex indices of block `b`, in order (rows of the block, clipped at the grid's edge).
fn block_vertices(g: &Grid, b: usize) -> impl Iterator<Item = usize> + '_ {
    let nbx = g.blocks_x();
    let (bx, bz) = (b % nbx, b / nbx);
    let (x0, z0) = (bx * BLOCK, bz * BLOCK);
    let (x1, z1) = ((x0 + BLOCK).min(g.vx()), (z0 + BLOCK).min(g.vz()));
    let vx = g.vx();
    (z0..z1).flat_map(move |z| (x0..x1).map(move |x| z * vx + x))
}

/// The blocks a vertex rectangle (inclusive) touches.
pub fn blocks_of(g: &Grid, x0: usize, z0: usize, x1: usize, z1: usize) -> Vec<usize> {
    let nbx = g.blocks_x();
    let mut out = Vec::new();
    for bz in z0 / BLOCK..=z1 / BLOCK {
        for bx in x0 / BLOCK..=x1 / BLOCK {
            out.push(bz * nbx + bx);
        }
    }
    out
}

pub(crate) fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

pub(crate) fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

pub(crate) fn put(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

pub(crate) fn get(bytes: &[u8], at: &mut usize) -> Result<u64, String> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *bytes.get(*at).ok_or("an edit string ends inside a number")?;
        *at += 1;
        v |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err("an edit string has a number longer than 64 bits".into())
}

/// One channel as skip/difference pairs: `diff(i)` is the difference at vertex `i`.
fn put_channel(out: &mut Vec<u8>, vertices: &[usize], diff: impl Fn(usize) -> i64) -> bool {
    let mut skip = 0u64;
    let mut any = false;
    for &v in vertices {
        let d = diff(v);
        if d == 0 {
            skip += 1;
            continue;
        }
        any = true;
        put(out, skip);
        put(out, zigzag(d));
        skip = 0;
    }
    put(out, skip);
    any
}

/// The block's text, or `None` when it equals the source.
pub fn encode(g: &Grid, b: usize) -> Option<String> {
    let verts: Vec<usize> = block_vertices(g, b).collect();
    let mut bytes = Vec::new();
    let mut any = put_channel(&mut bytes, &verts, |v| {
        i64::from(g.heights[v]) - i64::from(g.base_heights[v])
    });
    for k in 0..4 {
        any |= put_channel(&mut bytes, &verts, |v| {
            i64::from(g.weights[v][k]) - i64::from(g.base_weights[v][k])
        });
    }
    any.then(|| format!("{b}:{}", base64(&bytes)))
}

/// Writes the strings of `blocks` (re-encoded from the grid) into `list`, which is kept in
/// block order, and into the module's `mirror` of it: a block back at its source leaves
/// both. Only touched blocks are encoded, so an edit costs what it touched.
pub fn sync(g: &Grid, blocks: &[usize], list: &mut Vec<String>, mirror: &mut BTreeMap<usize, String>) {
    for &b in blocks {
        let text = encode(g, b);
        let prefix = format!("{b}:");
        let at = list.iter().position(|x| x.starts_with(&prefix));
        match (text, at) {
            (Some(text), Some(i)) => {
                if list[i] != text {
                    list[i].clone_from(&text);
                }
                mirror.insert(b, text);
            }
            (Some(text), None) => {
                // Kept in block order, as the mirror is.
                let i = mirror.range(..b).count();
                list.insert(i, text.clone()); // one copy in the scene, one in the mirror
                mirror.insert(b, text);
            }
            (None, Some(i)) => {
                list.remove(i);
                mirror.remove(&b);
            }
            (None, None) => {}
        }
    }
}

/// Reads one block string into the grid, on top of the source already in it.
pub fn decode(g: &mut Grid, text: &str) -> Result<usize, String> {
    let (head, body) = text.split_once(':').ok_or("an edit string has no `:`")?;
    let b: usize = head
        .parse()
        .map_err(|_| format!("block number `{head}` is not a number"))?;
    if b >= g.blocks_x() * g.blocks_z() {
        return Err(format!(
            "edit block {b} is outside the terrain ({} blocks)",
            g.blocks_x() * g.blocks_z()
        ));
    }
    let bytes = unbase64(body)?;
    let verts: Vec<usize> = block_vertices(g, b).collect();
    let mut at = 0;
    for channel in 0..5 {
        let mut pos = 0usize;
        loop {
            let skip = get(&bytes, &mut at)? as usize;
            pos = pos.saturating_add(skip);
            if pos >= verts.len() {
                break;
            }
            let d = unzigzag(get(&bytes, &mut at)?);
            let v = verts[pos];
            if channel == 0 {
                let h = i64::from(g.base_heights[v]) + d;
                g.heights[v] = u16::try_from(h).map_err(|_| format!("edit block {b} holds height {h}"))?;
            } else {
                let k = channel - 1;
                let w = i64::from(g.base_weights[v][k]) + d;
                g.weights[v][k] = u8::try_from(w).map_err(|_| format!("edit block {b} holds weight {w}"))?;
            }
            pos += 1;
        }
    }
    if at != bytes.len() {
        return Err(format!("edit block {b} has bytes after its end"));
    }
    Ok(b)
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                out.push(ALPHABET[((n >> (18 - 6 * k)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub(crate) fn unbase64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in text.bytes() {
        if ch == b'=' {
            break;
        }
        let v = ALPHABET
            .iter()
            .position(|&a| a == ch)
            .ok_or_else(|| format!("`{}` is not a base64 character", ch as char))?;
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;

    fn grid(columns: usize, rows: usize) -> Grid {
        let n = (columns + 1) * (rows + 1);
        Grid {
            columns,
            rows,
            cell_mm: 1000,
            step_mm: 1,
            heights: vec![500; n],
            weights: vec![[255, 0, 0, 0]; n],
            base_heights: vec![500; n],
            base_weights: vec![[255, 0, 0, 0]; n],
        }
    }

    #[test]
    fn blocks_round_trip_and_unchanged_blocks_are_none() {
        let mut g = grid(100, 70);
        assert_eq!(encode(&g, 0), None);
        g.heights[3] = 900;
        g.heights[101 * 66 + 99] = 2;
        g.weights[101 * 66 + 99] = [0, 0, 255, 0];
        let texts: Vec<String> = (0..4).filter_map(|b| encode(&g, b)).collect();
        assert_eq!(texts.len(), 2);
        assert!(texts[0].starts_with("0:"));
        let mut h = grid(100, 70);
        for t in &texts {
            decode(&mut h, t).unwrap();
        }
        assert_eq!(h.heights, g.heights);
        assert_eq!(h.weights, g.weights);
        assert!(decode(&mut h, "9:AA").is_err());
        assert!(decode(&mut h, "0:!").is_err());
        assert_eq!(unbase64(&base64(b"terrain")).unwrap(), b"terrain");
        assert_eq!(blocks_of(&g, 60, 60, 70, 70), vec![0, 1, 2, 3]);
    }
}
