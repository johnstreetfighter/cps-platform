# Design: splitting the CPS-2 machine out of the games

Status: draft for review (2026-11-30). Tracked by sf2-definitive#134. No code has been written yet.

## The problem

[ADR 0001](../adr/0001-one-shared-platform.md) puts the CPS-2 machine, its interrupt model, the 68000 instruction forms and the generic task framework here. They exist today in two shapes, and neither one can be moved as it stands.

- **sfa-definitive's `main`** has the working interrupt model, checked against MAME's bus log. It lives in one `Machine` struct in `sfa-engine/src/machine.rs`, together with pieces that belong to `sfa3` alone:
  - the translated Z80 sound program, run on a thread through `SoundLink`, which is synced before every shared RAM access and at every frame cut;
  - QSound (`qsound.rs`) and the video latches (`video.rs`), both BSD-3-Clause files with their notices. Palette DMA runs in the write path and the sprite latch runs in the frame cut;
  - state keyed to `sfa3`'s ROM: sprite-source tracing by calling routine, the `a1` and `d2` register caches that particular routines read (about 220 uses), the work RAM and sound RAM masks, and the region list;
  - `InputEvent`, which comes from the private `sfa-compare` crate.
- **The `cps2-machine` crate on sfa-definitive's unmerged `cps2-machine` branch** (commit `5822744`, which sf2-definitive pins) has a small `Board` struct with a region callback and the stand-in bytes in shared RAM. It is older than the interrupt model, the sound CPU, QSound and video, and nothing on sfa-definitive's `main` uses it.

No generic task framework exists yet either. In `sfa-engine/src/kernel.rs`, `Resume`, `After` and `Yield` are lists of `sfa3` addresses, and `Kernel` has `sfa3`'s slot table, state bytes and trap numbers built in.

So moving the code means choosing how a game attaches its own state and behaviour to a shared machine. That choice is this document.

## The design

### `Machine<B: Board>`

The crate `cps2-machine` holds a machine that is generic over the game's board:

```rust
pub struct Machine<B: Board> {
    // Hardware, as on sfa-definitive's main today:
    pub rom: Vec<u8>,          // data side
    pub opcodes: Vec<u8>,      // decrypted program side
    pub work: Vec<u8>,
    pub gfx: Vec<u8>,
    pub obj: [Vec<u8>; 2],
    pub obj_bank: u16,
    pub cps_a: [u8; 0x40],
    pub cps_b: [u8; 0x40],
    pub output: [u8; 12],
    pub ext: Vec<u8>,
    pub shared: Vec<u8>,
    pub eeprom_port: u16,
    pub eeprom: Eeprom,
    pub inputs: [u16; 3],
    pub a7: u32,
    pub other_a7: u32,
    pub supervisor: bool,
    pub mask: u8,
    pub interrupt_handler: Option<fn(&mut Machine<B>)>,
    pub stopped: Option<u32>,
    pub clock: u64,
    pub last_bus: u64,
    pub bus_trace: Option<Vec<BusEvent>>,
    pub writes_outside_work: u64,
    // The game's own part:
    pub board: B,
    // Private: the input queue, next_interrupt, interrupt_pending,
    // next_frame, the finished frames.
}
```

The hardware fields, the bus (`read8`/`read16`/`write8`/`write16`, the untimed `get*`/`set*`), `fetch`, `idle`, `boundary`, `interrupt`, `set_supervisor`, `stop`, `frame`, `take_frame`, `has_frame` and the input queue all move as they are on sfa-definitive's `main`. The cycle rules and their evidence comments move with them.

`Board` is a trait whose hooks are associated functions taking the whole machine. A hook can then borrow `m.board` and a hardware field such as `m.shared` at the same time, because they are separate fields:

```rust
pub trait Board: Sized {
    /// What one finished frame holds: the regions plus whatever else the
    /// game captures (QSound counts, the video latch, audio).
    type Frame;

    /// Run whatever else shares the bus (the sound CPU) up to `slice`.
    /// Called before a shared RAM access and before a frame is cut.
    fn sync(m: &mut Machine<Self>, slice: u64) {}
    /// Whether the frame now ending may be cut (the sound CPU may have stopped).
    fn can_cut(m: &Machine<Self>) -> bool { true }
    /// The frame at its checkpoint.
    fn capture(m: &mut Machine<Self>) -> Self::Frame;
    /// After the cut: latches the hardware takes at vblank.
    fn after_cut(m: &mut Machine<Self>) {}
    /// Bit 3 of 804041 changed: the sound CPU was released or held.
    fn sound_reset(m: &mut Machine<Self>, released: bool) {}
    /// After any write, timed or untimed (palette DMA at 80410a).
    fn after_write(m: &mut Machine<Self>, address: u32) {}
}
```

The machine does not know a game's region list or masks. `capture` builds those, as `Board::regions` did on the stranded branch. The stand-in bytes in shared RAM become a step in each game's own `power_on`, after `Machine::power_on`.

The input queue uses its own `InputChange { frame, port, mask, pressed }`, so the crate does not depend on the private `sfa-compare`. Each game converts its scenario events into it.

### The instruction forms

`ops.rs` moves whole. Each form becomes generic, `pub fn move_w_imm_abs<B: Board>(m: &mut Machine<B>, …)`, and the forms are monomorphised per game, so they cost nothing at run time. The forms keep their tests, which set `interrupt_handler` and check `boundary`. Those tests run on a test board with no hooks.

The six forms sf2-definitive's start-up slice wrote inline (listed in its `docs/reference/start-up.md`) join them, each with a short note on the bus order the bus log confirmed. One example is `move.l (An)+,-(An)`, which does its prefetch before its writes and writes the low word first.

### `Kernel<R>`: what the task framework can share

A scheduler loop is translated game code: it reads slot bytes at the game's addresses, on the game's cycles. That code stays in each game. What both games' Capcom kernels have in common, and what this crate can hold, is small:

```rust
/// How a task gives up the processor. `R` is the game's resume type: an
/// enum whose variants each name the original address they stand for.
pub enum Yield<R> {
    /// Asleep for `frames` passes; `ret` is the address after the call.
    Sleep { frames: u8, ret: u32, resume: R },
    /// The same sleep entered by a jump.
    SleepJmp { frames: u8, resume: R },
    /// Ready again on the next pass.
    Ready { ret: u32, resume: R },
    /// The task is over and its slot is free.
    End,
}

/// Each slot's Rust continuation (ADR 0017 in sf2-definitive, ADR 0015 in
/// sfa-definitive): the state the original parks on the task's stack.
pub struct Tasks<R, P, const N: usize> {
    parked: [Option<(R, P)>; N],
}

/// The loop the game translated, driven until a frame is finished.
pub trait Scheduler<B: Board> {
    type Stop;
    fn step(&mut self, m: &mut Machine<B>) -> Result<(), Self::Stop>;
    fn run_frame(&mut self, m: &mut Machine<B>) -> Result<(), Self::Stop> {
        while !m.has_frame() {
            self.step(m)?;
        }
        Ok(())
    }
}
```

`P` is the game's record of how a task was parked (for `sfa3`, which trap it went through). sfa-definitive's `Kernel` becomes its own `Scheduler` over `Tasks<Resume, Parked, 16>`.

This shape is only a guess until a second game uses it. The proposal is to land `Yield`, `Tasks` and `Scheduler` with sfa-definitive's kernel on them, then let sf2-definitive's scheduler slice (#144) confirm or change the shape before anyone else depends on it.

## The four questions

### 1. QSound and video stay behind as game hooks for now

They stay in sfa-definitive and connect through `sync`, `capture`, `after_cut` and `after_write`. The reasons:

- The renderer and QSound have their own step in the migration order, after the comparison harness. sf2-definitive has neither yet, so moving them now would publish code that only one game uses. That review would also wait on two more BSD-3-Clause provenance records.
- The hooks are where they will attach when they do move. Then the palette DMA trigger and the vblank latch, which are hardware behaviour, come into the machine and the hooks get thinner.

The cost is that a few lines of hardware timing (the palette DMA write at `80410a` and the object latch at the frame cut) stay inside sfa-definitive's hooks until then. Each one gets a comment pointing here.

### 2. sfa-engine migrates in expand-contract batches

Every batch is one commit on the sfa-definitive PR. Each must pass sfa-definitive's whole test suite, including the bus-log test in `tests/power_on.rs`, the sound CPU test and the claimed frames, with the dump and captures present and nothing skipped. The PR lists each batch's result.

1. **Expand, inside sfa-definitive.** Add `pub board: SfaBoard` to sfa's own `Machine`. Move into it `sound`, `sound_rom`, `sound_trace`, `audio`, `audio_pending`, `video`, `sprite_sources`, `qsound_count`, `a1` and `d2`. Rewrite the uses mechanically, so that `m.a1` becomes `m.board.a1` (about 220 sites for those two alone, done by script with no other change). Nothing moves between repositories yet.
2. **Hooks, inside sfa-definitive.** Add a local `Board` trait with the hooks above, implement it for `SfaBoard`, and route `sync_sound`, the `804041` reset, palette DMA and the frame cut through it. Turn `begin_sprite_list`, `note_sprites` and `note_unsourced` into an extension trait (`SfaMachine`) so their call sites keep the method syntax. `CapturedFrame` becomes `SfaBoard::Frame`.
3. **Switch.** Point sfa-engine at `cps-platform` by commit. `crate::machine` becomes `pub type Machine = cps2_machine::Machine<SfaBoard>;` plus re-exports of `BusEvent` and the rest, and keeps `work_mask`, `sound_mask`, `REGIONS` and `SfaBoard`. `crate::ops` and `crate::eeprom` become re-exports. A translated routine still writes `fn f(m: &mut Machine)` and reads `crate::machine`, `crate::ops` and `crate::eeprom`, so open branches that touch only routines still build. Branches that use the old field names (`m.a1`) need the batch 1 rename. The PR says so, and gives the one-line `sed` for it.
4. **Kernel.** Move `Kernel` onto `Tasks` and `Scheduler`. `Resume`, `After`, `FadeOutReturn`, `Parked`, the slot table and the loop stay in `kernel.rs`, and `Yield` becomes `cps2_machine::tasks::Yield<Resume>` behind a local type alias.
5. **Contract.** Delete the dead code in sfa-engine that the shims replaced. The shims stay until no open branch needs them (ADR 0001, decision 8).

There is one known behaviour difference to settle in batch 3. The stranded `cps2-machine` starts the CPS-A registers at MAME's values, so the first five are `9200`, `9000`, `9040`, `9080` and `9100`. sfa-definitive's `main` starts them at zero. sf2-definitive's frame claims need MAME's values. The stranded commit reported that sfa's tests passed with them, but that was before sfa's later claims, so batch 3 runs sfa's suite with MAME's values and reports the result. If anything fails, that is a question for the owner, not something to patch around.

### 3. sf2-definitive's `sfa-compare` pin moves to sfa-definitive's `main`, in its own PR

Yes, before #134's sf2-definitive PR, so that PR changes one thing. Since the merge base, `sfa-compare` on sfa-definitive's `main` has gained about 1,000 lines over nine files, mostly scenario inputs and reference-capture checks. The small PR moves the pin, runs sf2-definitive's whole suite including the bus-log test and the frame 44 claim, and fixes any API change it meets. After that, nothing in sf2-definitive points at the stranded branch except `cps2-machine`, which #134 then replaces.

### 4. How `eeprom.rs` is checked and recorded before it goes public

`eeprom.rs` models the 93C46 by matching MAME's bus log. Its comments describe what MAME's 93Cxx model does in particular cases: busy reporting while polling, and the level of DO after a read. The commit that introduced it says its busy times come from the bus log. None of that settles whether any code came from MAME's `eepromser.cpp` (BSD-3-Clause). The check:

1. Fetch the MAME source for the same release the projects use (tag `mame0289`), and record the tag and the paths read: `src/devices/machine/eepromser.cpp`, `eepromser.h`, `eeprom.cpp` and `eeprom.h`.
2. Read `eeprom.rs` side by side with them. Look for shared structure (the state machine's states and transitions laid out the same way), shared identifiers, shared comments, and constants that only make sense as copies.
3. Record the outcome in `PROVENANCE.md` under `cps2-machine`, with one of two results:
   - **Independent:** "behaviour matched against MAME 0.289's bus log; source compared with `eepromser.cpp` at `mame0289` on <date>; no structure, identifiers or comments taken." The file stays MIT OR Apache-2.0.
   - **Adapted:** the file gets the BSD-3-Clause header with the copyright holders named in `eepromser.cpp`, as `qsound.rs` and `video.rs` already have, and `PROVENANCE.md` lists it under "Ported code".
4. The Opus review of the cps-platform PR repeats step 2 on its own before it approves.

`machine.rs`, `ops.rs`, `kernel.rs` and `tasks.rs` get the same check against MAME's 68000 core (`m68kcpu.cpp` and its tables) and CPS-2 driver (`cps2.cpp`). Their comments cite MAME's bus log and memory map rather than its code. Nothing in `cps2-machine` comes from a dump: the ROM vectors and tables are read from the player's dump at run time, and the stand-in bytes stay in each game.

## Order of the PRs

1. This design, merged once the owner approves it.
2. sf2-definitive: move the `sfa-compare` pin to sfa-definitive's `main` (question 3).
3. sfa-definitive batches 1 and 2. Nothing goes public; they are refactors that keep the tests green.
4. cps-platform: the `cps2-machine` crate (machine, ops including the six sf2 forms, EEPROM, tasks), with its `PROVENANCE.md` section written first.
5. sfa-definitive batches 3 to 5, pinned to the candidate commit from step 4, with its pointer ADR.
6. sf2-definitive: re-pin `cps2-machine` to cps-platform, delete the six inline forms, and drop ADR 0018's pin.
7. `tools/every_game_check.py` on the candidate commit. Its report goes in the PRs from steps 4, 5 and 6.

## Decisions for the owner

- Whether QSound and video stay behind as game hooks (question 1). This design recommends it.
- Whether the task framework is the thin `Yield`/`Tasks`/`Scheduler` shape, landed now and confirmed by sf2-definitive's scheduler slice (#144). The other choice is to leave the task framework out of #134 and design it with #144.
- Open sfa-definitive branches that use renamed fields (`m.a1`, `m.sound`…) need a one-line rename after batch 1. Is that acceptable, or should batch 1 wait until those branches merge?
- The CPS-A power-on values: if sfa-definitive's suite fails with MAME's values in batch 3, which value does the shared machine use?
