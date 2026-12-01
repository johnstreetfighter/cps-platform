//! Tasks as Rust state machines, for a translated task kernel.
//!
//! The 68000 programs translated so far, `sfa3` in sfa-definitive and
//! `ssf2xj` in sf2-definitive, run their game logic as tasks under a small
//! kernel of their own. A task runs in user mode on its own stack until it
//! gives up the processor: it sleeps for some frames, it asks to run again
//! on the next pass, or it ends. The kernel's scheduler loop then gives the
//! next slot its turn, and when the task's turn comes again the kernel
//! returns into it with `rte`.
//!
//! A hand translation has no 68000 registers or return addresses to park,
//! and both games decided not to reproduce them. So each task is a Rust function that runs until it yields and returns a
//! [`Yield`] naming where it carries on, in the game's own continuation
//! type. The kernel keeps that continuation in a [`Tasks`] table until the
//! slot's next turn.
//!
//! What stays in each game is everything keyed to its ROM: the scheduler
//! loop and its dispatch, the trap handlers, the slot addresses, and the
//! continuations themselves. Those are translated code and spend their
//! cycles on the game's own bus accesses. A game implements [`Scheduler`]
//! for its loop, and the machine runs it a step at a time until a frame is
//! cut.

use crate::machine::{Board, Machine};

/// How a task gives up the processor. `R` is the game's own continuation,
/// which names the original address the task carries on from. The task has
/// spent the cycles of everything before the call or jump that yields; the
/// game's kernel spends the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Yield<R> {
    /// Sleep for `frames` frames, entered by a call to the kernel's sleep
    /// routine, which saves the registers and then traps. `ret` is the
    /// address after the call.
    Sleep { frames: u8, ret: u32, resume: R },
    /// The same sleep entered by a jump, so that waking returns to whoever
    /// called the routine that jumped. No return address is pushed.
    SleepJmp { frames: u8, resume: R },
    /// Run again on the next pass, entered by a call to the kernel's yield
    /// routine. `ret` is the address after the call.
    Ready { ret: u32, resume: R },
    /// The task is over and its slot is free.
    End,
}

/// What a parked task's stack holds above its trap frame, which decides
/// what the kernel's return into it unwinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parked {
    /// A sleep: the kernel's sleep routine saved fifteen registers on the
    /// task's stack before it trapped, and restores them before it returns.
    Registers,
    /// A yield to the next pass: only the trap frame.
    Frame,
}

/// The Rust continuation of each of `N` task slots, from the moment the
/// task yields until the kernel returns into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tasks<R, const N: usize> {
    parked: [Option<(R, Parked)>; N],
}

impl<R, const N: usize> Default for Tasks<R, N> {
    fn default() -> Self {
        Self { parked: std::array::from_fn(|_| None) }
    }
}

impl<R, const N: usize> Tasks<R, N> {
    /// No task parked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep where the task in `slot` carries on, and how it parked.
    ///
    /// # Panics
    ///
    /// If `slot` is not below `N`, as for [`Tasks::take`] and
    /// [`Tasks::is_parked`].
    pub fn park(&mut self, slot: usize, resume: R, parked: Parked) {
        self.parked[slot] = Some((resume, parked));
    }

    /// Hand back the continuation of the task in `slot`, if one is parked,
    /// and forget it: the kernel is returning into the task.
    pub fn take(&mut self, slot: usize) -> Option<(R, Parked)> {
        self.parked[slot].take()
    }

    /// Whether a continuation is parked for `slot`.
    pub fn is_parked(&self, slot: usize) -> bool {
        self.parked[slot].is_some()
    }
}

/// A translated scheduler loop, run a step at a time.
pub trait Scheduler<B: Board> {
    /// One step of the loop, as the game cuts it: its top, or one slot's
    /// turn. `Err` carries the original address of code that is not
    /// translated. A step spends cycles or stops the board, or
    /// [`Scheduler::run_frame`] would never return.
    fn step(&mut self, m: &mut Machine<B>) -> Result<(), u32>;

    /// Run the loop until the machine has cut a finished frame, or until
    /// the board reaches code that is not translated. A step's `Err` is
    /// recorded with [`Machine::stop`], so a stop the step made itself (in
    /// the interrupt handler, say) and one it returned end the run the same
    /// way, and a stopped board runs no further step. Returns the address
    /// the board stopped at.
    fn run_frame(&mut self, m: &mut Machine<B>) -> Result<(), u32> {
        loop {
            if let Some(pc) = m.stopped {
                return Err(pc);
            }
            if m.has_frame() {
                return Ok(());
            }
            if let Err(pc) = self.step(m) {
                m.stop(pc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::short_op;
    use crate::test_board::{machine, Bare};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Resume {
        After,
    }

    #[test]
    fn a_parked_task_is_handed_back_once() {
        let mut tasks: Tasks<Resume, 16> = Tasks::new();
        assert!(!tasks.is_parked(3));
        tasks.park(3, Resume::After, Parked::Registers);
        assert!(tasks.is_parked(3));
        assert_eq!(tasks.take(3), Some((Resume::After, Parked::Registers)));
        assert_eq!(tasks.take(3), None);
    }

    /// A loop that spends four cycles a step. On step `stop_after` it
    /// spends them and then stops the board, by returning `Err` or, with
    /// `stop_inside`, by calling `Machine::stop` itself as an interrupt
    /// handler would.
    struct Spin {
        steps: u64,
        stop_after: Option<u64>,
        stop_inside: bool,
    }

    impl Scheduler<Bare> for Spin {
        fn step(&mut self, m: &mut Machine<Bare>) -> Result<(), u32> {
            self.steps += 1;
            short_op(m);
            if self.stop_after == Some(self.steps) {
                if self.stop_inside {
                    m.stop(0x00_5678);
                } else {
                    return Err(0x00_1234);
                }
            }
            Ok(())
        }
    }

    /// The number of four-cycle steps that ends frame 0.
    fn steps_to_first_cut() -> u64 {
        let mut m = machine(0);
        let mut spin = Spin { steps: 0, stop_after: None, stop_inside: false };
        spin.run_frame(&mut m).unwrap();
        spin.steps
    }

    #[test]
    fn run_frame_stops_at_the_frame_cut() {
        let mut m = machine(0);
        let mut spin = Spin { steps: 0, stop_after: None, stop_inside: false };
        assert_eq!(spin.run_frame(&mut m), Ok(()));
        assert!(m.stopped.is_none());
        // Exactly one frame was cut, at the first step past its end.
        assert_eq!(m.frames_cut(), 1);
        assert!(m.take_frame().is_some());
        assert!(!m.has_frame());
    }

    #[test]
    fn run_frame_reports_an_untranslated_step_and_stays_stopped() {
        let mut m = machine(0);
        let mut spin = Spin { steps: 0, stop_after: Some(10), stop_inside: false };
        assert_eq!(spin.run_frame(&mut m), Err(0x00_1234));
        assert_eq!(m.stopped, Some(0x00_1234));
        assert_eq!(spin.run_frame(&mut m), Err(0x00_1234));
        assert_eq!(spin.steps, 10, "a stopped board runs no further steps");
    }

    /// A step that cuts a frame and stops the board, either way, ends the
    /// run with the stop, not with the frame.
    #[test]
    fn a_stop_in_the_step_that_cuts_a_frame_wins() {
        let last = steps_to_first_cut();
        for stop_inside in [false, true] {
            let mut m = machine(0);
            let mut spin = Spin { steps: 0, stop_after: Some(last), stop_inside };
            let expected = if stop_inside { 0x00_5678 } else { 0x00_1234 };
            assert_eq!(spin.run_frame(&mut m), Err(expected));
            assert!(m.has_frame(), "the frame was cut in the stopping step");
            assert_eq!(spin.steps, last);
        }
    }

    /// A stopped board with a finished frame waiting reports the stop.
    #[test]
    fn a_stopped_board_with_a_frame_waiting_reports_the_stop() {
        let mut m = machine(0);
        let mut spin = Spin { steps: 0, stop_after: None, stop_inside: false };
        spin.run_frame(&mut m).unwrap();
        m.stop(0x00_9abc);
        assert!(m.has_frame());
        assert_eq!(spin.run_frame(&mut m), Err(0x00_9abc));
    }
}
