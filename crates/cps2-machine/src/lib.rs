//! The CPS-2 board as a hand-translated 68000 program sees it.
//!
//! A game's translated routines run on [`Machine`], which is generic over
//! the game's own [`Board`]. The machine is the hardware: memory, the bus
//! and its timing, the frame cut, the level 2 interrupt and the EEPROM. It
//! knows no ROM address of any game. The board holds what belongs to one
//! game (its sound program, its capture regions, any caches its routines
//! need) and attaches through the [`Board`] hooks. The split is laid out in
//! `docs/design/2026-11-30-cps2-machine-split-design.md`.
//!
//! - [`machine`]: memory, the bus, CPU time, the interrupt and the frame cut.
//! - [`ops`]: what each 68000 instruction form costs, in bus order.
//! - [`eeprom`]: the 93C46 serial EEPROM.
//! - [`tasks`]: tasks as Rust state machines, for a translated task kernel.
//!
//! The machine holds no game data. A game passes in the ROM views it built
//! from the player's own dump, and the machine reads vectors and tables
//! from those at run time. Stand-in bytes for a sound program that is not
//! translated yet are the game's own, written after [`Machine::new`].
//!
//! The design calls the constructor `Machine::power_on`; here it is
//! [`Machine::new`]. sfa-definitive's `SfaMachine` trait already has a
//! `power_on` with different arguments, and Rust picks an inherent method
//! before a trait method of the same name, so an inherent `power_on` would
//! break every `Machine::power_on` call in sfa-definitive once its
//! `Machine` becomes an alias of this one.
//!
//! # Restarting the sound CPU (ADR 0003)
//!
//! Rollback will save a board once a frame. ADR 0003 says a save holds the
//! sound CPU as it was at its last quiet point, plus the main CPU's writes
//! to shared RAM since then, and a load restarts the sound program there
//! and replays those writes. This crate has no rollback and no save or
//! load. What it gives a game for building them is below.
//!
//! The machine drives the sound CPU only through [`Board::sync`], which
//! asks the board to run it up to a slice, and [`Board::can_cut`]. A sound
//! program that steps when it is called fits these hooks as well as one on
//! a thread.
//!
//! The writes to replay reach the board through [`Board::after_write`],
//! which runs after every write, timed or untimed. For an address in
//! `618000-619fff`, the byte now in `m.shared[(address - 0x61_8000) as
//! usize >> 1]` is what the sound CPU will see. The board records each such
//! write as `(next, offset, value)`, where `next` is the slice its sound
//! CPU will run next: the highest slice the board's own `sync` has run it
//! up to. A load restarts the sound CPU at its quiet point and, for each
//! write in order, runs it up to `next` and then applies the write. That
//! repeats the sound CPU's run exactly, and the test
//! `a_replay_by_the_next_slice_rule_matches_at_a_frame_edge` checks it.
//!
//! `next` is not [`Machine::slice`], the slice of the write's own cycle.
//! The two differ in two cases:
//!
//! - A write stamped on the last whole cycle before a frame end first cuts
//!   the frame, which runs the sound CPU through the frame's last slice
//!   (`sync` to 262 for frame 0). The write's own slice is then 261, and
//!   the second `sync`, to 261, is lower than the first and runs nothing.
//!   A frame end falls on a fifth of a cycle, so this can happen in four
//!   frames of every five.
//! - The untimed `set8`, `set16` and `set32` call the hook but not
//!   [`Board::sync`], as on sfa-definitive's `main`, so their own slice
//!   can be far ahead of the sound CPU.
//!
//! The hook gets only the write's address. A byte write to the even half
//! of a shared word stores nothing but arrives with the same address as a
//! word write. Recording the byte now in shared RAM is still right: on
//! replay it writes the value already there.
//!
//! `m.shared` is a public field, so a game can change it without the hook
//! seeing it, as the stand-in bytes at power-on do, and the sound CPU
//! writes to it as well. A save therefore also holds shared RAM as it stood
//! at the quiet point. The machine keeps no record of its own, because only
//! the game knows where its quiet point is and when old writes can go.
//!
//! Every field of the machine is a value: vectors, arrays, numbers, a plain
//! `fn` pointer, the queued inputs and the finished frames. `Machine<B>` is
//! [`Clone`] whenever the board and its frame are. A derive would bound
//! only `B`, and the queue of finished frames also needs `B::Frame: Clone`,
//! so the impl is written out with both bounds. A board that keeps its
//! sound CPU on a thread is not `Clone`, which is why ADR 0003 asks each
//! game to convert its sound program before it goes online.

mod bcd;
pub mod eeprom;
pub mod machine;
pub mod ops;
pub mod tasks;
pub mod timing;

pub use eeprom::Eeprom;
pub use machine::{
    Board, BusEvent, InputChange, Machine, CYCLES_PER_5_FRAMES, FRAME_RATE_DEN, FRAME_RATE_NUM,
};

#[cfg(test)]
pub(crate) mod test_board {
    use crate::machine::{Board, Machine};

    /// A board with no hooks: nothing else shares the bus and a frame
    /// captures nothing.
    #[derive(Debug, Clone, Default)]
    pub struct Bare;

    impl Board for Bare {
        type Frame = ();
        fn capture(_m: &mut Machine<Self>) {}
    }

    /// A machine on the bare board, with a ROM of `rom_len` zero bytes.
    pub fn machine(rom_len: usize) -> Machine<Bare> {
        Machine::new(vec![0; rom_len], Vec::new(), Bare)
    }
}
