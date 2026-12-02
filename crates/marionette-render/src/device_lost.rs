//! A lost GPU device is not a crash (decision 0613). wgpu reports the loss through a
//! callback and turns later errors on that device into no-ops, so the window loop checks
//! [`DeviceWatch::lost`] once a frame and opens a new device; after [`MAX_REBUILDS`] losses
//! in one run it stops with [`gave_up`], a clear message instead of a panic.

use crate::renderer;
use marionette_core::{Diagnostic, Errors};
use std::sync::{Arc, Mutex, PoisonError};

/// New devices a run may open before it gives up.
pub const MAX_REBUILDS: u32 = 3;

/// Watches one device for loss. The callback runs on whatever thread wgpu calls it from, so
/// the reason sits behind a lock both sides hold (an `Arc`, one count each).
pub struct DeviceWatch {
    lost: Arc<Mutex<Option<String>>>,
}

impl DeviceWatch {
    pub fn new(device: &wgpu::Device) -> Self {
        let lost = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            let text = match reason {
                wgpu::DeviceLostReason::Destroyed => format!("destroyed: {message}"),
                wgpu::DeviceLostReason::Unknown => format!("driver: {message}"),
            };
            *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
        });
        Self { lost }
    }

    /// Why the device was lost, once it was.
    pub fn lost(&self) -> Option<String> {
        self.lost.lock().unwrap_or_else(PoisonError::into_inner).clone() // a short text, rarely read
    }
}

/// The error a run stops with when no new device could be opened.
pub fn gave_up(reason: &str, last: Option<&Errors>) -> Errors {
    let tail = last
        .map(|e| format!("; opening a new one failed: {e}"))
        .unwrap_or_default();
    Diagnostic::error(
        renderer::codes::DEVICE_LOST,
        format!("the graphics device was lost ({reason}){tail}"),
    )
    .fix("update or restart the graphics driver, then start the game again")
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destroyed_device_is_seen_as_lost() {
        let gpu = match crate::Gpu::headless() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
        };
        let watch = DeviceWatch::new(&gpu.device);
        assert_eq!(watch.lost(), None);
        gpu.device.destroy();
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        let reason = watch.lost().expect("the callback ran");
        assert!(reason.starts_with("destroyed"), "{reason}");
        let e = gave_up(&reason, None);
        assert_eq!(e.0[0].code, renderer::codes::DEVICE_LOST);
    }
}
