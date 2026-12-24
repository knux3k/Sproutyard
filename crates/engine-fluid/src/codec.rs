//! Field state as scene text (decision 0719): one string per chunk that holds fluid or flow,
//! `"<chunk>:<base64>"`, the base64 of a canonical stream of unsigned LEB128 numbers. Per
//! cell of the chunk (rows of the chunk, clipped at the field's edge): the number of used
//! slots, then per slot its type id, volume, four outflows and four carries. The same state always gives
//! the same bytes, so the state hash needs no special case.
//!
//! A slot holding dissolved types (package PHY-8) writes its type id plus [`DISSOLVED`] and,
//! after the carries, its dissolved volumes and the parts of a cubic centimetre each still
//! owes, by place; a state without any reads and writes as before.
//!
//! What floating bodies push aside ([`Grid::disp`]) follows the cells, only where there is any:
//! per displaced cell its place in the chunk, counted on from the one before, and the
//! micrometres. The next tick's buoyancy reads it before it is worked out again (decision
//! 0777), so a run restored without it would part from the run it was saved from.
//!
//! Ownership: encoding borrows the grid and returns an owned `String`; decoding writes into
//! the grid it is given.

use crate::grid::{CHUNK, EMPTY, Grid, Slot};
use crate::types::{Consts, MAX_SOLUTES};

/// Added to a slot's type id when dissolved volumes follow (type ids are below 64).
const DISSOLVED: u64 = 256;

/// The most micrometres of head a saved cell may be raised by: a kilometre, past any body.
const MAX_DISP: u64 = 1_000_000_000;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Cells of chunk `c`, in order.
fn chunk_cells(g: &Grid, c: usize) -> impl Iterator<Item = usize> + '_ {
    let ncx = g.chunks_x();
    let (cx, cz) = (c % ncx, c / ncx);
    let (x0, z0) = (cx * CHUNK, cz * CHUNK);
    let (x1, z1) = ((x0 + CHUNK).min(g.nx), (z0 + CHUNK).min(g.nz));
    (z0..z1).flat_map(move |z| (x0..x1).map(move |x| z * g.nx + x))
}

/// The chunk's text, or `None` when it is dry and still.
pub fn encode(g: &Grid, c: usize) -> Option<String> {
    let mut bytes = Vec::new();
    let mut any = false;
    for cell in chunk_cells(g, c) {
        let base = cell * g.layers;
        let used = g.cell_slots(cell).iter().filter(|s| s.kind != EMPTY).count();
        put(&mut bytes, used as u64);
        for i in 0..g.layers {
            let s = g.slots[base + i];
            if s.kind == EMPTY {
                continue;
            }
            any = true;
            let dis = g.dis[base + i];
            let has = dis.iter().any(|d| *d > 0) || g.drem[base + i].iter().any(|q| *q > 0);
            put(&mut bytes, u64::from(s.kind) + if has { DISSOLVED } else { 0 });
            put(&mut bytes, s.vol);
            for f in g.out[base + i] {
                put(&mut bytes, f);
            }
            for r in g.carry[base + i] {
                put(&mut bytes, u64::from(r));
            }
            if has {
                for d in dis {
                    put(&mut bytes, d);
                }
                for q in g.drem[base + i] {
                    put(&mut bytes, u64::from(q));
                }
            }
        }
    }
    let mut next = 0u64;
    for (i, cell) in chunk_cells(g, c).enumerate() {
        if g.disp[cell] > 0 {
            put(&mut bytes, i as u64 - next);
            put(&mut bytes, g.disp[cell].unsigned_abs());
            next = i as u64 + 1;
            any = true;
        }
    }
    any.then(|| format!("{c}:{}", base64(&bytes)))
}

/// Reads one chunk string into the grid (its cells must be dry before). `consts` has one
/// entry per type; a slot naming another type, or dissolving in a type that carries none,
/// is refused.
pub fn decode(g: &mut Grid, text: &str, consts: &[Consts]) -> Result<usize, String> {
    let kinds = consts.len();
    let (head, body) = text.split_once(':').ok_or("a chunk string has no `:`")?;
    let c: usize = head
        .parse()
        .map_err(|_| format!("chunk number `{head}` is not a number"))?;
    if c >= g.awake.len() {
        return Err(format!(
            "chunk {c} is outside the field ({} chunks)",
            g.awake.len()
        ));
    }
    let bytes = unbase64(body).ok_or_else(|| format!("chunk {c} is not base64"))?;
    let mut at = 0usize;
    let cells: Vec<usize> = chunk_cells(g, c).collect();
    for &cell in &cells {
        let used = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))? as usize;
        if used > g.layers {
            return Err(format!(
                "chunk {c}: a cell has {used} layers, the field allows {}",
                g.layers
            ));
        }
        for i in 0..used {
            let raw = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
            let (kind, has) = if raw >= DISSOLVED {
                (raw - DISSOLVED, true)
            } else {
                (raw, false)
            };
            if kind as usize >= kinds {
                return Err(format!("chunk {c}: type {kind} is not in the types file"));
            }
            let vol = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
            let mut o = [0u64; 4];
            for f in &mut o {
                *f = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
            }
            let mut r = [0u32; 4];
            for x in &mut r {
                let v = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
                *x = u32::try_from(v).map_err(|_| format!("chunk {c}: a carry is too large"))?;
            }
            let mut dis = [0u64; MAX_SOLUTES];
            if has {
                let places = consts[kind as usize].solutes;
                for (p, d) in dis.iter_mut().enumerate() {
                    *d = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
                    if *d > 0 && places[p] == EMPTY {
                        return Err(format!(
                            "chunk {c}: type {kind} has nothing dissolved in place {p}"
                        ));
                    }
                }
            }
            let mut owed = [0u32; MAX_SOLUTES];
            if has {
                for q in &mut owed {
                    let v = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
                    *q = u32::try_from(v).map_err(|_| format!("chunk {c}: an owed part is too large"))?;
                }
            }
            g.dis[cell * g.layers + i] = dis;
            g.drem[cell * g.layers + i] = owed;
            g.slots[cell * g.layers + i] = Slot {
                kind: kind as u8,
                vol,
            };
            g.out[cell * g.layers + i] = o;
            g.carry[cell * g.layers + i] = r;
        }
    }
    let mut next = 0u64;
    while at < bytes.len() {
        let skip = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
        let um = get(&bytes, &mut at).ok_or_else(|| format!("chunk {c} ends early"))?;
        let i = next.saturating_add(skip);
        let cell = usize::try_from(i).ok().and_then(|i| cells.get(i));
        let (Some(&cell), 1..=MAX_DISP) = (cell, um) else {
            return Err(format!("chunk {c} has bytes left over"));
        };
        g.load_disp(cell, um as i64);
        next = i + 1;
    }
    Ok(c)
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

pub(crate) fn get(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    for shift in (0..64).step_by(7) {
        let b = *bytes.get(*at)?;
        *at += 1;
        v |= u64::from(b & 0x7f).checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        let digits = c.len() + 1;
        for i in 0..4 {
            if i < digits {
                s.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

pub(crate) fn unbase64(text: &str) -> Option<Vec<u8>> {
    let t = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &ch in t {
        let v = ALPHABET.iter().position(|a| *a == ch)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Types;

    #[test]
    fn round_trips_and_is_canonical() {
        let c = Types::builtin().consts(1.0 / 60.0);
        let mut g = Grid::new(40, 33, 2, 250, 1.0 / 60.0, false);
        g.add(5, 0, 123_456_789, &c);
        g.add(39 + 32 * 40, 0, 7, &c);
        g.out[5 * 2] = [1, 300, 70_000, u64::MAX];
        g.carry[5 * 2] = [0, 65535, 17, 1];
        let texts: Vec<String> = (0..g.awake.len()).filter_map(|i| encode(&g, i)).collect();
        assert_eq!(texts.len(), 2);
        let mut h = Grid::new(40, 33, 2, 250, 1.0 / 60.0, false);
        for t in &texts {
            decode(&mut h, t, &c).unwrap();
        }
        assert!(g.slots == h.slots && g.out == h.out && g.carry == h.carry);
        let again: Vec<String> = (0..h.awake.len()).filter_map(|i| encode(&h, i)).collect();
        assert_eq!(texts, again);
        assert!(decode(&mut h, "0:////", &c).is_err());
        for n in 0..7usize {
            let b: Vec<u8> = (0..n as u8).collect();
            assert_eq!(unbase64(&base64(&b)).unwrap(), b);
        }
    }

    #[test]
    fn dissolved_volumes_round_trip() {
        let t = Types::parse(
            r#"{"format":1,"types":[{"name":"water","density":1000},
            {"name":"dye","density":1100,"dissolves_in":["water"]}]}"#,
        )
        .unwrap();
        let c = t.consts(1.0 / 60.0);
        let mut g = Grid::new(8, 8, 2, 250, 1.0 / 60.0, false);
        g.add(3, 0, 50_000, &c);
        assert_eq!(g.add(3, 1, 1234, &c), 1234);
        g.add(9, 1, 77, &c);
        assert_eq!((g.dis[3 * 2], g.slots[9 * 2].kind), ([1234, 0], 1));
        let text = encode(&g, 0).unwrap();
        let mut h = Grid::new(8, 8, 2, 250, 1.0 / 60.0, false);
        decode(&mut h, &text, &c).unwrap();
        assert!(g.slots == h.slots && g.dis == h.dis);
        assert_eq!(encode(&h, 0).unwrap(), text);
        // Dissolved volume in a type that carries nothing is refused.
        let lone = Types::builtin().consts(1.0 / 60.0);
        let mut k = Grid::new(8, 8, 2, 250, 1.0 / 60.0, false);
        assert!(decode(&mut k, &text, &lone).is_err());
    }
}
