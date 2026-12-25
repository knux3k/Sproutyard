//! Layered images (Photoshop `.psd` and `.psb`): the merged picture the file stores beside its
//! layers, as Unity reads it (decision 0545). Layers themselves are not read.
//!
//! Read: RGB and grayscale, 8 and 16 bits per channel, raw or PackBits (RLE) image data, with
//! the first extra channel as alpha. Refused with a reason: other colour modes, 1 and 32 bits
//! per channel, and zip-compressed image data (Photoshop does not write it for the merged
//! picture). A file saved without "maximize compatibility" stores a blank merged picture; the
//! importer says so when every pixel is the same.
//!
//! Ownership, for a C reader: [`decode`] borrows the file bytes and returns an owned RGBA
//! buffer; the planar channels are read into one scratch vector freed on return.

/// Largest merged picture read, in pixels (16384 x 16384).
const MAX_PIXELS: u64 = 1 << 28;

/// Most channels the format allows.
const MAX_CHANNELS: usize = 56;

/// A decoded merged picture: RGBA, 8 bits per channel, rows from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// True when every pixel is the same colour (often a file saved without compatibility).
    pub uniform: bool,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or("the file ends early")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    /// An error unless `n` bytes are left: asked before memory is set aside for them.
    fn need(&self, n: u64) -> Result<(), String> {
        if n > (self.b.len() - self.at) as u64 {
            return Err("the file ends early".into());
        }
        Ok(())
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let s = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(s);
        Ok(u64::from_be_bytes(a))
    }
    fn skip_block(&mut self, long: bool) -> Result<(), String> {
        let n = if long { self.u64()? } else { u64::from(self.u32()?) };
        let n = usize::try_from(n).map_err(|_| "a section is too large".to_string())?;
        self.take(n).map(|_| ())
    }
}

/// Unpacks one PackBits row into `out` (exactly `out.len()` bytes).
fn unpack_bits(src: &[u8], out: &mut [u8]) -> Result<(), String> {
    let (mut i, mut o) = (0usize, 0usize);
    while o < out.len() {
        let n = *src.get(i).ok_or("a compressed row ends early")? as i8;
        i += 1;
        if n >= 0 {
            let len = n as usize + 1;
            let run = src.get(i..i + len).ok_or("a compressed row ends early")?;
            let dst = out.get_mut(o..o + len).ok_or("a compressed row is too long")?;
            dst.copy_from_slice(run);
            i += len;
            o += len;
        } else if n != -128 {
            let len = (1 - n as i32) as usize;
            let v = *src.get(i).ok_or("a compressed row ends early")?;
            i += 1;
            out.get_mut(o..o + len)
                .ok_or("a compressed row is too long")?
                .fill(v);
            o += len;
        }
    }
    Ok(())
}

/// Decodes the merged picture of a `.psd` or `.psb` file.
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    let mut r = Reader { b: bytes, at: 0 };
    if r.take(4)? != b"8BPS" {
        return Err("not a Photoshop file (no 8BPS signature)".into());
    }
    let long = match r.u16()? {
        1 => false,
        2 => true,
        v => return Err(format!("Photoshop file version {v} is not read")),
    };
    r.take(6)?;
    let channels = usize::from(r.u16()?);
    let height = r.u32()?;
    let width = r.u32()?;
    let depth = r.u16()?;
    let mode = r.u16()?;
    if u64::from(width) * u64::from(height) > MAX_PIXELS || width == 0 || height == 0 {
        return Err(format!(
            "a {width} x {height} picture is outside the import limits"
        ));
    }
    let colour = match mode {
        1 => 1,
        3 => 3,
        m => {
            return Err(format!(
                "colour mode {m} is not read (RGB and grayscale are); convert the file to RGB"
            ));
        }
    };
    if channels < colour || channels > MAX_CHANNELS {
        return Err(format!("{channels} channels for colour mode {mode}"));
    }
    if depth != 8 && depth != 16 {
        return Err(format!("{depth} bits per channel are not read (8 and 16 are)"));
    }
    r.skip_block(false)?; // colour mode data
    r.skip_block(false)?; // image resources
    r.skip_block(long)?; // layers and masks
    let compression = r.u16()?;
    let (w, h) = (width as usize, height as usize);
    let row = w * usize::from(depth / 8);
    let used = channels.min(colour + 1);
    // In 64 bits: at most 56 channels of 2^28 pixels.
    r.need(match compression {
        0 => (used * row) as u64 * u64::from(height),
        1 => channels as u64 * u64::from(height) * if long { 4 } else { 2 },
        _ => 0,
    })?;
    let mut planes = vec![0u8; used * h * row];
    match compression {
        0 => {
            for c in 0..used {
                let src = r.take(h * row)?;
                planes[c * h * row..(c + 1) * h * row].copy_from_slice(src);
            }
        }
        1 => {
            let mut counts = Vec::with_capacity(channels * h);
            for _ in 0..channels * h {
                counts.push(if long {
                    r.u32()? as usize
                } else {
                    usize::from(r.u16()?)
                });
            }
            for c in 0..used {
                for y in 0..h {
                    let src = r.take(counts[c * h + y])?;
                    let start = (c * h + y) * row;
                    unpack_bits(src, &mut planes[start..start + row])?;
                }
            }
        }
        v => {
            return Err(format!(
                "image data compression {v} is not read (raw and PackBits are)"
            ));
        }
    }
    let sample = |c: usize, i: usize| -> u8 {
        if depth == 8 {
            planes[c * h * row + i]
        } else {
            planes[c * h * row + 2 * i] // the high byte of a big-endian 16-bit value
        }
    };
    let mut rgba = vec![255u8; w * h * 4];
    for i in 0..w * h {
        let px = &mut rgba[i * 4..i * 4 + 4];
        if colour == 3 {
            px[0] = sample(0, i);
            px[1] = sample(1, i);
            px[2] = sample(2, i);
        } else {
            let g = sample(0, i);
            px[0] = g;
            px[1] = g;
            px[2] = g;
        }
        if used > colour {
            px[3] = sample(colour, i);
        }
    }
    let (pixels, _) = rgba.as_chunks::<4>();
    let uniform = pixels
        .first()
        .is_none_or(|first| pixels.iter().all(|p| p == first));
    Ok(Image {
        width,
        height,
        rgba,
        uniform,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 x 1 RGB file, PackBits, red then blue.
    fn tiny(compression: u16) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"8BPS");
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&[0; 6]);
        b.extend_from_slice(&3u16.to_be_bytes());
        b.extend_from_slice(&1u32.to_be_bytes());
        b.extend_from_slice(&2u32.to_be_bytes());
        b.extend_from_slice(&8u16.to_be_bytes());
        b.extend_from_slice(&3u16.to_be_bytes());
        for _ in 0..3 {
            b.extend_from_slice(&0u32.to_be_bytes());
        }
        b.extend_from_slice(&compression.to_be_bytes());
        let rows: [[u8; 2]; 3] = [[255, 0], [0, 0], [0, 255]];
        if compression == 0 {
            for r in rows {
                b.extend_from_slice(&r);
            }
        } else {
            // Each row as a literal run of two bytes: header 1, then the bytes.
            for _ in 0..3 {
                b.extend_from_slice(&3u16.to_be_bytes());
            }
            for r in rows {
                b.push(1);
                b.extend_from_slice(&r);
            }
        }
        b
    }

    #[test]
    fn merged_picture_is_read() {
        for c in [0, 1] {
            let img = decode(&tiny(c)).unwrap();
            assert_eq!((img.width, img.height), (2, 1));
            assert_eq!(img.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
            assert!(!img.uniform);
        }
    }

    /// Decision 0778: 40 bytes that ask for a row table of 35 TB.
    #[test]
    fn sizes_the_file_does_not_hold_are_refused_before_memory_is_asked_for() {
        for (channels, compression) in [(0xffffu16, 1u16), (56, 1), (56, 0)] {
            let mut b = tiny(compression);
            b[12..14].copy_from_slice(&channels.to_be_bytes());
            b[14..18].copy_from_slice(&(1u32 << 28).to_be_bytes());
            b[18..22].copy_from_slice(&1u32.to_be_bytes());
            assert!(decode(&b).is_err(), "{channels} {compression}");
        }
    }

    #[test]
    fn packbits_repeats() {
        let mut out = [0u8; 4];
        unpack_bits(&[0xFD, 7], &mut out).unwrap();
        assert_eq!(out, [7; 4]);
        assert!(decode(b"8BPX").is_err());
    }
}
