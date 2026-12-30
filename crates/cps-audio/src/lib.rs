//! Shared sound-chip models and chip stream mixing for hand-translated
//! arcade boards.
//!
//! - [`msm5205`]: OKI MSM5205 4-bit ADPCM decoder model (BSD-3-Clause, adapted
//!   from MAME 0.289 `msm5205.cpp`).
//! - [`opm`]: YM2151 (OPM) synthesizer through `ymfm-sys` (BSD-3-Clause), with
//!   exact chip-clock timer and IRQ tracking.
//! - [`latch`]: ordered timeline of `(seconds, value)` sound-latch writes.
//! - [`mix`]: delayed MSM5205 step queues, threaded YM2151 lookahead stream,
//!   and stereo gain mixing.
//!
//! Translated game sound programs stay in each game repository.

pub mod latch;
pub mod mix;
pub mod msm5205;
pub mod opm;

pub use latch::LatchTimeline;
