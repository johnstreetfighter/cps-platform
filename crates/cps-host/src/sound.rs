//! Sound output through `cpal`: a push queue for frame-produced stereo
//! samples ([`Queue`], [`Sound`]), an adaptive pull clock ([`OutputClock`]),
//! a pull-callback `f32` stream opener ([`open_f32_output`]), and a looping
//! mono buffer player ([`Player`]).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Target queue depth for pushed stereo samples, in seconds.
const TARGET_SECONDS: f64 = 0.06;

/// Maximum playback-rate lean for holding the target queue depth.
const MAX_LEAN: f64 = 0.005;

/// Queue between a frame-producing game loop and the audio callback.
#[derive(Debug)]
pub struct Queue {
    samples: VecDeque<[i16; 2]>,
    rate: f64,
    phase: f64,
    filling: bool,
    gain: f32,
}

impl Queue {
    pub fn new(rate: f64) -> Queue {
        Queue {
            samples: VecDeque::new(),
            rate,
            phase: 0.0,
            filling: true,
            gain: 1.0,
        }
    }

    pub fn set_gain(&mut self, gain: f32) {
        self.gain = gain.clamp(0.0, 1.0);
    }

    fn target(&self) -> usize {
        (self.rate * TARGET_SECONDS) as usize
    }

    /// Append one frame's samples, dropping the oldest if far ahead.
    pub fn push(&mut self, samples: &[[i16; 2]]) {
        self.samples.extend(samples.iter().copied());
        let most = self.target() * 4;
        if self.samples.len() > most {
            let extra = self.samples.len() - self.target();
            self.samples.drain(..extra);
        }
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.phase = 0.0;
        self.filling = true;
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Next stereo sample for a device running at `out_rate` Hz.
    pub fn next(&mut self, out_rate: f64) -> [f32; 2] {
        if self.filling {
            if self.samples.len() < self.target() {
                return [0.0; 2];
            }
            self.filling = false;
        }
        if self.samples.len() < 2 {
            self.filling = true;
            return [0.0; 2];
        }
        let (a, b) = (self.samples[0], self.samples[1]);
        let mix = |i: usize| {
            let (a, b) = (f64::from(a[i]), f64::from(b[i]));
            ((a + (b - a) * self.phase) / 32768.0) as f32 * self.gain
        };
        let out = [mix(0), mix(1)];
        let target = self.target() as f64;
        let lean = ((self.samples.len() as f64 - target) / target).clamp(-1.0, 1.0) * MAX_LEAN;
        self.phase += self.rate / out_rate * (1.0 + lean);
        while self.phase >= 1.0 && !self.samples.is_empty() {
            self.samples.pop_front();
            self.phase -= 1.0;
        }
        out
    }
}

/// Open `f32` audio output stream. Dropping it stops playback.
pub struct Sound {
    _stream: cpal::Stream,
    queue: Arc<Mutex<Queue>>,
}

impl Sound {
    /// Open the default output device for stereo `[i16; 2]` samples made at
    /// `rate` Hz.
    pub fn open(rate: f64) -> Result<Sound, String> {
        let queue = Arc::new(Mutex::new(Queue::new(rate)));
        let fill = queue.clone();
        let stream = open_f32_output(move |data, channels, out_rate| {
            let mut queue = fill.lock().unwrap_or_else(|e| e.into_inner());
            for frame in data.chunks_mut(channels.max(1)) {
                let [left, right] = queue.next(out_rate);
                match frame {
                    [only] => *only = (left + right) / 2.0,
                    [l, r, rest @ ..] => {
                        *l = left;
                        *r = right;
                        rest.fill(0.0);
                    }
                    [] => {}
                }
            }
        })?;
        Ok(Sound {
            _stream: stream,
            queue,
        })
    }

    pub fn push(&self, samples: &[[i16; 2]]) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(samples);
    }

    pub fn set_volume(&self, gain: f32) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_gain(gain);
    }

    pub fn clear(&self) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Open the default `cpal` output device in `f32` format and call `callback`
/// with `(samples, channels, sample_rate_hz)` on each audio buffer.
pub fn open_f32_output<F>(mut callback: F) -> Result<cpal::Stream, String>
where
    F: FnMut(&mut [f32], usize, f64) + Send + 'static,
{
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no sound output device")?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("sound output: {e}"))?;
    if config.sample_format() != cpal::SampleFormat::F32 {
        return Err(format!(
            "sound output wants {:?} samples, which is not handled yet",
            config.sample_format()
        ));
    }
    let out_rate = f64::from(config.sample_rate().0);
    let channels = usize::from(config.channels());
    let stream = device
        .build_output_stream(
            &config.into(),
            move |data: &mut [f32], _| callback(data, channels, out_rate),
            |error| eprintln!("sound output: {error}"),
            None,
        )
        .map_err(|e| format!("sound output: {e}"))?;
    stream.play().map_err(|e| format!("sound output: {e}"))?;
    Ok(stream)
}

/// Target lag behind the newest produced frame for pull-mode streams.
pub const TARGET_LAG: f64 = 0.040;
/// Lag threshold above which [`OutputClock::catch_up`] jumps forward.
pub const MAX_LAG: f64 = 0.250;
/// Maximum drift adjustment applied by [`OutputClock::step`].
pub const MAX_DRIFT: f64 = 0.005;

/// Output clock for pull-mode streams that gently tracks `TARGET_LAG`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputClock {
    pub t: f64,
}

impl OutputClock {
    pub fn step(&self, rate: f64, known: f64) -> f64 {
        let lag = known - self.t;
        let drift = ((lag - TARGET_LAG) * 0.1).clamp(-MAX_DRIFT, MAX_DRIFT);
        (1.0 + drift) / rate
    }

    pub fn catch_up(&mut self, known: f64) -> bool {
        if known - self.t > MAX_LAG {
            self.t = known - TARGET_LAG;
            return true;
        }
        false
    }
}

/// Looping player for a pre-rendered mono `f32` buffer.
pub struct Player {
    _stream: cpal::Stream,
}

impl Player {
    pub fn looping(pcm: Vec<f32>, rate: u32) -> Option<Player> {
        if pcm.is_empty() || rate == 0 {
            return None;
        }
        let mut pos = 0.0f64;
        let stream = open_f32_output(move |data, channels, out_rate| {
            let step = f64::from(rate) / out_rate;
            for frame in data.chunks_mut(channels.max(1)) {
                let k = pos.floor() as usize;
                let f = (pos - pos.floor()) as f32;
                let a = pcm[k % pcm.len()];
                let b = pcm[(k + 1) % pcm.len()];
                let v = a + (b - a) * f;
                frame.fill(v);
                pos += step;
                if pos >= pcm.len() as f64 {
                    pos -= pcm.len() as f64;
                }
            }
        })
        .ok()?;
        Some(Player { _stream: stream })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 24_000.0;

    fn tone(n: usize) -> Vec<[i16; 2]> {
        (0..n)
            .map(|i| [(i % 100) as i16 * 100, -((i % 100) as i16) * 100])
            .collect()
    }

    #[test]
    fn gain_scales_and_clamps_output() {
        let target = (RATE * TARGET_SECONDS) as usize;
        let mut q = Queue::new(RATE);
        q.push(&vec![[16384i16, -16384]; target]);
        assert_eq!(q.next(RATE), [0.5, -0.5]);
        q.set_gain(0.5);
        assert_eq!(q.next(RATE), [0.25, -0.25]);
        q.set_gain(0.0);
        assert_eq!(q.next(RATE), [0.0, 0.0]);
        q.set_gain(7.0);
        assert_eq!(q.next(RATE), [0.5, -0.5]);
    }

    #[test]
    fn queue_waits_until_filled_resamples_and_leans() {
        let mut q = Queue::new(RATE);
        q.push(&tone(10));
        assert_eq!(q.next(48_000.0), [0.0; 2]);
        assert_eq!(q.len(), 10);

        let target = (RATE * TARGET_SECONDS) as usize;
        q.clear();
        q.push(&tone(target));
        let before = q.len();
        for _ in 0..200 {
            q.next(48_000.0);
        }
        assert!((99..=101).contains(&(before - q.len())));

        let mut long_q = Queue::new(RATE);
        long_q.push(&tone(target * 3));
        let b = long_q.len();
        for _ in 0..2400 {
            long_q.next(RATE);
        }
        let used = b - long_q.len();
        assert!(used > 2400 && used <= 2413, "used {used}");

        let mut overrun = Queue::new(RATE);
        overrun.push(&tone(target * 10));
        assert_eq!(overrun.len(), target);
    }

    #[test]
    fn output_clock_drifts_and_catches_up() {
        let on_target = OutputClock { t: 1.0 - TARGET_LAG };
        assert!((on_target.step(48_000.0, 1.0) - 1.0 / 48_000.0).abs() < 1e-15);
        let mut late = OutputClock { t: 1.0 };
        assert!(!late.catch_up(1.2));
        assert!(late.catch_up(2.0));
        assert!((late.t - (2.0 - TARGET_LAG)).abs() < 1e-12);
    }
}
