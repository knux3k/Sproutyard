//! The finished grid as scene text (decision 0423): one string per block of [`BLOCK`] rows,
//! `"<block>:<base64>"`. The base64 holds, for each quantity in grid order and each cell of
//! the block in row order, the zigzag LEB128 of the difference from the cell before (the
//! first cell from 0). Neighbouring cells are close, so most numbers take one byte. The same
//! grid always gives the same bytes, so the state hash needs no special case.
//!
//! Ownership: encoding borrows the cells and returns an owned `String`; decoding writes into
//! the cells it is lent.

use crate::Cell;

/// Rows per string.
pub const BLOCK: usize = 16;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn put(out: &mut Vec<u8>, v: i64) {
    // Zigzag: small negatives become small unsigned numbers.
    let mut u = ((v << 1) ^ (v >> 63)) as u64;
    loop {
        let b = (u & 0x7f) as u8;
        u >>= 7;
        if u == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn get(bytes: &[u8], at: &mut usize) -> Result<i64, String> {
    let mut u: u64 = 0;
    let mut shift = 0;
    loop {
        let b = *bytes.get(*at).ok_or("the text ends early")?;
        *at += 1;
        if shift > 63 {
            return Err("a number is too long".into());
        }
        u |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok((u >> 1) as i64 ^ -((u & 1) as i64));
        }
        shift += 7;
    }
}

fn base64(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        let take = c.len() + 1;
        for i in 0..4 {
            if i < take {
                s.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn unbase64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for ch in text.bytes() {
        if ch == b'=' {
            break;
        }
        let v = ALPHABET
            .iter()
            .position(|a| *a == ch)
            .ok_or("a character outside base64")? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// Block `b` of a grid `nx` cells wide.
pub fn encode(cells: &[Cell], nx: usize, b: usize) -> String {
    let from = (b * BLOCK * nx).min(cells.len());
    let to = ((b + 1) * BLOCK * nx).min(cells.len());
    let mut bytes = Vec::with_capacity((to - from) * 6);
    for q in 0..6 {
        let mut last = 0i64;
        for c in &cells[from..to] {
            let v = i64::from(c[q]);
            put(&mut bytes, v - last);
            last = v;
        }
    }
    format!("{b}:{}", base64(&bytes))
}

/// Writes one block's text into `cells`. Returns the block number.
pub fn decode(cells: &mut [Cell], nx: usize, text: &str) -> Result<usize, String> {
    let (head, body) = text.split_once(':').ok_or("no `<block>:` in front")?;
    let b: usize = head
        .parse()
        .map_err(|_| format!("`{head}` is not a block number"))?;
    let from = b.saturating_mul(BLOCK).saturating_mul(nx);
    if from >= cells.len() {
        return Err(format!("block {b} is outside the grid"));
    }
    let to = ((b + 1) * BLOCK * nx).min(cells.len());
    let bytes = unbase64(body)?;
    let mut at = 0;
    for q in 0..6 {
        let mut last = 0i64;
        for c in &mut cells[from..to] {
            last += get(&bytes, &mut at)?;
            c[q] = i32::try_from(last).map_err(|_| "a value is outside 32 bits")?;
        }
    }
    if at != bytes.len() {
        return Err("extra bytes after the block".into());
    }
    Ok(b)
}

/// Block `b` of one value per cell (a grid `nx` cells wide), in the same form as [`encode`]:
/// for the warmth a game holds (WLD-22, decision 0801).
pub fn encode_one(values: &[i32], nx: usize, b: usize) -> String {
    let from = (b * BLOCK * nx).min(values.len());
    let to = ((b + 1) * BLOCK * nx).min(values.len());
    let mut bytes = Vec::with_capacity(to - from);
    let mut last = 0i64;
    for v in &values[from..to] {
        put(&mut bytes, i64::from(*v) - last);
        last = i64::from(*v);
    }
    format!("{b}:{}", base64(&bytes))
}

/// Writes one block of [`encode_one`] into `values`. Returns the block number.
pub fn decode_one(values: &mut [i32], nx: usize, text: &str) -> Result<usize, String> {
    let (head, body) = text.split_once(':').ok_or("no `<block>:` in front")?;
    let b: usize = head
        .parse()
        .map_err(|_| format!("`{head}` is not a block number"))?;
    let from = b.saturating_mul(BLOCK).saturating_mul(nx);
    if from >= values.len() {
        return Err(format!("block {b} is outside the grid"));
    }
    let to = ((b + 1) * BLOCK * nx).min(values.len());
    let bytes = unbase64(body)?;
    let mut at = 0;
    let mut last = 0i64;
    for v in &mut values[from..to] {
        last += get(&bytes, &mut at)?;
        *v = i32::try_from(last).map_err(|_| "a value is outside 32 bits")?;
    }
    if at != bytes.len() {
        return Err("extra bytes after the block".into());
    }
    Ok(b)
}

/// Block `b` of one `u64` per cell (counted water, WLD-23, decision 0802), in the same form as
/// [`encode_one`]; differences wrap, so every `u64` reads back.
pub fn encode_u64(values: &[u64], nx: usize, b: usize) -> String {
    let from = (b * BLOCK * nx).min(values.len());
    let to = ((b + 1) * BLOCK * nx).min(values.len());
    let mut bytes = Vec::with_capacity((to - from) * 2);
    let mut last = 0u64;
    for v in &values[from..to] {
        put(&mut bytes, v.wrapping_sub(last) as i64);
        last = *v;
    }
    format!("{b}:{}", base64(&bytes))
}

/// Writes one block of [`encode_u64`] into `values`. Returns the block number.
pub fn decode_u64(values: &mut [u64], nx: usize, text: &str) -> Result<usize, String> {
    let (head, body) = text.split_once(':').ok_or("no `<block>:` in front")?;
    let b: usize = head
        .parse()
        .map_err(|_| format!("`{head}` is not a block number"))?;
    let from = b.saturating_mul(BLOCK).saturating_mul(nx);
    if from >= values.len() {
        return Err(format!("block {b} is outside the grid"));
    }
    let to = ((b + 1) * BLOCK * nx).min(values.len());
    let bytes = unbase64(body)?;
    let mut at = 0;
    let mut last = 0u64;
    for v in &mut values[from..to] {
        last = last.wrapping_add(get(&bytes, &mut at)? as u64);
        *v = last;
    }
    if at != bytes.len() {
        return Err("extra bytes after the block".into());
    }
    Ok(b)
}

/// Blocks of a grid `nz` rows high.
pub fn blocks(nz: usize) -> usize {
    nz.div_ceil(BLOCK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_read_back_bit_for_bit() {
        let (nx, nz) = (7, 37);
        let cells: Vec<Cell> = (0..nx * nz)
            .map(|i| {
                let i = i as i32;
                [i * 13 - 400, -i, 1000 - i, i * i, -2_000_000_000 + i, 7]
            })
            .collect();
        let mut back = vec![[0; 6]; nx * nz];
        for b in 0..blocks(nz) {
            let t = encode(&cells, nx, b);
            assert_eq!(decode(&mut back, nx, &t).unwrap(), b);
        }
        assert_eq!(back, cells);
        assert!(decode(&mut back, nx, "9:AAAA").is_err());
        assert!(decode(&mut back, nx, "0:!!").is_err());
    }

    #[test]
    fn one_value_blocks_read_back_bit_for_bit() {
        let (nx, nz) = (5, 33);
        let values: Vec<i32> = (0..nx * nz).map(|i| (i as i32 - 80) * 37).collect();
        let mut back = vec![0; nx * nz];
        for b in 0..blocks(nz) {
            assert_eq!(decode_one(&mut back, nx, &encode_one(&values, nx, b)).unwrap(), b);
        }
        assert_eq!(back, values);
        assert!(decode_one(&mut back, nx, "7:AAAA").is_err());
    }

    #[test]
    fn counted_blocks_read_back_bit_for_bit() {
        let nx = 5;
        let v: Vec<u64> = (0..nx * 20)
            .map(|i| {
                if i % 7 == 0 {
                    u64::MAX - i as u64
                } else {
                    (i * i * 1_000_003) as u64
                }
            })
            .collect();
        let mut back = vec![0u64; v.len()];
        for b in 0..blocks(20) {
            assert_eq!(decode_u64(&mut back, nx, &encode_u64(&v, nx, b)).unwrap(), b);
        }
        assert_eq!(back, v);
    }
}
