//! The bytes between the player and the stand-in driver (decision 0910).
//!
//! One UDP datagram per message on 127.0.0.1, little-endian, fixed size per kind, so the C++
//! driver reads it with plain offsets and no parser. Every message starts with the same
//! 8-byte header: magic `SYSI`, version `u16`, kind `u16`. A message of another size, magic or
//! version is dropped by both sides (and counted), never half read.
//!
//! The play space is OpenVR's standing universe, which is also the engine's (`engine-xr`):
//! right-handed, +Y up, -Z forward, the floor at y = 0. So poses cross unchanged.
//!
//! Layout of a frame (player to driver, kind 1, [`FRAME_BYTES`]):
//!
//! | offset | field                                                        |
//! |-------:|--------------------------------------------------------------|
//! | 0      | header                                                       |
//! | 8      | `seq: u32` (counts up from 1)                                |
//! | 12     | `flags: u32` (bit 0: worn)                                   |
//! | 16     | head pose (32 bytes)                                         |
//! | 48     | left controller: pose (32) then controls (20)                |
//! | 100    | right controller: pose (32) then controls (20)               |
//!
//! A pose is `px py pz qx qy qz qw: f32` then `tracked: u32` (0 or 1). Controls are
//! `trigger squeeze stick_x stick_y: f32` then `buttons: u32` with the bits in [`Button`].
//!
//! Status (driver to player, kind 2, [`STATUS_BYTES`]): `frames: u32` received, `last_seq: u32`,
//! `vsyncs: u64` and `presents: u64` counted by the driver's own display clock, `devices: u32`
//! (bit 0 headset, 1 left, 2 right added to SteamVR), `dropped: u32` bad datagrams.
//!
//! Haptic (driver to player, kind 3, [`HAPTIC_BYTES`]): `hand: u32` (0 left, 1 right), then
//! `seconds frequency amplitude: f32` as SteamVR gave them.

pub const MAGIC: [u8; 4] = *b"SYSI";
pub const VERSION: u16 = 1;

pub const KIND_FRAME: u16 = 1;
pub const KIND_STATUS: u16 = 2;
pub const KIND_HAPTIC: u16 = 3;

const HEADER: usize = 8;
const POSE: usize = 32;
const CONTROLS: usize = 20;
pub const FRAME_BYTES: usize = HEADER + 8 + POSE + 2 * (POSE + CONTROLS);
pub const STATUS_BYTES: usize = HEADER + 4 + 4 + 8 + 8 + 4 + 4;
pub const HAPTIC_BYTES: usize = HEADER + 4 + 12;

/// Bits of a controller's `buttons` word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    StickClick = 0,
    Primary = 1,
    Secondary = 2,
    Menu = 3,
}

/// One tracked thing, in the play space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: [f32; 3],
    /// x, y, z, w.
    pub rotation: [f32; 4],
    pub tracked: bool,
}

impl Default for Pose {
    fn default() -> Self {
        Pose {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            tracked: false,
        }
    }
}

/// A controller's analogue inputs and buttons.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Controls {
    pub trigger: f32,
    pub squeeze: f32,
    pub stick: [f32; 2],
    pub buttons: u32,
}

impl Controls {
    pub fn pressed(&self, b: Button) -> bool {
        self.buttons & (1 << b as u32) != 0
    }
    pub fn set(&mut self, b: Button, down: bool) {
        let bit = 1 << b as u32;
        if down {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
    }
}

/// Everything the driver shows SteamVR at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub seq: u32,
    pub worn: bool,
    pub head: Pose,
    /// Left, right.
    pub hands: [(Pose, Controls); 2],
}

impl Default for Frame {
    fn default() -> Self {
        Frame {
            seq: 0,
            worn: true,
            head: Pose::default(),
            hands: [(Pose::default(), Controls::default()); 2],
        }
    }
}

/// What the driver reports back about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub frames: u32,
    pub last_seq: u32,
    pub vsyncs: u64,
    pub presents: u64,
    pub devices: u32,
    pub dropped: u32,
}

/// A vibration SteamVR asked a controller for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Haptic {
    pub hand: u32,
    pub seconds: f32,
    pub frequency: f32,
    pub amplitude: f32,
}

/// A message from the driver.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FromDriver {
    Status(Status),
    Haptic(Haptic),
}

// Writing goes into a fixed array through a cursor; reading checks the length once up
// front, so every later slice is in bounds and needs no per-field error.
struct Out<'a> {
    buf: &'a mut [u8],
    at: usize,
}

impl Out<'_> {
    fn put(&mut self, bytes: &[u8]) {
        self.buf[self.at..self.at + bytes.len()].copy_from_slice(bytes);
        self.at += bytes.len();
    }
    fn u16(&mut self, v: u16) {
        self.put(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.put(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.put(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.put(&v.to_le_bytes());
    }
    fn header(&mut self, kind: u16) {
        self.put(&MAGIC);
        self.u16(VERSION);
        self.u16(kind);
    }
    fn pose(&mut self, p: &Pose) {
        for v in p.position.iter().chain(p.rotation.iter()) {
            self.f32(*v);
        }
        self.u32(u32::from(p.tracked));
    }
    fn controls(&mut self, c: &Controls) {
        self.f32(c.trigger);
        self.f32(c.squeeze);
        self.f32(c.stick[0]);
        self.f32(c.stick[1]);
        self.u32(c.buttons);
    }
}

struct In<'a> {
    buf: &'a [u8],
    at: usize,
}

impl In<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let mut a = [0u8; N];
        a.copy_from_slice(&self.buf[self.at..self.at + N]);
        self.at += N;
        a
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take())
    }
    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.take())
    }
    fn pose(&mut self) -> Pose {
        let mut v = [0f32; 7];
        for x in &mut v {
            *x = self.f32();
        }
        Pose {
            position: [v[0], v[1], v[2]],
            rotation: [v[3], v[4], v[5], v[6]],
            tracked: self.u32() != 0,
        }
    }
    fn controls(&mut self) -> Controls {
        Controls {
            trigger: self.f32(),
            squeeze: self.f32(),
            stick: [self.f32(), self.f32()],
            buttons: self.u32(),
        }
    }
}

/// The kind of a whole, well-formed message of this version, or `None`.
fn kind_of(buf: &[u8]) -> Option<u16> {
    if buf.len() < HEADER || buf[0..4] != MAGIC || u16::from_le_bytes([buf[4], buf[5]]) != VERSION {
        return None;
    }
    let kind = u16::from_le_bytes([buf[6], buf[7]]);
    let want = match kind {
        KIND_FRAME => FRAME_BYTES,
        KIND_STATUS => STATUS_BYTES,
        KIND_HAPTIC => HAPTIC_BYTES,
        _ => return None,
    };
    (buf.len() == want).then_some(kind)
}

pub fn encode_frame(f: &Frame) -> [u8; FRAME_BYTES] {
    let mut buf = [0u8; FRAME_BYTES];
    let mut o = Out { buf: &mut buf, at: 0 };
    o.header(KIND_FRAME);
    o.u32(f.seq);
    o.u32(u32::from(f.worn));
    o.pose(&f.head);
    for (p, c) in &f.hands {
        o.pose(p);
        o.controls(c);
    }
    buf
}

pub fn decode_frame(buf: &[u8]) -> Option<Frame> {
    if kind_of(buf)? != KIND_FRAME {
        return None;
    }
    let mut i = In { buf, at: HEADER };
    let seq = i.u32();
    let worn = i.u32() & 1 != 0;
    let head = i.pose();
    let left = (i.pose(), i.controls());
    let right = (i.pose(), i.controls());
    Some(Frame {
        seq,
        worn,
        head,
        hands: [left, right],
    })
}

pub fn encode_status(s: &Status) -> [u8; STATUS_BYTES] {
    let mut buf = [0u8; STATUS_BYTES];
    let mut o = Out { buf: &mut buf, at: 0 };
    o.header(KIND_STATUS);
    o.u32(s.frames);
    o.u32(s.last_seq);
    o.u64(s.vsyncs);
    o.u64(s.presents);
    o.u32(s.devices);
    o.u32(s.dropped);
    buf
}

pub fn encode_haptic(h: &Haptic) -> [u8; HAPTIC_BYTES] {
    let mut buf = [0u8; HAPTIC_BYTES];
    let mut o = Out { buf: &mut buf, at: 0 };
    o.header(KIND_HAPTIC);
    o.u32(h.hand);
    o.f32(h.seconds);
    o.f32(h.frequency);
    o.f32(h.amplitude);
    buf
}

/// Reads a message from the driver; anything else (or a frame) is `None`.
pub fn decode_from_driver(buf: &[u8]) -> Option<FromDriver> {
    let kind = kind_of(buf)?;
    let mut i = In { buf, at: HEADER };
    match kind {
        KIND_STATUS => Some(FromDriver::Status(Status {
            frames: i.u32(),
            last_seq: i.u32(),
            vsyncs: i.u64(),
            presents: i.u64(),
            devices: i.u32(),
            dropped: i.u32(),
        })),
        KIND_HAPTIC => Some(FromDriver::Haptic(Haptic {
            hand: i.u32(),
            seconds: i.f32(),
            frequency: i.f32(),
            amplitude: i.f32(),
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Frame {
        let mut f = Frame {
            seq: 7,
            worn: true,
            ..Frame::default()
        };
        f.head = Pose {
            position: [0.0, 1.7, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            tracked: true,
        };
        f.hands[1].0 = Pose {
            position: [0.25, 1.1, -0.3],
            rotation: [
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
            ],
            tracked: true,
        };
        f.hands[1].1.trigger = 1.0;
        f.hands[1].1.stick = [-0.5, 0.25];
        f.hands[1].1.set(Button::Primary, true);
        f
    }

    #[test]
    fn sizes_match_the_documented_layout() {
        assert_eq!(FRAME_BYTES, 152);
        assert_eq!(STATUS_BYTES, 40);
        assert_eq!(HAPTIC_BYTES, 24);
    }

    #[test]
    fn a_frame_round_trips() {
        let f = sample();
        assert_eq!(decode_frame(&encode_frame(&f)), Some(f));
    }

    /// The C++ driver's test host checks the same bytes, so the two sides agree on offsets.
    #[test]
    fn a_frame_has_fields_at_the_documented_offsets() {
        let b = encode_frame(&sample());
        assert_eq!(&b[0..8], b"SYSI\x01\x00\x01\x00");
        assert_eq!(u32::from_le_bytes([b[8], b[9], b[10], b[11]]), 7);
        assert_eq!(b[12], 1);
        // head py at 16 + 4
        assert_eq!(f32::from_le_bytes([b[20], b[21], b[22], b[23]]), 1.7);
        // right controls start at 100 + 32; buttons at +16
        assert_eq!(f32::from_le_bytes([b[132], b[133], b[134], b[135]]), 1.0);
        assert_eq!(b[148], 1 << Button::Primary as u8);
    }

    #[test]
    fn bad_messages_are_dropped_whole() {
        let b = encode_frame(&sample());
        assert!(decode_frame(&b[..FRAME_BYTES - 1]).is_none());
        let mut v = b;
        v[4] = 2;
        assert!(decode_frame(&v).is_none());
        let mut m = b;
        m[0] = b'X';
        assert!(decode_frame(&m).is_none());
        assert!(decode_from_driver(&b).is_none());
    }

    #[test]
    fn driver_messages_round_trip() {
        let s = Status {
            frames: 3,
            last_seq: 3,
            vsyncs: 90,
            presents: 88,
            devices: 0b111,
            dropped: 1,
        };
        assert_eq!(
            decode_from_driver(&encode_status(&s)),
            Some(FromDriver::Status(s))
        );
        let h = Haptic {
            hand: 1,
            seconds: 0.05,
            frequency: 160.0,
            amplitude: 0.8,
        };
        assert_eq!(
            decode_from_driver(&encode_haptic(&h)),
            Some(FromDriver::Haptic(h))
        );
    }
}
