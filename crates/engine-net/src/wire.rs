//! Tiny little-endian byte writer and reader for packets. No allocation beyond the output
//! buffer; a reader never panics on short or hostile input, it returns `None`.

#[derive(Default)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with(kind: u8) -> Self {
        Self { buf: vec![kind] }
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    /// The exact bits of `v`, so every peer sees the same value.
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.u32(v.to_bits())
    }
    /// Length (u32) then the bytes.
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.u32(v.len() as u32);
        self.buf.extend_from_slice(v);
        self
    }
    /// `v` in 7-bit groups, low first, the top bit of each byte saying another follows
    /// (LEB128): 0 to 127 take one byte, a full `u64` ten.
    pub fn var(&mut self, mut v: u64) -> &mut Self {
        while v >= 0x80 {
            self.buf.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
        self
    }
    /// A signed `v` as [`Self::var`] of its zig-zag form (0, -1, 1, -2 ... become 0, 1, 2, 3
    /// ...), so small differences of either sign take one byte.
    pub fn zigzag(&mut self, v: i64) -> &mut Self {
        self.var(((v << 1) ^ (v >> 63)) as u64)
    }
    pub fn raw(&mut self, v: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(v);
        self
    }
    pub fn len(&self) -> usize {
        self.buf.len()
    }
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_le_bytes([s[0], s[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .and_then(|s| s.try_into().ok())
            .map(u32::from_le_bytes)
    }
    pub fn u64(&mut self) -> Option<u64> {
        self.take(8)
            .and_then(|s| s.try_into().ok())
            .map(u64::from_le_bytes)
    }
    pub fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    /// A value from [`Writer::var`]. `None` past the end, and for more than ten bytes or bits
    /// beyond 64: a hostile sender cannot make the reader loop or wrap.
    pub fn var(&mut self) -> Option<u64> {
        let mut v: u64 = 0;
        for i in 0..10 {
            let b = self.u8()?;
            let part = u64::from(b & 0x7f);
            // The tenth byte holds bit 63 only.
            if i == 9 && part > 1 {
                return None;
            }
            v |= part << (7 * i);
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    /// A value from [`Writer::zigzag`].
    pub fn zigzag(&mut self) -> Option<i64> {
        let u = self.var()?;
        Some(((u >> 1) as i64) ^ -((u & 1) as i64))
    }
    /// The next `n` bytes, or `None` when fewer are left.
    pub fn fixed(&mut self, n: usize) -> Option<&'a [u8]> {
        self.take(n)
    }
    /// Everything not read yet.
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.data[self.pos.min(self.data.len())..];
        self.pos = self.data.len();
        s
    }
    pub fn is_done(&self) -> bool {
        self.pos >= self.data.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn var_and_zigzag_round_trip_and_refuse_overlong() {
        let vals = [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX];
        let mut w = Writer::new();
        for v in vals {
            w.var(v);
        }
        for v in [0i64, -1, 1, -64, 63, -65, i64::MIN, i64::MAX] {
            w.zigzag(v);
        }
        let mut r = Reader::new(&w.buf);
        for v in vals {
            assert_eq!(r.var(), Some(v));
        }
        for v in [0i64, -1, 1, -64, 63, -65, i64::MIN, i64::MAX] {
            assert_eq!(r.zigzag(), Some(v));
        }
        assert!(r.is_done());
        assert_eq!(Writer::new().var(127).len(), 1);
        assert_eq!(Writer::new().var(128).len(), 2);
        assert_eq!(Writer::new().zigzag(-64).len(), 1);
        // Eleven continuation bytes, and a tenth byte with more than bit 63: refused.
        assert_eq!(Reader::new(&[0xff; 11]).var(), None);
        let mut over = vec![0xffu8; 9];
        over.push(0x02);
        assert_eq!(Reader::new(&over).var(), None);
        assert_eq!(Reader::new(&[0x80]).var(), None);
    }

    #[test]
    fn round_trip_and_short_input() {
        let mut w = Writer::with(7);
        w.u16(513).u32(70000).u64(u64::MAX).f32(-0.0).bytes(b"hi");
        let mut r = Reader::new(&w.buf);
        assert_eq!(r.u8(), Some(7));
        assert_eq!(r.u16(), Some(513));
        assert_eq!(r.u32(), Some(70000));
        assert_eq!(r.u64(), Some(u64::MAX));
        assert_eq!(r.f32().map(f32::to_bits), Some((-0.0f32).to_bits()));
        assert_eq!(r.bytes(), Some(&b"hi"[..]));
        assert!(r.is_done());
        assert_eq!(r.u8(), None);
        // A length that runs past the end is refused, not a panic.
        let mut r = Reader::new(&[255, 255, 255, 255, 1]);
        assert_eq!(r.bytes(), None);
    }
}
