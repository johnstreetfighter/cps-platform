//! Sound-latch writes ordered in machine time.

/// The sound latch over time: `(seconds, value)` writes in order.
#[derive(Debug, Clone, Default)]
pub struct LatchTimeline {
    events: Vec<(f64, u8)>,
    cursor: usize,
    current: u8,
}

impl LatchTimeline {
    pub fn new(mut events: Vec<(f64, u8)>) -> Self {
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        LatchTimeline {
            events,
            cursor: 0,
            current: 0,
        }
    }

    /// Append one write at machine time `t` (seconds).
    pub fn push_at(&mut self, t: f64, value: u8) {
        self.events.push((t, value));
    }

    /// The writes, in order.
    pub fn into_events(self) -> Vec<(f64, u8)> {
        self.events
    }

    /// The latch value at exactly `t` (latest write at or before it).
    /// Calls must use non-decreasing `t`.
    pub fn read_at(&mut self, t: f64) -> u8 {
        while self.cursor < self.events.len() && self.events[self.cursor].0 <= t {
            self.current = self.events[self.cursor].1;
            self.cursor += 1;
        }
        self.current
    }

    /// Drop the writes already read past (for readers that never look back).
    pub fn forget_read(&mut self) {
        self.events.drain(..self.cursor);
        self.cursor = 0;
    }

    /// The latch value just before `t` (latest write strictly before it).
    /// Calls must use non-decreasing `t`.
    pub fn read_before(&mut self, t: f64) -> u8 {
        while self.cursor < self.events.len() && self.events[self.cursor].0 < t {
            self.current = self.events[self.cursor].1;
            self.cursor += 1;
        }
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_events_and_distinguishes_at_from_before() {
        let mut tl = LatchTimeline::new(vec![(0.02, 0x42), (0.01, 0x11)]);
        assert_eq!(tl.read_before(0.01), 0x00);
        assert_eq!(tl.read_at(0.01), 0x11);
        assert_eq!(tl.read_before(0.02), 0x11);
        assert_eq!(tl.read_at(0.02), 0x42);
    }

    #[test]
    fn push_at_and_forget_read_preserve_current_value() {
        let mut tl = LatchTimeline::default();
        tl.push_at(0.005, 0x07);
        tl.push_at(0.010, 0x09);
        assert_eq!(tl.read_at(0.006), 0x07);
        tl.forget_read();
        assert_eq!(tl.read_before(0.010), 0x07);
        assert_eq!(tl.read_at(0.010), 0x09);
        assert_eq!(tl.into_events(), vec![(0.010, 0x09)]);
    }
}
