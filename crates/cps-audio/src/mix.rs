//! Generic hardware chip mixing helpers: delayed MSM5205 step queues, a
//! threaded YM2151 lookahead stream, and stereo gain clamping.
//!
//! No game program or ROM address lives here. A game supplies its own
//! [`FmRunner`] implementation and feeds chip writes into [`MsmStepQueue`].

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use crate::opm::{OPM_CLOCK, OPM_RATE};

/// Default YM2151 speaker route gain.
pub const YM_ROUTE_GAIN: f32 = 0.6;
/// Default MSM5205 speaker route gain.
pub const MSM_ROUTE_GAIN: f32 = 1.0;
/// The MSM5205 decodes a written nibble on the VCK edge 15.6 us after the
/// write (VCK slave mode at 384 kHz: six clocks).
pub const MSM_DECODE_DELAY: f64 = 6.0 / 384_000.0;
/// Default lookahead past the consumer's read time (seconds).
pub const DEFAULT_LOOKAHEAD: f64 = 0.25;
/// Default hand-over cadence in YM2151 chip clocks (0.1 s).
pub const DEFAULT_HAND_OVER: u64 = OPM_CLOCK as u64 / 10;

/// Per-chip step queues for `N` MSM5205 chips whose writes take effect
/// [`MSM_DECODE_DELAY`] seconds after the write timestamp.
#[derive(Debug, Clone)]
pub struct MsmStepQueue<const N: usize> {
    steps: [VecDeque<(f64, f32)>; N],
    level: [f32; N],
}

impl<const N: usize> Default for MsmStepQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> MsmStepQueue<N> {
    pub fn new() -> Self {
        MsmStepQueue {
            steps: std::array::from_fn(|_| VecDeque::new()),
            level: [0.0; N],
        }
    }

    /// Record a chip output `value` written at `write_time` (seconds).
    /// Consecutive identical levels are coalesced.
    pub fn push_write(&mut self, chip: usize, write_time: f64, value: f32) {
        let last = self.steps[chip]
            .back()
            .map(|s| s.1)
            .unwrap_or(self.level[chip]);
        if value != last {
            self.steps[chip].push_back((write_time + MSM_DECODE_DELAY, value));
        }
    }

    /// Advance every chip through time `t` (seconds) and return the summed
    /// level scaled by [`MSM_ROUTE_GAIN`].
    pub fn level_at(&mut self, t: f64) -> f32 {
        let mut sum = 0.0f32;
        for chip in 0..N {
            while let Some(&(st, v)) = self.steps[chip].front() {
                if st > t {
                    break;
                }
                self.level[chip] = v;
                self.steps[chip].pop_front();
            }
            sum += MSM_ROUTE_GAIN * self.level[chip];
        }
        sum
    }

    /// The chip levels held after the most recent [`Self::level_at`] call.
    pub fn levels(&self) -> [f32; N] {
        self.level
    }
}

/// Stereo output buffer handed over by a background FM synthesis thread.
struct YmOut {
    /// One past the last sample index handed over.
    end: u64,
    left: VecDeque<f32>,
    right: VecDeque<f32>,
    /// Samples before this index are discarded on hand-over.
    keep_from: u64,
    /// The worker runs to this chip clock at most.
    target: u64,
    /// The worker is waiting for more game frames.
    starved: bool,
    stop: bool,
}

impl YmOut {
    fn base(&self) -> u64 {
        self.end - self.left.len() as u64
    }
}

struct Shared {
    out: Mutex<YmOut>,
    cv: Condvar,
}

/// Consumer-side handle for handing samples from a worker thread into
/// [`YmStream`].
#[derive(Clone)]
pub struct YmSink {
    shared: Arc<Shared>,
}

impl YmSink {
    /// Hand over samples starting at `first`, discarding any before
    /// `keep_from`, and wake waiters.
    pub fn hand_over(&self, first: u64, left: &mut Vec<f32>, right: &mut Vec<f32>) {
        let mut o = self.shared.out.lock().unwrap();
        let n = left.len();
        let skip = (o.keep_from.saturating_sub(first) as usize).min(n);
        o.left.extend(left.drain(..).skip(skip));
        o.right.extend(right.drain(..).skip(skip));
        o.end = first + n as u64;
        drop(o);
        self.shared.cv.notify_all();
    }

    /// Mark whether the worker is waiting for the next frame's writes.
    pub fn set_starved(&self, starved: bool) {
        let mut o = self.shared.out.lock().unwrap();
        o.starved = starved;
        drop(o);
        self.shared.cv.notify_all();
    }
}

/// Producer implemented by a game's music CPU runner. Constructed inside
/// [`YmStream::spawn`]'s worker thread, so it need not be `Send`.
pub trait FmRunner: 'static {
    /// Current chip clock.
    fn clock(&self) -> u64;
    /// Advance up to `target_clock`, handing completed samples to `sink`.
    fn step_to(&mut self, target_clock: u64, sink: &YmSink);
}

/// Background FM lookahead stream delivering linearly interpolated stereo
/// samples at [`OPM_RATE`].
pub struct YmStream {
    shared: Arc<Shared>,
    lookahead: f64,
    thread: Option<JoinHandle<()>>,
}

impl YmStream {
    /// Spawn a worker thread running `factory` with `name`, reading up to
    /// `lookahead` seconds ahead of the consumer.
    pub fn spawn<F>(name: &str, lookahead: f64, factory: F) -> Self
    where
        F: FnOnce(YmSink) -> Box<dyn FmRunner> + Send + 'static,
    {
        let shared = Arc::new(Shared {
            out: Mutex::new(YmOut {
                end: 0,
                left: VecDeque::new(),
                right: VecDeque::new(),
                keep_from: 0,
                target: 0,
                starved: false,
                stop: false,
            }),
            cv: Condvar::new(),
        });
        let thread_shared = shared.clone();
        let sink = YmSink {
            shared: shared.clone(),
        };
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut runner = factory(sink.clone());
                loop {
                    let target = {
                        let mut o = thread_shared.out.lock().unwrap();
                        loop {
                            if o.stop {
                                return;
                            }
                            if o.target > runner.clock() {
                                break o.target;
                            }
                            o = thread_shared.cv.wait(o).unwrap();
                        }
                    };
                    let end = target.min(runner.clock() + DEFAULT_HAND_OVER);
                    runner.step_to(end, &sink);
                    thread_shared.cv.notify_all();
                }
            })
            .expect("spawn FM audio thread");
        YmStream {
            shared,
            lookahead,
            thread: Some(thread),
        }
    }

    fn ym_ready(o: &YmOut) -> f64 {
        o.end.saturating_sub(2) as f64 / OPM_RATE as f64
    }

    fn demand(&self, o: &mut YmOut, t: f64) {
        let target = ((t + self.lookahead) * OPM_CLOCK as f64).ceil() as u64;
        if target > o.target {
            o.target = target;
            self.shared.cv.notify_all();
        }
    }

    /// Clear the starved flag after the caller sends a new frame.
    pub fn clear_starved(&self) {
        self.shared.out.lock().unwrap().starved = false;
    }

    /// The latest time currently buffered without waiting; also advances
    /// lookahead demand from `t`.
    pub fn ready_until(&self, t: f64) -> f64 {
        let mut o = self.shared.out.lock().unwrap();
        self.demand(&mut o, t);
        Self::ym_ready(&o)
    }

    /// Wait until output through `t` is buffered, or return `false` if the
    /// worker reports starvation.
    pub fn wait_ready(&self, t: f64) -> bool {
        let mut o = self.shared.out.lock().unwrap();
        self.demand(&mut o, t);
        loop {
            if Self::ym_ready(&o) >= t {
                return true;
            }
            if o.starved {
                return false;
            }
            o = self.shared.cv.wait(o).unwrap();
        }
    }

    /// Drop samples before `sample_idx` during pre-roll.
    pub fn keep_from(&self, t: f64) {
        let mut o = self.shared.out.lock().unwrap();
        o.keep_from = o.keep_from.max((t * OPM_RATE as f64).floor() as u64);
    }

    /// Linearly interpolate the stereo sample at `t` (seconds), discarding
    /// samples behind `t` and advancing lookahead demand.
    pub fn sample_at(&self, t: f64) -> [f32; 2] {
        let x = t * OPM_RATE as f64;
        let mut o = self.shared.out.lock().unwrap();
        let k = (x.floor() as u64).max(o.base());
        while o.base() < k && !o.left.is_empty() {
            o.left.pop_front();
            o.right.pop_front();
        }
        let f = (x - k as f64).clamp(0.0, 1.0) as f32;
        let at = |v: &VecDeque<f32>, i: usize| v.get(i).or(v.back()).copied().unwrap_or(0.0);
        let (l0, l1, r0, r1) = (
            at(&o.left, 0),
            at(&o.left, 1),
            at(&o.right, 0),
            at(&o.right, 1),
        );
        self.demand(&mut o, t);
        [l0 + (l1 - l0) * f, r0 + (r1 - r0) * f]
    }

    /// Copy the currently buffered `(base_index, left, right)`.
    pub fn samples(&self) -> (u64, Vec<f32>, Vec<f32>) {
        let o = self.shared.out.lock().unwrap();
        (
            o.base(),
            o.left.iter().copied().collect(),
            o.right.iter().copied().collect(),
        )
    }

    /// Request shutdown without dropping `self`.
    pub fn stop(&mut self) {
        self.shared.out.lock().unwrap().stop = true;
        self.shared.cv.notify_all();
    }
}

impl Drop for YmStream {
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Mix mono sample chips, auxiliary mono voice, and stereo FM output,
/// clamping to `-1.0..=1.0`.
pub fn mix_stereo(
    msm_sum: f32,
    ym: [f32; 2],
    fm_gain: f32,
    samples_gain: f32,
    aux_mono: f32,
) -> [f32; 2] {
    let mono = msm_sum * samples_gain + aux_mono;
    [
        (mono + YM_ROUTE_GAIN * ym[0] * fm_gain).clamp(-1.0, 1.0),
        (mono + YM_ROUTE_GAIN * ym[1] * fm_gain).clamp(-1.0, 1.0),
    ]
}

/// Volume controls scaled to `0.0..=1.0` gains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gains {
    pub master: f32,
    pub fm: f32,
    pub samples: f32,
    pub announcer: f32,
}

impl Gains {
    /// Every volume at maximum.
    pub const FULL: Gains = Gains {
        master: 1.0,
        fm: 1.0,
        samples: 1.0,
        announcer: 1.0,
    };

    /// Convert `0..=10` volume steps to gains.
    pub fn from_volumes(master: u8, fm: u8, samples: u8, announcer: u8) -> Self {
        let g = |v: u8| v.min(10) as f32 / 10.0;
        Gains {
            master: g(master),
            fm: g(fm),
            samples: g(samples),
            announcer: g(announcer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msm_step_queue_applies_decode_delay_and_coalesces_repeats() {
        let mut q = MsmStepQueue::<2>::new();
        q.push_write(0, 0.010, 0.25);
        q.push_write(0, 0.010, 0.25);
        q.push_write(1, 0.010, -0.10);
        assert_eq!(q.level_at(0.010), 0.0, "not decoded yet at write time");
        let after = 0.010 + MSM_DECODE_DELAY + 1e-7;
        let sum = q.level_at(after);
        assert!((sum - 0.15).abs() < 1e-6, "got {sum}");
        assert_eq!(q.levels(), [0.25, -0.10]);
    }

    struct RampRunner {
        clock: u64,
        sample: u64,
    }

    impl FmRunner for RampRunner {
        fn clock(&self) -> u64 {
            self.clock
        }
        fn step_to(&mut self, target_clock: u64, sink: &YmSink) {
            let first = self.sample;
            let mut left = Vec::new();
            let mut right = Vec::new();
            while self.clock < target_clock {
                let v = (self.sample % 1000) as f32 / 1000.0;
                left.push(v);
                right.push(-v);
                self.sample += 1;
                self.clock += 64;
            }
            if !left.is_empty() {
                sink.hand_over(first, &mut left, &mut right);
            }
        }
    }

    #[test]
    fn ym_stream_buffers_interpolates_and_stops_cleanly() {
        let stream = YmStream::spawn("test-ym", 0.05, |_| {
            Box::new(RampRunner {
                clock: 0,
                sample: 0,
            })
        });
        assert!(stream.wait_ready(0.01));
        assert!(stream.ready_until(0.01) >= 0.01);
        let t = 10.5 / OPM_RATE as f64;
        let [l, r] = stream.sample_at(t);
        assert!((l - 0.0105).abs() < 1e-4, "left={l}");
        assert!((r + 0.0105).abs() < 1e-4, "right={r}");
        let (base, _, _) = stream.samples();
        assert_eq!(base, 10);
    }

    #[test]
    fn ym_stream_runs_non_send_opm_runner() {
        struct OpmRunner {
            opm: crate::opm::Opm,
            clock: u64,
            sample: u64,
        }
        impl FmRunner for OpmRunner {
            fn clock(&self) -> u64 {
                self.clock
            }
            fn step_to(&mut self, target_clock: u64, sink: &YmSink) {
                let first = self.sample;
                let mut left = Vec::new();
                let mut right = Vec::new();
                while self.clock < target_clock {
                    let s = self.opm.sample();
                    left.push(s[0] as f32 / 32768.0);
                    right.push(s[1] as f32 / 32768.0);
                    self.sample += 1;
                    self.clock += 64;
                }
                if !left.is_empty() {
                    sink.hand_over(first, &mut left, &mut right);
                }
            }
        }
        let stream = YmStream::spawn("test-opm", 0.05, |_| {
            Box::new(OpmRunner {
                opm: crate::opm::Opm::new(),
                clock: 0,
                sample: 0,
            })
        });
        assert!(stream.wait_ready(0.01));
        let _ = stream.sample_at(0.005);
    }

    #[test]
    fn mix_stereo_scales_and_clamps() {
        let out = mix_stereo(0.5, [0.5, -0.5], 1.0, 1.0, 0.0);
        assert!((out[0] - 0.8).abs() < 1e-6);
        assert!((out[1] - 0.2).abs() < 1e-6);
        let clamped = mix_stereo(1.0, [2.0, -5.0], 1.0, 1.0, 0.5);
        assert_eq!(clamped, [1.0, -1.0]);
        assert_eq!(Gains::from_volumes(10, 5, 0, 20).announcer, 1.0);
    }
}
