//! Frame pacing for the GPU window (ADR 0002).
//!
//! Each game passes its board's exact video refresh rate as a [`FrameRate`]
//! rational (`num / den` Hz). There is no built-in default rate. When vsync
//! is on and the display's refresh is within [`LOCK_TOLERANCE`] of a whole
//! multiple `n` of the board rate, one game frame advances every `n`
//! presents. Otherwise (for example, CPS-2's `59.637405 Hz` on a fixed
//! `60 Hz` or `120 Hz` monitor, `144 Hz`, `165 Hz`, vsync off, or variable
//! refresh) the game advances on a rational clock that starts afresh
//! whenever pacing is chosen again.
//!
//! A present that misses its refresh would slow every-`n`th pacing below
//! the board rate and pull sound behind, so once the game falls a whole
//! frame behind the board-rate clock, the next present steps one frame more.
//!
//! Everything here is pure: timestamps are `Duration` values since any fixed
//! start, so tests drive it with simulated refreshes and no GPU.

use std::time::Duration;

/// Exact board video refresh rate expressed as `num / den` frames per second.
///
/// For example, CPS-2 is `FrameRate::new(15_625, 262)` (about `59.637405 Hz`),
/// and a 60 Hz board is `FrameRate::from_hz(60)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameRate {
    num: u64,
    den: u64,
}

impl FrameRate {
    /// Construct a rational refresh rate `num / den` Hz. Both must be nonzero.
    pub const fn new(num: u64, den: u64) -> Self {
        assert!(num > 0, "frame rate numerator must be nonzero");
        assert!(den > 0, "frame rate denominator must be nonzero");
        FrameRate { num, den }
    }

    /// Construct an integer refresh rate `hz / 1`.
    pub const fn from_hz(hz: u32) -> Self {
        assert!(hz > 0, "frame rate must be nonzero");
        FrameRate {
            num: hz as u64,
            den: 1,
        }
    }

    pub const fn numerator(self) -> u64 {
        self.num
    }

    pub const fn denominator(self) -> u64 {
        self.den
    }

    /// Floating-point frames per second, for display and refresh matching.
    pub fn hz(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// Approximate duration of one frame.
    pub fn period(self) -> Duration {
        Duration::from_secs_f64(self.den as f64 / self.num as f64)
    }

    fn unit(self) -> u128 {
        1_000_000_000u128 * u128::from(self.den)
    }
}

/// Relative tolerance (`0.2%`) for locking vsync onto a multiple of the
/// board rate. This accepts NTSC `59.94 Hz` and `119.88 Hz` for a `60 Hz`
/// board (`0.100%` difference) while keeping a CPS-2 board (`59.637405 Hz`)
/// on the clock on fixed `60 Hz` and `120 Hz` screens (`0.608%` difference).
pub const LOCK_TOLERANCE: f64 = 0.002;

/// Maximum game frames the clock steps before one present. A longer gap
/// (dragging the window, machine sleep) slows the game instead of
/// fast-forwarding.
pub const MAX_CATCH_UP: u32 = 4;

/// The whole multiple `n` of `rate` that `refresh_hz` lies within
/// [`LOCK_TOLERANCE`] of, if any.
pub fn refresh_multiple(refresh_hz: f64, rate: FrameRate) -> Option<u32> {
    if !refresh_hz.is_finite() || refresh_hz <= 0.0 {
        return None;
    }
    let game = rate.hz();
    let n = (refresh_hz / game).round();
    (n >= 1.0 && (refresh_hz - n * game).abs() <= LOCK_TOLERANCE * n * game).then_some(n as u32)
}

/// How game frames are timed against presents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pacing {
    /// One game frame every `n` presents on vsync.
    EveryNth(u32),
    /// Game frames on a rational board-rate clock, presented whenever ready.
    Clock,
}

impl Pacing {
    /// Choose every-`n`th pacing when vsync is on and `refresh_hz` is a
    /// multiple of `rate` within [`LOCK_TOLERANCE`]; otherwise use the clock.
    pub fn choose(vsync: bool, refresh_hz: Option<f64>, rate: FrameRate) -> Pacing {
        match refresh_hz.and_then(|hz| refresh_multiple(hz, rate)) {
            Some(n) if vsync => Pacing::EveryNth(n),
            _ => Pacing::Clock,
        }
    }
}

/// Decides, before each present, how many game frames to step at `rate`.
///
/// Whenever pacing or rate changes, a new `Pacer` replaces the old so its
/// clock starts from its first present.
#[derive(Clone, Debug)]
pub struct Pacer {
    pacing: Pacing,
    rate: FrameRate,
    /// Presents since the last game frame (`EveryNth`).
    since: u32,
    /// Last reading and accumulated remainder (`owed`), scaled by `rate.num`.
    /// One frame equals `10^9 * rate.den` units (`Clock`).
    last: Option<Duration>,
    owed: u128,
    /// First present timestamp and stepped count (`EveryNth` catch-up).
    first: Option<Duration>,
    stepped: u64,
}

impl Pacer {
    /// A pacer starting afresh for `rate`: its first present steps one frame.
    pub fn new(pacing: Pacing, rate: FrameRate) -> Self {
        Pacer {
            pacing,
            rate,
            since: 0,
            last: None,
            owed: 0,
            first: None,
            stepped: 0,
        }
    }

    pub fn pacing(&self) -> Pacing {
        self.pacing
    }

    pub fn rate(&self) -> FrameRate {
        self.rate
    }

    /// A fresh pacer for a display at `refresh_hz` with vsync on or off.
    pub fn for_display(vsync: bool, refresh_hz: Option<f64>, rate: FrameRate) -> Self {
        Pacer::new(Pacing::choose(vsync, refresh_hz, rate), rate)
    }

    /// Game frames to step before the present at `now`.
    pub fn steps(&mut self, now: Duration) -> u32 {
        let unit = self.rate.unit();
        let num = u128::from(self.rate.num);
        match self.pacing {
            Pacing::EveryNth(n) => {
                let n = n.max(1);
                let mut steps = u32::from(self.since == 0);
                self.since = (self.since + 1) % n;
                let first = *self.first.get_or_insert(now);
                let due = (now.saturating_sub(first).as_nanos() * num / unit) as u64 + 1;
                if due >= self.stepped + u64::from(steps) + 2 {
                    steps += 1;
                    self.since = 1 % n;
                }
                self.stepped += u64::from(steps);
                steps
            }
            Pacing::Clock => {
                let Some(last) = self.last.replace(now) else {
                    return 1;
                };
                self.owed += now.saturating_sub(last).as_nanos() * num;
                let due = self.owed / unit;
                self.owed %= unit;
                due.min(u128::from(MAX_CATCH_UP)) as u32
            }
        }
    }

    /// Timestamp when the next frame is due under clock pacing (or `now` if
    /// already due). Before the first step, returns `Duration::ZERO`.
    pub fn next_frame_at(&self, now: Duration) -> Duration {
        let Some(last) = self.last else {
            return Duration::ZERO;
        };
        let unit = self.rate.unit();
        let num = u128::from(self.rate.num);
        let owed_now = self.owed + now.saturating_sub(last).as_nanos() * num;
        if owed_now >= unit {
            return now;
        }
        let wait_ns = (unit - owed_now).div_ceil(num);
        now + Duration::from_nanos(wait_ns.min(u64::MAX as u128) as u64)
    }
}

/// Statistics for presents, game frames stepped, missed refreshes, and per-
/// present work time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PresentStats {
    pub presents: u64,
    pub frames: u64,
    pub late: u64,
    behind: f64,
    pub worked: u64,
    pub work_total: Duration,
    pub work_max: Duration,
    last: Option<Duration>,
}

/// Maximum refreshes early presents may make up for (deepest swapchain queue).
pub const EARLY_CREDIT: f64 = 3.0;

impl PresentStats {
    /// Count a present at `now` that showed `frames` new game frames on a
    /// display refreshing every `period` (`None` when unknown).
    pub fn present(&mut self, now: Duration, frames: u32, period: Option<Duration>) {
        self.presents += 1;
        self.frames += u64::from(frames);
        if let (Some(last), Some(period)) = (self.last, period) {
            if !period.is_zero() {
                let gap = now.saturating_sub(last).as_secs_f64() / period.as_secs_f64();
                self.behind = (self.behind + gap - 1.0).max(-EARLY_CREDIT);
                let late = self.behind.floor().max(0.0);
                self.late += late as u64;
                self.behind -= late;
            }
        }
        self.last = Some(now);
    }

    /// Count a present's work duration (step, upload, and draw).
    pub fn work(&mut self, took: Duration) {
        self.worked += 1;
        self.work_total += took;
        self.work_max = self.work_max.max(took);
    }

    /// Mean work per present since `earlier`, in milliseconds.
    pub fn mean_work_ms_since(&self, earlier: &PresentStats) -> f64 {
        let n = self.worked.saturating_sub(earlier.worked);
        if n == 0 {
            return 0.0;
        }
        (self.work_total.saturating_sub(earlier.work_total)).as_secs_f64() * 1000.0 / n as f64
    }
}

/// Refresh period of a display running at `hz`.
pub fn refresh_period(hz: f64) -> Option<Duration> {
    (hz.is_finite() && hz > 0.0).then(|| Duration::from_secs_f64(1.0 / hz))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ_60: FrameRate = FrameRate::from_hz(60);
    const CPS2: FrameRate = FrameRate::new(15_625, 262);

    fn simulate(
        rate: FrameRate,
        pacing: Pacing,
        hz: f64,
        seconds: f64,
        jitter: Duration,
    ) -> (Vec<u32>, u64, u32) {
        let mut pacer = Pacer::new(pacing, rate);
        let period = 1.0 / hz;
        let presents = (seconds * hz).round() as u64;
        let (mut shown, mut frames, mut most) = (Vec::new(), 0, 0);
        for k in 0..presents {
            let mut now = Duration::from_secs_f64(k as f64 * period);
            if k % 2 == 1 {
                now += jitter;
            }
            let steps = pacer.steps(now);
            most = most.max(steps);
            frames += u64::from(steps);
            if steps > 0 {
                shown.push(0);
            }
            *shown.last_mut().expect("the first present steps a frame") += 1;
        }
        shown.pop();
        (shown, frames, most)
    }

    #[test]
    fn tolerance_locks_ntsc_for_60hz_and_keeps_cps2_on_clock_at_60_and_120hz() {
        assert_eq!(Pacing::choose(true, Some(60.0), HZ_60), Pacing::EveryNth(1));
        assert_eq!(Pacing::choose(true, Some(59.94), HZ_60), Pacing::EveryNth(1));
        assert_eq!(Pacing::choose(true, Some(120.0), HZ_60), Pacing::EveryNth(2));
        assert_eq!(Pacing::choose(true, Some(119.88), HZ_60), Pacing::EveryNth(2));
        assert_eq!(Pacing::choose(true, Some(240.0), HZ_60), Pacing::EveryNth(4));
        assert_eq!(Pacing::choose(true, Some(360.0), HZ_60), Pacing::EveryNth(6));
        assert_eq!(Pacing::choose(true, Some(144.0), HZ_60), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(165.0), HZ_60), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(75.0), HZ_60), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(30.0), HZ_60), Pacing::Clock);
        assert_eq!(Pacing::choose(true, None, HZ_60), Pacing::Clock);
        assert_eq!(Pacing::choose(false, Some(120.0), HZ_60), Pacing::Clock);
        // 0.2% edge for 60 Hz.
        assert_eq!(refresh_multiple(60.11, HZ_60), Some(1));
        assert_eq!(refresh_multiple(60.13, HZ_60), None);
        assert_eq!(refresh_multiple(59.89, HZ_60), Some(1));
        assert_eq!(refresh_multiple(59.87, HZ_60), None);

        // CPS-2 (59.637405 Hz) is 0.608% below 60 Hz, so fixed 60/120/144 Hz use Clock.
        assert_eq!(Pacing::choose(true, Some(60.0), CPS2), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(59.94), CPS2), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(120.0), CPS2), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(119.88), CPS2), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(144.0), CPS2), Pacing::Clock);
        assert_eq!(Pacing::choose(true, Some(CPS2.hz()), CPS2), Pacing::EveryNth(1));
        assert_eq!(
            Pacing::choose(true, Some(CPS2.hz() * 2.0), CPS2),
            Pacing::EveryNth(2)
        );
    }

    #[test]
    fn cps2_board_rate_on_60_120_and_144_hz_screens() {
        // 60 Hz: 59.637405 fps with one repeated frame every ~165 refreshes.
        let pacing_60 = Pacing::choose(true, Some(60.0), CPS2);
        assert_eq!(pacing_60, Pacing::Clock);
        let (shown, frames, most) = simulate(CPS2, pacing_60, 60.0, 20.0, Duration::ZERO);
        let expected = (20.0 * CPS2.hz()).round() as u64;
        assert!((expected - 1..=expected + 1).contains(&frames), "60 Hz: {frames} vs {expected}");
        assert_eq!(most, 1);
        assert!(shown.iter().all(|&s| s == 1 || s == 2), "60 Hz cadence: {shown:?}");
        let doubled = shown.iter().filter(|&&s| s == 2).count();
        assert!((6..=9).contains(&doubled), "60 Hz repeats in 20 s: {doubled}");

        // 120 Hz and 144 Hz: every frame shown for 2 or 3 refreshes.
        for hz in [120.0, 144.0] {
            let pacing = Pacing::choose(true, Some(hz), CPS2);
            assert_eq!(pacing, Pacing::Clock);
            let (shown, frames, most) =
                simulate(CPS2, pacing, hz, 20.0, Duration::from_micros(400));
            assert!(
                (expected - 1..=expected + 1).contains(&frames),
                "{hz} Hz: {frames} vs {expected}"
            );
            assert_eq!(most, 1, "{hz} Hz");
            assert!(shown.iter().all(|&s| s == 2 || s == 3), "{hz} Hz: {shown:?}");
        }
    }

    #[test]
    fn cps2_variable_refresh_delivers_exact_rational_rate() {
        let mut pacer = Pacer::new(Pacing::Clock, CPS2);
        let mut now = Duration::ZERO;
        let mut frames = 0u64;
        let limit = Duration::from_secs(262);
        while now < limit {
            let steps = pacer.steps(now);
            assert_eq!(steps, 1, "variable refresh presents exactly one frame per tick");
            frames += u64::from(steps);
            now = pacer.next_frame_at(now);
        }
        assert_eq!(frames, 15_625, "exact 15,625 frames in 262 seconds");
    }

    #[test]
    fn on_a_multiple_of_60_every_frame_is_shown_for_exactly_n_refreshes() {
        for (hz, n) in [(60.0, 1), (120.0, 2), (240.0, 4), (360.0, 6), (59.94, 1)] {
            let pacing = Pacing::choose(true, Some(hz), HZ_60);
            assert_eq!(pacing, Pacing::EveryNth(n));
            let (shown, frames, most) = simulate(HZ_60, pacing, hz, 10.0, Duration::from_millis(1));
            assert!(shown.iter().all(|&s| s == n), "{hz} Hz: {shown:?}");
            assert_eq!(most, 1, "{hz} Hz");
            assert_eq!(frames, (10.0 * hz).round() as u64 / u64::from(n), "{hz} Hz");
        }
    }

    #[test]
    fn at_75_100_144_and_165_hz_the_60hz_clock_holds_60_fps() {
        for hz in [75.0, 100.0, 144.0, 165.0] {
            let pacing = Pacing::choose(true, Some(hz), HZ_60);
            assert_eq!(pacing, Pacing::Clock);
            let (_, frames, most) = simulate(HZ_60, pacing, hz, 10.0, Duration::from_micros(500));
            assert!((599..=601).contains(&frames), "{hz} Hz: {frames} frames in 10 s");
            assert_eq!(most, 1, "{hz} Hz");
        }
    }

    #[test]
    fn switching_vsync_off_starts_a_fresh_clock() {
        let on = Pacer::for_display(true, Some(120.0), HZ_60);
        assert_eq!(on.pacing(), Pacing::EveryNth(2));
        let switched = Duration::from_secs(10);
        let mut off = Pacer::for_display(false, Some(120.0), HZ_60);
        assert_eq!(off.pacing(), Pacing::Clock);
        assert_eq!(off.steps(switched), 1);
        let frames: u32 = (1..=1000)
            .map(|k| off.steps(switched + Duration::from_millis(k)))
            .sum();
        assert_eq!(frames, 60);
        let mut again = Pacer::for_display(true, Some(120.0), HZ_60);
        assert_eq!(again.steps(Duration::from_secs(11)), 1);
    }

    #[test]
    fn missed_refreshes_on_vsync_are_made_up() {
        let pacing = Pacing::choose(true, Some(360.0), HZ_60);
        assert_eq!(pacing, Pacing::EveryNth(6));
        let mut pacer = Pacer::new(pacing, HZ_60);
        let (mut refresh, mut frames, mut most) = (0u64, 0u64, 0u32);
        while refresh < 3600 {
            let steps = pacer.steps(Duration::from_secs_f64(refresh as f64 / 360.0));
            frames += u64::from(steps);
            most = most.max(steps);
            refresh += if refresh % 150 == 149 { 2 } else { 1 };
        }
        assert!((599..=601).contains(&frames), "{frames} frames in 10 s");
        assert!(most <= 2, "{most} frames before one present");
    }

    #[test]
    fn a_long_stall_slows_the_game_instead_of_fast_forwarding() {
        let mut pacer = Pacer::new(Pacing::Clock, CPS2);
        pacer.steps(Duration::ZERO);
        assert_eq!(pacer.steps(Duration::from_secs(2)), MAX_CATCH_UP);
        assert_eq!(
            pacer.steps(Duration::from_secs(2) + Duration::from_millis(17)),
            1
        );
    }

    #[test]
    fn work_and_late_refreshes_are_tracked() {
        let mut stats = PresentStats::default();
        let before = stats;
        for ms in [2, 4, 3] {
            stats.work(Duration::from_millis(ms));
        }
        assert_eq!((stats.worked, stats.work_max), (3, Duration::from_millis(4)));
        assert!((stats.mean_work_ms_since(&before) - 3.0).abs() < 1e-9);
        assert_eq!(stats.mean_work_ms_since(&stats), 0.0);

        let period = refresh_period(120.0).unwrap();
        let at = |k: f64| Duration::from_secs_f64(k * period.as_secs_f64());
        let mut stats = PresentStats::default();
        for (k, frames) in [(0.0, 1), (1.0, 0), (2.0, 1), (4.0, 0), (5.0, 1), (10.0, 0)] {
            stats.present(at(k), frames, Some(period));
        }
        assert_eq!((stats.presents, stats.frames, stats.late), (6, 3, 5));
        let mut wobble = PresentStats::default();
        for k in 0..1200 {
            let delta = if k % 2 == 1 { 0.5 } else { 0.0 };
            wobble.present(at(k as f64 + delta), 1, Some(period));
        }
        assert_eq!(wobble.late, 0);
        let mut early = PresentStats::default();
        for k in [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 6.5] {
            early.present(at(k), 1, Some(period));
        }
        assert_eq!(early.late, 2);
    }
}
