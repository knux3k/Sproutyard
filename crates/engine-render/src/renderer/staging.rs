//! Upload memory kept from frame to frame (decision 0416) for the frame's largest write, the
//! static instances.
//!
//! `queue.write_buffer_with` hands out fresh upload memory on every call; for the instance
//! data (megabytes a frame) the first touch of each new page costs more than copying into it.
//! [`Staging`] keeps a few mappable buffers instead: one is filled, unmapped, copied into the
//! target buffer by the frame's encoder, and mapped again once the GPU has read it
//! (`map_buffer_on_submit`), so its pages stay in place for a later frame. The bytes that
//! reach the target are the same as before; only where they wait on the way changes.

use std::sync::mpsc::{Receiver, Sender, channel};

/// Buffers kept for reuse at most: one being read by each frame in flight (up to three) and
/// one spare. A fifth is dropped when it comes back.
const KEEP: usize = 4;

/// Mappable upload buffers that come back after the GPU has read them.
pub(super) struct Staging {
    /// Mapped and ready to write.
    free: Vec<wgpu::Buffer>,
    /// The map callback sends a buffer here once the GPU is done with it and it is mapped
    /// again; the callback runs on whichever thread polls the device, hence the channel.
    back: Receiver<wgpu::Buffer>,
    send: Sender<wgpu::Buffer>,
    /// Buffers out for this or an earlier frame, not yet back.
    out: usize,
}

impl Default for Staging {
    fn default() -> Self {
        let (send, back) = channel();
        Self {
            free: Vec::new(),
            back,
            send,
            out: 0,
        }
    }
}

/// One frame's upload under way: the mapped stretches still to fill, and the buffer they
/// belong to, which [`Upload::finish`] unmaps before the frame is submitted.
pub(super) struct Upload {
    buffer: wgpu::Buffer,
    /// Mapped stretches of [`FILL_PART`] elements each (the last may be shorter), in order.
    /// Each can be filled on its own thread.
    pub parts: Vec<wgpu::BufferViewMut>,
}

impl Upload {
    /// Unmaps the upload memory. Call once every part is filled (or dropped) and before the
    /// frame's encoder is submitted.
    pub fn finish(self) {
        let Upload { buffer, parts } = self;
        drop(parts);
        buffer.unmap();
    }
}

/// Elements in each mapped stretch of an [`Upload`]: shared out over the thread pool, the
/// reads that jump around the frame's instance arrays get through faster than on one thread.
pub(super) const FILL_PART: usize = 4096;

impl Staging {
    /// Starts writing `count` elements of `size` bytes to the start of `slot`'s buffer
    /// (grown as `shared::write_gathered` grows it) through a kept upload buffer: the copy is
    /// recorded into `encoder` now, before any pass that reads `slot`, and the returned parts
    /// are filled before [`Upload::finish`]. `None` when nothing is written or the memory
    /// cannot be mapped (not expected); the caller then writes through the queue.
    pub fn start(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        slot: &mut Option<wgpu::Buffer>,
        (count, size): (usize, usize),
        usage: wgpu::BufferUsages,
    ) -> Option<Upload> {
        let len = (count * size) as u64;
        // In a web page the queue path is used (decision 0589): kept buffers did not come back
        // there and a new mapped one each frame ran the browser out of mapping memory within
        // a second (wgpu's web backend leaves dropped buffers to the garbage collector).
        if len == 0 || cfg!(target_arch = "wasm32") {
            return None;
        }
        let buffer = self.take(device, len);
        let mut parts = Vec::with_capacity(count.div_ceil(FILL_PART));
        let mut at = 0;
        while at < count {
            let n = FILL_PART.min(count - at);
            let range = (at * size) as u64..((at + n) * size) as u64;
            // A kept buffer comes back mapped; on failure the buffer is dropped (not kept).
            parts.push(buffer.slice(range).get_mapped_range_mut().ok()?);
            at += n;
        }
        let target = super::shared::growable(device, slot, len, usage);
        encoder.copy_buffer_to_buffer(&buffer, 0, target, 0, len);
        let send = self.send.clone();
        let back = buffer.clone();
        self.out += 1;
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Write, .., move |result| {
            // A failed map (device lost, encoder dropped) just loses the buffer: the next
            // frame makes a new one.
            if result.is_ok() {
                let _ = send.send(back);
            }
        });
        Some(Upload { buffer, parts })
    }

    /// A mapped buffer of at least `len` bytes: a returned one that is big enough, or a new
    /// one (sized to the next power of two, so a slowly growing scene makes few).
    fn take(&mut self, device: &wgpu::Device, len: u64) -> wgpu::Buffer {
        while let Ok(b) = self.back.try_recv() {
            self.out = self.out.saturating_sub(1);
            if self.free.len() + self.out < KEEP {
                self.free.push(b);
            }
        }
        // Too small for this frame: never big enough again until the scene shrinks, and a
        // new one replaces it; dropping keeps the kept memory bounded.
        self.free.retain(|b| b.size() >= len);
        if let Some(b) = self.free.pop() {
            return b;
        }
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instance upload"),
            size: len.next_power_of_two().max(1 << 16),
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        })
    }
}
