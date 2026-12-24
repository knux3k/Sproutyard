//! A stand-in headset for SteamVR (decision 0910): test a VR game on a PC with SteamVR and no
//! one wearing a headset.
//!
//! Two halves. The driver (`tools/steamvr-standin/`, small C++ from Valve's BSD-3 sample
//! drivers) shows SteamVR one headset and two Index-style controllers, reports the headset as
//! worn, keeps its own 90 Hz display clock and passes haptics back. This crate is the other
//! half, the player: it reads a script in the engine's input-events format ([`script`]), sends
//! one frame of poses and buttons per display period over 127.0.0.1 ([`wire`]) and reports
//! what the driver saw ([`play`]). `sproutyard standin <script>` runs it.
//!
//! Safe for a real headset by design: the driver stays off unless the player's marker file is
//! fresh ([`play::marker_path`]), and it is added and removed with SteamVR's own
//! `vrpathreg adddriver` / `removedriver`, never by editing SteamVR's settings.
//!
//! What it cannot show: the real display's timing and reprojection, lens look, comfort,
//! tracking noise, wireless lag and finger tracking. Those still need a worn headset.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod play;
pub mod script;
pub mod wire;
