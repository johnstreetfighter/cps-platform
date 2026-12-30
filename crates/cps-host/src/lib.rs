//! Shared host layer for hand-translated arcade boards (ADR 0001, ADR 0002).
//!
//! Covers board-rate frame pacing, the `winit` + `wgpu` window, picture and
//! overlay placement, `librashader` CRT Look loading and catalogue management,
//! `gilrs` pad reading, keyboard tracking, TOML input bindings, `cpal` sound
//! output, logging, and Win32 clipboard helpers.
//!
//! Vendored shader files and per-game preset lists stay in each game
//! repository.

pub mod bindings;
#[cfg(windows)]
pub mod clipboard;
pub mod input;
pub mod keys;
pub mod log;
pub mod look;
pub mod pacing;
pub mod pads;
pub mod panel;
pub mod picture;
pub mod shaders;
pub mod sound;
pub mod window;
