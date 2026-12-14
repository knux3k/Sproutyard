//! The engine's clock types (decision 0588). `std::time::Instant::now` panics in a web page
//! (WebAssembly with no operating system), so engine code takes `Instant` and `SystemTime`
//! from here: the standard library's on every other target, `performance.now()` and
//! `Date.now()` in a page. Wall-clock time is for measuring and naming files only; nothing
//! in a tick reads it.

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::{Instant, SystemTime, UNIX_EPOCH};
#[cfg(target_arch = "wasm32")]
pub use web_time::{Instant, SystemTime, UNIX_EPOCH};
