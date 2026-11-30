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
//!
//! The machine holds no game data. A game passes in the ROM views it built
//! from the player's own dump, and the machine reads vectors and tables
//! from those at run time. Stand-in bytes for a sound program that is not
//! translated yet are the game's own, written after [`Machine::new`].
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
//! The writes to replay reach the board through [`Board::after_write`]. It
//! runs after every write, timed or untimed, before the clock moves on, so
//! `m.clock` is the cycle the write is stamped with and [`Machine::slice`]
//! is its slice. For an address in `618000-619fff`, the byte now in
//! `m.shared[(address - 0x61_8000) as usize >> 1]` is what the sound CPU
//! will see, and a board that records `(slice, offset, value)` there has
//! the whole replay. Within a slice the main CPU goes first, so replaying a
//! slice's writes and then running the sound CPU through that slice keeps
//! the order the sound CPU saw them in. A byte write to the even half of a
//! shared word stores nothing; recorded anyway, it replays as a write of
//! the byte already there. The untimed `set8` and `set16` call the hook
//! too, but they do not call [`Board::sync`] first, as on sfa-definitive's
//! `main`. The machine keeps no record of its own, because only the game
//! knows where its quiet point is and when old writes can go.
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

pub use eeprom::Eeprom;
pub use machine::{Board, BusEvent, InputChange, Machine, CYCLES_PER_5_FRAMES};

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
