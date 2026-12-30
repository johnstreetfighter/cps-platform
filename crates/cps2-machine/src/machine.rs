//! The CPS-2 board's memory and bus timing, as the main CPU sees them.
//!
//! The address ranges are the ones MAME 0.289 maps for the CPS-2 sets
//! `sfa3` and `ssf2xj`, which are the same. An access to an address that is
//! not modelled yet panics: that is a gap in the translation, never
//! something to paper over.
//!
//! Time is counted in CPU cycles at 11.8 MHz. A translated instruction
//! spends its cycles through [`Machine::fetch`], [`Machine::idle`] and the
//! bus accesses, in the order the 68000 performs them, so every access
//! lands on the cycle MAME stamps it with. The evidence cited below comes
//! from sfa-definitive's bus logs of `sfa3` (its
//! `docs/reference/power-on.md` and `docs/reference/scheduler.md`).
//!
//! [`Machine`] is the hardware and knows no game's ROM address. A game's
//! own state and behaviour live in its [`Board`], in [`Machine::board`],
//! and attach through the board's hooks.

use std::collections::VecDeque;

use crate::eeprom::Eeprom;

/// A frame lasts 0.016768 s, which is 197,862.4 cycles at 11.8 MHz. To
/// stay in whole numbers, five frames are 989,312 cycles.
pub const CYCLES_PER_5_FRAMES: u64 = 989_312;

/// Exact CPS-2 video refresh rate numerator (`8_000_000 / (512 * 262)` reduced
/// to `15_625 / 262`, about `59.637405 Hz`), matching MAME 0.289 `cps2.cpp`.
pub const FRAME_RATE_NUM: u64 = 15_625;

/// Exact CPS-2 video refresh rate denominator (`15_625 / 262 Hz`).
pub const FRAME_RATE_DEN: u64 = 262;

/// The cycle on which the first instruction after reset begins. For
/// `sfa3`, the first instruction writes an immediate word to the output
/// port at `400000`; MAME stamps that write at cycle 46, and it is the
/// instruction's fourth bus cycle.
const RESET_CYCLES: u64 = 34;

/// The CPS-A registers before the program writes any of them.
///
/// The first five, `9200`, `9000`, `9040`, `9080` and `9100`, are the
/// defaults MAME sets in `cps1_v.cpp` at `mame0289`, as its frame 0 dump of
/// `ssf2xj-baseline-01` shows them; the rest start at zero. They are the
/// baseline's choice, not ROM data and not a known fact about the chip:
/// what the real chip holds at power-on is not known. `ssf2xj` writes all
/// five within its first three frames and `sfa3` within its first, and
/// nothing reads them back.
const CPS_A_AT_POWER_ON: [u8; 0x40] = {
    let mut registers = [0u8; 0x40];
    registers[0] = 0x92;
    registers[2] = 0x90;
    registers[4] = 0x90;
    registers[5] = 0x40;
    registers[6] = 0x90;
    registers[7] = 0x80;
    registers[8] = 0x91;
    registers
};

/// One access outside the ROM, for checking against MAME's bus log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusEvent {
    pub clock: u64,
    /// The address of the word the access falls in.
    pub address: u32,
    /// The data, in its place within the word.
    pub data: u16,
    pub mask: u16,
    pub read: bool,
}

/// One change of the controls. A game turns its scenario's events into
/// these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputChange {
    /// Applied after this frame's checkpoint, as in the MAME driver.
    pub frame: u64,
    /// Which of IN0, IN1 and IN2: an index into [`Machine::inputs`].
    pub port: usize,
    /// The bits of the port the control drives.
    pub mask: u16,
    /// Whether the control is now held.
    pub pressed: bool,
}

/// What a game attaches to the CPS-2 machine: its own state, in
/// [`Machine::board`], and these hooks. Each hook takes the whole machine,
/// so it can borrow the board and a hardware field at once.
pub trait Board: Sized {
    /// What one finished frame holds.
    type Frame;

    /// Run whatever else shares the bus up to `slice`. Called before the
    /// main CPU touches the shared RAM and before a frame is cut. `slice`
    /// can be lower than in an earlier call: a write on the last cycle
    /// before a frame end first cuts the frame, which syncs to the frame's
    /// last slice boundary (262 for frame 0), and then syncs again to the
    /// write's own slice (261).
    fn sync(_m: &mut Machine<Self>, _slice: u64) {}

    /// Whether the frame now ending may be cut.
    fn can_cut(_m: &Machine<Self>) -> bool {
        true
    }

    /// The frame at its checkpoint.
    fn capture(m: &mut Machine<Self>) -> Self::Frame;

    /// After a frame is cut: what the hardware latches at vertical blank.
    fn after_cut(_m: &mut Machine<Self>) {}

    /// Bit 3 of `804041` changed: the sound CPU was released from reset
    /// (`released`) or put back in it.
    fn sound_reset(_m: &mut Machine<Self>, _released: bool) {}

    /// Called just before a byte or word write modifies memory, at the write's
    /// exact bus clock. Boards use this to flush pending raster partial updates
    /// before mid-frame video or tilemap writes land.
    fn before_write(_m: &mut Machine<Self>, _address: u32) {}

    /// After any write, timed or untimed. `m.clock` is still the cycle the
    /// write is stamped with. A game that will restart its sound CPU at a
    /// quiet point records its shared RAM writes here, against the slice its
    /// sound CPU will run next. That comes from the board's own `sync`
    /// calls, not from [`Machine::slice`]: the crate's documentation on
    /// ADR 0003 gives the rule and the two cases where they differ.
    fn after_write(_m: &mut Machine<Self>, _address: u32) {}
}

/// The CPS-2 hardware as the main CPU sees it, with the game's own part in
/// `board`.
pub struct Machine<B: Board> {
    /// `000000-3fffff`, data side.
    pub rom: Vec<u8>,
    /// The decrypted program bus, including PC-relative table operands.
    pub opcodes: Vec<u8>,
    /// `ff0000-ffffff`.
    pub work: Vec<u8>,
    /// `900000-92ffff`: video and palette RAM.
    pub gfx: Vec<u8>,
    /// Shares `objram1` and `objram2`.
    pub obj: [Vec<u8>; 2],
    /// The last value written to `8040e0`.
    pub obj_bank: u16,
    /// `804100-80413f`.
    pub cps_a: [u8; 0x40],
    /// `804140-80417f`.
    pub cps_b: [u8; 0x40],
    /// `400000-40000b`.
    pub output: [u8; 12],
    /// `660000-663fff`.
    pub ext: Vec<u8>,
    /// The RAM shared with the sound CPU: its `c000-cfff`, which the main
    /// CPU reaches through the low byte of each word at `618000-619fff`.
    pub shared: Vec<u8>,
    /// The last value written to the EEPROM port at `804040`.
    pub eeprom_port: u16,
    /// The serial EEPROM behind that port. It starts blank.
    pub eeprom: Eeprom,
    /// Ports IN0, IN1 and IN2 as the board reads them: a bit is 0 while its
    /// control is held. Bit 0 of IN2 is the EEPROM's data out and is
    /// supplied by the EEPROM, not from here.
    pub inputs: [u16; 3],
    input_events: VecDeque<InputChange>,
    /// How many bytes have been written outside work RAM.
    pub writes_outside_work: u64,
    /// The active stack pointer.
    pub a7: u32,
    /// The stack pointer of the mode the processor is not in.
    pub other_a7: u32,
    /// Whether the processor is in supervisor mode.
    pub supervisor: bool,
    /// The interrupt mask in the status register.
    pub mask: u8,
    /// The level 2 interrupt handler, once the scheduler is running.
    pub interrupt_handler: Option<fn(&mut Machine<B>)>,
    /// The next frame end that will raise the interrupt.
    next_interrupt: u64,
    /// The interrupt has been raised and not yet taken.
    interrupt_pending: bool,
    /// The original program counter of untranslated code that was reached.
    pub stopped: Option<u32>,
    /// CPU cycles since reset.
    pub clock: u64,
    /// The cycle on which the most recent bus cycle started.
    pub last_bus: u64,
    /// The next frame whose end has not been reached.
    next_frame: u64,
    /// What the board captured at the end of each finished frame.
    finished: VecDeque<B::Frame>,
    /// When set, every access outside the ROM is recorded.
    pub bus_trace: Option<Vec<BusEvent>>,
    /// What belongs to the game rather than to the CPS-2 hardware.
    pub board: B,
}

/// A copy of the whole machine, the board included. A derive would bound
/// only `B`, and the finished frames also need `B::Frame: Clone`.
impl<B> Clone for Machine<B>
where
    B: Board + Clone,
    B::Frame: Clone,
{
    fn clone(&self) -> Self {
        Self {
            rom: self.rom.clone(),
            opcodes: self.opcodes.clone(),
            work: self.work.clone(),
            gfx: self.gfx.clone(),
            obj: self.obj.clone(),
            obj_bank: self.obj_bank,
            cps_a: self.cps_a,
            cps_b: self.cps_b,
            output: self.output,
            ext: self.ext.clone(),
            shared: self.shared.clone(),
            eeprom_port: self.eeprom_port,
            eeprom: self.eeprom.clone(),
            inputs: self.inputs,
            input_events: self.input_events.clone(),
            writes_outside_work: self.writes_outside_work,
            a7: self.a7,
            other_a7: self.other_a7,
            supervisor: self.supervisor,
            mask: self.mask,
            interrupt_handler: self.interrupt_handler,
            next_interrupt: self.next_interrupt,
            interrupt_pending: self.interrupt_pending,
            stopped: self.stopped,
            clock: self.clock,
            last_bus: self.last_bus,
            next_frame: self.next_frame,
            finished: self.finished.clone(),
            bus_trace: self.bus_trace.clone(),
            board: self.board.clone(),
        }
    }
}

impl<B: Board> Machine<B> {
    /// Power-on state. MAME starts every RAM at zero: the frame 0 and frame
    /// 1 dumps of `sfa3-boot-01` are all zero in work RAM, object RAM, the
    /// extra RAM, the CPS-B registers and every part of video RAM the reset
    /// code has not reached. The CPS-A registers start at MAME's own values
    /// (`CPS_A_AT_POWER_ON`).
    pub fn new(rom: Vec<u8>, opcodes: Vec<u8>, board: B) -> Self {
        Self {
            rom,
            opcodes,
            work: vec![0; 0x1_0000],
            gfx: vec![0; 0x3_0000],
            obj: [vec![0; 0x2000], vec![0; 0x2000]],
            obj_bank: 0,
            cps_a: CPS_A_AT_POWER_ON,
            cps_b: [0; 0x40],
            output: [0; 12],
            ext: vec![0; 0x4000],
            shared: vec![0; 0x1000],
            eeprom_port: 0,
            eeprom: Eeprom::blank(),
            inputs: [0xffff; 3],
            input_events: VecDeque::new(),
            writes_outside_work: 0,
            a7: 0,
            other_a7: 0,
            supervisor: true,
            mask: 7,
            interrupt_handler: None,
            next_interrupt: 1,
            interrupt_pending: false,
            stopped: None,
            clock: RESET_CYCLES,
            last_bus: 0,
            next_frame: 0,
            finished: VecDeque::new(),
            bus_trace: None,
            board,
        }
    }

    /// How many frames have been cut: the index of the next frame to end.
    pub fn frames_cut(&self) -> u64 {
        self.next_frame
    }

    /// The start of an instruction: the one place an interrupt is taken.
    ///
    /// The level 2 interrupt is raised each time a frame ends and stays
    /// raised until it is taken. The processor samples it at the start of
    /// the last bus cycle of each instruction, and takes it at the boundary
    /// that follows when the mask is below 2.
    ///
    /// The evidence is in the bus log. An instruction that ends with a bus
    /// cycle, such as a taken `dbra`, is followed by the interrupt when it
    /// was raised 3.4 cycles before the boundary (frames 184, 234 and
    /// others) and not when it was raised 3.0 before (frame 130). After a
    /// `trap`, which ends with an internal period, 3.4 is not enough (frame
    /// 679). Sampling at the start of the last bus cycle explains both,
    /// with the same offset of a little under one cycle that decides which
    /// accesses a checkpoint sees: the interrupt counts when it was raised
    /// no more than 0.8 of a cycle after that bus cycle is stamped.
    pub fn boundary(&mut self) {
        let sampled = self.last_bus * 5 + 4;
        if self.next_interrupt * CYCLES_PER_5_FRAMES <= sampled {
            self.interrupt_pending = true;
            self.next_interrupt = sampled / CYCLES_PER_5_FRAMES + 1;
        }
        if self.interrupt_pending && self.mask < 2 {
            if let Some(handler) = self.interrupt_handler {
                self.interrupt(handler);
            }
        }
    }

    /// The slice the clock is in. MAME runs the two CPUs a scanline at a
    /// time, the main CPU first: 262 slices to a frame, 1,310 to five.
    pub fn slice(&self) -> u64 {
        self.clock * 1310 / CYCLES_PER_5_FRAMES
    }

    fn before_access(&mut self, address: u32) {
        while self.input_events.front().is_some_and(|event| {
            (u128::from(self.clock) + 1) * 5 > (u128::from(event.frame) + 1) * u128::from(CYCLES_PER_5_FRAMES)
        }) {
            let event = self.input_events.pop_front().unwrap();
            if event.pressed {
                self.inputs[event.port] &= !event.mask;
            } else {
                self.inputs[event.port] |= event.mask;
            }
        }
        if (0x61_8000..=0x61_9fff).contains(&address) {
            let slice = self.slice();
            B::sync(self, slice);
        }
    }

    /// Install scenario inputs before power-on. Timing follows the CPU
    /// clock, including turns that run past a frame returned to the caller.
    pub fn schedule_inputs(&mut self, events: Vec<InputChange>) {
        assert_eq!(self.clock, RESET_CYCLES, "schedule scenario inputs before running the board");
        self.input_events = events.into();
    }

    /// Queue one change of the controls while the board is running. It is
    /// applied by the same rule as a scenario's inputs, so `event.frame`
    /// must not be earlier than any event already queued.
    pub fn queue_input(&mut self, event: InputChange) {
        debug_assert!(self.input_events.back().is_none_or(|last| last.frame <= event.frame));
        self.input_events.push_back(event);
    }

    /// Record that untranslated code at `pc` was reached. The first one
    /// stands.
    pub fn stop(&mut self, pc: u32) {
        self.stopped.get_or_insert(pc);
    }

    /// Change between the supervisor and user stacks.
    pub fn set_supervisor(&mut self, supervisor: bool) {
        if self.supervisor != supervisor {
            std::mem::swap(&mut self.a7, &mut self.other_a7);
            self.supervisor = supervisor;
        }
    }

    /// Take the level 2 interrupt.
    ///
    /// Timing from the bus log MAME gives: the low word of the return
    /// address is pushed 6 cycles after the boundary. The interrupt is
    /// autovectored, so the processor then waits for its E clock, which
    /// has a period of 10 cycles: the status register is pushed on the
    /// first cycle that is 18 or more after the first push and one short
    /// of a multiple of 10. The high word follows 4 cycles later and the
    /// handler starts 26 cycles after the status register is pushed. In
    /// frame 100 the three pushes are on cycles 19,963,036, 19,963,059 and
    /// 19,963,063, and in frame 101 on 19,984,171, 19,984,189 and
    /// 19,984,193.
    ///
    /// The values pushed land on the supervisor stack, which is not
    /// reproduced, so zeros stand for them.
    fn interrupt(&mut self, handler: fn(&mut Machine<B>)) {
        let (mask, supervisor) = (self.mask, self.supervisor);
        self.interrupt_pending = false;
        self.set_supervisor(true);
        self.idle(3);
        let first = self.clock;
        self.write16(self.a7 - 2, 0);
        let mut second = first + 18;
        while second % 10 != 9 {
            second += 1;
        }
        self.clock = second;
        self.write16(self.a7 - 6, 0);
        self.write16(self.a7 - 4, 0);
        self.a7 -= 6;
        // The entry ends with the two fetches that fill the prefetch queue.
        self.clock = second + 26;
        self.last_bus = self.clock - 4;
        self.mask = 2;
        handler(self);
        self.mask = mask;
        self.set_supervisor(supervisor);
    }

    /// The frame the clock is in.
    pub fn frame(&self) -> u64 {
        self.clock * 5 / CYCLES_PER_5_FRAMES
    }

    /// `words` program fetches, four cycles each.
    pub fn fetch(&mut self, words: u64) {
        if words > 0 {
            self.last_bus = self.clock + 4 * (words - 1);
        }
        self.clock += 4 * words;
    }

    /// `periods` idle periods of two cycles each.
    pub fn idle(&mut self, periods: u64) {
        self.clock += 2 * periods;
    }

    fn record(&mut self, address: u32, data: u16, mask: u16, read: bool) {
        if address >= 0x40_0000 {
            if let Some(trace) = self.bus_trace.as_mut() {
                trace.push(BusEvent { clock: self.clock, address: address & !1, data, mask, read });
            }
        }
    }

    /// The object RAM share a `708000` access reaches under the current
    /// bank: `objram1` with bank 1, `objram2` with bank 0.
    ///
    /// At frame 63 of `sfa3-boot-01` the RAM test's pattern shows in `obj1`
    /// while the bank is 1. At frame 116 the words written at `01b146`
    /// under bank 0 show in `obj2`, and a frame later the same writes under
    /// bank 1 show in `obj1`.
    pub fn object_share(&self) -> usize {
        usize::from(self.obj_bank & 1 == 0)
    }

    fn peek8(&self, address: u32) -> u8 {
        match address {
            0x00_0000..=0x3f_ffff => self.rom[address as usize],
            // Only the low byte of each word is the shared RAM. What the
            // high byte reads as has not been observed.
            0x61_8000..=0x61_9fff if address & 1 == 1 => self.shared[((address - 0x61_8000) >> 1) as usize],
            0x70_8000..=0x70_9fff => self.obj[self.object_share()][(address - 0x70_8000) as usize],
            0x80_4000 => (self.inputs[0] >> 8) as u8,
            0x80_4001 => self.inputs[0] as u8,
            0x80_4010 => (self.inputs[1] >> 8) as u8,
            0x80_4011 => self.inputs[1] as u8,
            // Bit 0 of IN2 is the EEPROM's data out.
            0x80_4020 => (self.inputs[2] >> 8) as u8,
            0x80_4021 => (self.inputs[2] as u8 & 0xfe) | u8::from(self.eeprom.data_out(self.clock)),
            // The QSound volume port. MAME's bus log shows e021 with the
            // volume at its default.
            0x80_4030 => 0xe0,
            0x80_4031 => 0x21,
            0x90_0000..=0x92_ffff => self.gfx[(address - 0x90_0000) as usize],
            0xff_0000..=0xff_ffff => self.work[(address - 0xff_0000) as usize],
            _ => panic!("read of unmodelled address {address:06x}"),
        }
    }

    /// A byte read: one bus cycle.
    pub fn read8(&mut self, address: u32) -> u8 {
        self.before_access(address);
        let value = self.peek8(address);
        let (data, mask) = if address & 1 == 0 {
            (u16::from(value) << 8, 0xff00)
        } else {
            (u16::from(value), 0x00ff)
        };
        self.record(address, data, mask, true);
        self.last_bus = self.clock;
        self.clock += 4;
        value
    }

    /// A word read: one bus cycle.
    pub fn read16(&mut self, address: u32) -> u16 {
        self.before_access(address);
        let value = u16::from_be_bytes([self.peek8(address), self.peek8(address + 1)]);
        self.record(address, value, 0xffff, true);
        self.last_bus = self.clock;
        self.clock += 4;
        value
    }

    /// Snapshot every frame whose end the clock has reached.
    ///
    /// An access stamped on cycle `c` is part of a frame when `c + 1` is not
    /// past the frame's end. Across the 80 frame ends in MAME's bus log of
    /// `sfa3-boot-01`, every access stamped 1.2 cycles or more before the
    /// end is seen by that frame's checkpoint, and every one stamped 0.8
    /// cycles or less before it is not. Stamps are even and frame ends fall
    /// on fifths of a cycle, so no case lies between.
    fn cut_frames(&mut self) {
        while (self.clock + 1) * 5 > (self.next_frame + 1) * CYCLES_PER_5_FRAMES {
            // A frame ends on a slice boundary. Whatever else shares the bus
            // runs up to it first, and a frame it could not finish is not cut.
            B::sync(self, (self.next_frame + 1) * 262);
            if !B::can_cut(self) {
                return;
            }
            let frame = B::capture(self);
            self.finished.push_back(frame);
            B::after_cut(self);
            self.next_frame += 1;
        }
    }

    fn store(&mut self, address: u32, value: u8) {
        if address < 0xff_0000 {
            self.writes_outside_work += 1;
        }
        match address {
            0x40_0000..=0x40_000b => self.output[(address - 0x40_0000) as usize] = value,
            0x61_8000..=0x61_9fff => {
                if address & 1 == 1 {
                    self.shared[((address - 0x61_8000) >> 1) as usize] = value;
                }
            }
            0x70_8000..=0x70_9fff => {
                let share = self.object_share();
                self.obj[share][(address - 0x70_8000) as usize] = value;
            }
            // The EEPROM port. Its three lines are in the high byte.
            0x80_4040 => {
                self.eeprom_port = (self.eeprom_port & 0x00ff) | (u16::from(value) << 8);
                self.eeprom.write_port(self.eeprom_port, self.clock);
            }
            0x80_4041 => {
                // Bit 3 holds the sound CPU in reset while it is clear.
                let released = self.eeprom_port & 0x0008 == 0 && value & 0x08 != 0;
                let held = self.eeprom_port & 0x0008 != 0 && value & 0x08 == 0;
                self.eeprom_port = (self.eeprom_port & 0xff00) | u16::from(value);
                if released || held {
                    B::sound_reset(self, released);
                }
            }
            // MAME maps this word as a write that does nothing.
            0x80_40a0 | 0x80_40a1 => {}
            0x80_40e0 => self.obj_bank = (self.obj_bank & 0x00ff) | (u16::from(value) << 8),
            0x80_40e1 => self.obj_bank = (self.obj_bank & 0xff00) | u16::from(value),
            0x80_4100..=0x80_413f => self.cps_a[(address - 0x80_4100) as usize] = value,
            0x80_4140..=0x80_417f => self.cps_b[(address - 0x80_4140) as usize] = value,
            0x90_0000..=0x92_ffff => self.gfx[(address - 0x90_0000) as usize] = value,
            0xff_0000..=0xff_ffff => self.work[(address - 0xff_0000) as usize] = value,
            _ => panic!("write of unmodelled address {address:06x}"),
        }
    }

    fn before_write(&mut self, address: u32) {
        B::before_write(self, address);
    }

    fn after_write(&mut self, address: u32) {
        B::after_write(self, address);
    }

    /// A byte write: one bus cycle.
    pub fn write8(&mut self, address: u32, value: u8) {
        self.cut_frames();
        self.before_access(address);
        let (data, mask) = if address & 1 == 0 {
            (u16::from(value) << 8, 0xff00)
        } else {
            (u16::from(value), 0x00ff)
        };
        self.record(address, data, mask, false);
        self.before_write(address);
        self.store(address, value);
        self.after_write(address);
        self.last_bus = self.clock;
        self.clock += 4;
    }

    /// A word write: one bus cycle.
    pub fn write16(&mut self, address: u32, value: u16) {
        self.cut_frames();
        self.before_access(address);
        self.record(address, value, 0xffff, false);
        self.before_write(address);
        let [high, low] = value.to_be_bytes();
        self.store(address, high);
        self.store(address + 1, low);
        self.after_write(address);
        self.last_bus = self.clock;
        self.clock += 4;
    }

    // Untimed access, for code that runs after the interrupt and is done
    // long before the frame ends: no cycles are spent and nothing is traced.

    pub fn get8(&self, address: u32) -> u8 {
        self.peek8(address)
    }

    pub fn get16(&self, address: u32) -> u16 {
        u16::from_be_bytes([self.peek8(address), self.peek8(address + 1)])
    }

    pub fn get32(&self, address: u32) -> u32 {
        (u32::from(self.get16(address)) << 16) | u32::from(self.get16(address + 2))
    }

    pub fn set8(&mut self, address: u32, value: u8) {
        self.store(address, value);
        self.after_write(address);
    }

    pub fn set16(&mut self, address: u32, value: u16) {
        let [high, low] = value.to_be_bytes();
        self.store(address, high);
        self.store(address + 1, low);
        self.after_write(address);
    }

    pub fn set32(&mut self, address: u32, value: u32) {
        self.set16(address, (value >> 16) as u16);
        self.set16(address + 2, value as u16);
    }

    /// The oldest finished frame not yet taken, if any.
    pub fn take_frame(&mut self) -> Option<B::Frame> {
        self.cut_frames();
        self.finished.pop_front()
    }

    /// Whether a finished frame is waiting to be taken.
    pub fn has_frame(&mut self) -> bool {
        self.cut_frames();
        !self.finished.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::and_ccr;
    use crate::test_board::{machine, Bare};

    fn entered(m: &mut Machine<Bare>) {
        m.stopped = Some(0x18);
    }

    /// A machine about to run an instruction at `start`, with the mask down
    /// and a handler that only notes it was entered.
    fn ready(start: u64) -> Machine<Bare> {
        let mut m = machine(0);
        m.clock = start;
        m.last_bus = start - 4;
        m.a7 = 0xff_7000;
        m.mask = 0;
        m.interrupt_handler = Some(entered);
        m
    }

    #[test]
    fn the_cps_a_registers_start_at_mames_values() {
        let m = machine(0);
        assert_eq!(&m.cps_a[..10], &[0x92, 0x00, 0x90, 0x00, 0x90, 0x40, 0x90, 0x80, 0x91, 0x00]);
        assert!(m.cps_a[10..].iter().all(|&b| b == 0));
        assert!(m.cps_b.iter().all(|&b| b == 0));
    }

    #[test]
    fn the_interrupt_waits_while_the_mask_is_up_and_stays_raised() {
        let mut m = ready(197_850);
        m.mask = 2;
        and_ccr(&mut m);
        m.boundary();
        assert!(m.stopped.is_none());
        assert!(m.interrupt_pending);
        m.mask = 1;
        m.boundary();
        assert!(m.stopped.is_some());
        assert!(!m.interrupt_pending);
    }

    #[test]
    fn without_a_handler_the_interrupt_is_never_taken() {
        let mut m = ready(197_850);
        m.interrupt_handler = None;
        and_ccr(&mut m);
        m.boundary();
        assert!(m.stopped.is_none());
        assert!(m.interrupt_pending);
    }

    #[test]
    fn inputs_change_after_their_frames_checkpoint() {
        let mut m = machine(0);
        m.schedule_inputs(vec![
            InputChange { frame: 0, port: 0, mask: 0x0010, pressed: true },
            InputChange { frame: 1, port: 0, mask: 0x0010, pressed: false },
        ]);
        // Frame 0 ends at 197,862.4: an access stamped 1.2 cycles before it
        // is still in frame 0, and one stamped 0.8 before it is not.
        m.clock = 197_861;
        assert_eq!(m.read16(0x80_4000), 0xffff);
        m.clock = 197_862;
        assert_eq!(m.read16(0x80_4000), 0xffef);
        m.clock = 2 * 197_863;
        assert_eq!(m.read16(0x80_4000), 0xffff);
    }

    /// A stand-in sound CPU that runs one slice at a time and notes what it
    /// sees in the first two bytes of shared RAM on each slice.
    #[derive(Clone, Default, Debug, PartialEq)]
    struct Sound {
        /// The slice it runs next.
        next: u64,
        seen: Vec<(u64, u8, u8)>,
    }

    impl Sound {
        fn run_to(&mut self, slice: u64, shared: &[u8]) {
            while self.next < slice {
                self.seen.push((self.next, shared[0], shared[1]));
                self.next += 1;
            }
        }
    }

    /// Records the main CPU's shared RAM writes by ADR 0003's rule: against
    /// the slice the sound CPU runs next, which only its own sync calls
    /// tell it.
    #[derive(Clone, Default)]
    struct Recorder {
        sound: Sound,
        /// `(slice the sound CPU runs next, Machine::slice(), offset, value)`.
        writes: Vec<(u64, u64, usize, u8)>,
        synced_to: Vec<u64>,
    }

    impl Board for Recorder {
        type Frame = u64;
        fn sync(m: &mut Machine<Self>, slice: u64) {
            m.board.synced_to.push(slice);
            m.board.sound.run_to(slice, &m.shared);
        }
        fn capture(m: &mut Machine<Self>) -> u64 {
            m.frames_cut()
        }
        fn after_write(m: &mut Machine<Self>, address: u32) {
            if (0x61_8000..=0x61_9fff).contains(&address) {
                let offset = ((address - 0x61_8000) >> 1) as usize;
                let (next, slice) = (m.board.sound.next, m.slice());
                m.board.writes.push((next, slice, offset, m.shared[offset]));
            }
        }
    }

    fn recorder() -> Machine<Recorder> {
        Machine::new(Vec::new(), Vec::new(), Recorder::default())
    }

    #[test]
    fn a_replay_by_the_next_slice_rule_matches_at_a_frame_edge() {
        let mut m = recorder();
        // Frame 0 ends at 197,862.4. A write stamped 197,862 belongs to frame
        // 1, so it cuts frame 0 first, which runs the sound CPU through slice
        // 261, and then syncs to the write's own slice, 261.
        m.clock = 197_862;
        m.write16(0x61_8000, 0x0011);
        assert_eq!(m.board.synced_to, vec![262, 261]);
        // An untimed write does not sync, so it lands far ahead of the sound
        // CPU, which still runs slice 262 next.
        m.clock = 297_862;
        m.set8(0x61_8003, 0x22);
        // A byte write to the even half of a word reaches after_write with
        // the same address a word write would, and stores nothing.
        m.clock = 300_000;
        m.write8(0x61_8000, 0x99);
        m.clock = 350_000;
        m.write8(0x61_8001, 0x33);
        // Run the sound CPU to the end of frame 2.
        m.clock = 3 * 197_863;
        assert!(m.has_frame());

        assert_eq!(
            m.board.writes,
            vec![(262, 261, 0, 0x11), (262, 394, 1, 0x22), (397, 397, 0, 0x11), (463, 463, 0, 0x33)]
        );
        // Restart the sound CPU at its quiet point (power-on here) and replay
        // the writes against the slice it ran next. It sees exactly what it
        // saw the first time.
        let (mut sound, mut shared) = (Sound::default(), vec![0u8; 0x1000]);
        for &(next, _, offset, value) in &m.board.writes {
            sound.run_to(next, &shared);
            shared[offset] = value;
        }
        sound.run_to(m.board.sound.next, &shared);
        assert_eq!(sound, m.board.sound);
        assert_eq!(&shared[..2], &m.shared[..2]);

        // Replaying against Machine::slice() instead gets the frame edge
        // wrong: the sound CPU would see 0x11 one slice early, in slice 261.
        let (mut wrong, mut shared) = (Sound::default(), vec![0u8; 0x1000]);
        for &(_, slice, offset, value) in &m.board.writes {
            wrong.run_to(slice, &shared);
            shared[offset] = value;
        }
        wrong.run_to(m.board.sound.next, &shared);
        assert_ne!(wrong, m.board.sound);
    }

    /// Notes every hook call, and refuses a cut while `hold` is set.
    #[derive(Default)]
    struct Log {
        calls: Vec<String>,
        hold: bool,
    }

    impl Board for Log {
        type Frame = u64;
        fn sync(m: &mut Machine<Self>, slice: u64) {
            m.board.calls.push(format!("sync {slice}"));
        }
        fn can_cut(m: &Machine<Self>) -> bool {
            !m.board.hold
        }
        fn capture(m: &mut Machine<Self>) -> u64 {
            m.board.calls.push("capture".into());
            m.frames_cut()
        }
        fn after_cut(m: &mut Machine<Self>) {
            m.board.calls.push("after_cut".into());
        }
        fn sound_reset(m: &mut Machine<Self>, released: bool) {
            m.board.calls.push(format!("sound_reset {released}"));
        }
        fn before_write(m: &mut Machine<Self>, address: u32) {
            if address == 0xff_0000 {
                let old = m.get16(address);
                m.board.calls.push(format!("before_write {address:06x} old={old} clk={}", m.clock));
            }
        }
        fn after_write(m: &mut Machine<Self>, address: u32) {
            if address == 0xff_0000 {
                let new = m.get16(address);
                m.board.calls.push(format!("after_write {address:06x} new={new}"));
            } else {
                m.board.calls.push(format!("after_write {address:06x}"));
            }
        }
    }

    #[test]
    fn a_cut_calls_sync_then_capture_then_after_cut_before_the_write() {
        let mut m = Machine::new(Vec::new(), Vec::new(), Log::default());
        m.clock = 197_862;
        m.write16(0xff_0000, 1);
        assert_eq!(
            m.board.calls,
            ["sync 262", "capture", "after_cut", "before_write ff0000 old=0 clk=197862", "after_write ff0000 new=1"]
        );
        assert_eq!(m.take_frame(), Some(0));
    }

    #[test]
    fn a_frame_the_board_cannot_finish_is_not_cut() {
        let mut m = Machine::new(Vec::new(), Vec::new(), Log { hold: true, ..Log::default() });
        m.clock = 197_862;
        m.write16(0xff_0000, 1);
        assert_eq!(
            m.board.calls,
            ["sync 262", "before_write ff0000 old=0 clk=197862", "after_write ff0000 new=1"]
        );
        assert!(!m.has_frame());
        assert_eq!(m.frames_cut(), 0);
        // Once the board can finish it, the frame is cut.
        m.board.hold = false;
        assert_eq!(m.take_frame(), Some(0));
    }

    #[test]
    fn sound_reset_fires_when_bit_3_of_804041_changes() {
        let mut m = Machine::new(Vec::new(), Vec::new(), Log::default());
        m.write8(0x80_4041, 0x08);
        m.write8(0x80_4041, 0x0c);
        m.write8(0x80_4041, 0x04);
        m.write16(0x80_4040, 0x0008);
        assert_eq!(
            m.board.calls,
            [
                "sound_reset true",
                "after_write 804041",
                "after_write 804041",
                "sound_reset false",
                "after_write 804041",
                "sound_reset true",
                "after_write 804040",
            ]
        );
    }

    #[test]
    fn a_clone_carries_on_exactly_as_the_original() {
        let mut m = recorder();
        m.schedule_inputs(vec![InputChange { frame: 2, port: 1, mask: 0x0001, pressed: true }]);
        m.interrupt_handler = Some(|m: &mut Machine<Recorder>| m.write16(0xff_0000, 0x0001));
        m.mask = 0;
        m.a7 = 0xff_7000;
        m.clock = 197_900;
        m.write16(0x61_8000, 0x0042);
        let mut copy = m.clone();
        for machine in [&mut m, &mut copy] {
            assert_eq!(machine.get16(0xff_0000), 0);
            machine.clock = 3 * 197_863;
            machine.last_bus = machine.clock - 4;
            machine.boundary();
            // The interrupt handler ran on this copy.
            assert_eq!(machine.get16(0xff_0000), 1);
            machine.write16(0x61_8002, 0x0007);
            machine.read16(0x80_4010);
        }
        assert_eq!(m.clock, copy.clock);
        assert_eq!(m.inputs, copy.inputs);
        assert_eq!(m.inputs[1], 0xfffe);
        assert_eq!(m.work, copy.work);
        assert_eq!(m.shared, copy.shared);
        assert_eq!(m.board.writes, copy.board.writes);
        assert_eq!(m.board.synced_to, copy.board.synced_to);
        assert_eq!(m.board.sound, copy.board.sound);
        let frames = |m: &mut Machine<Recorder>| std::iter::from_fn(|| m.take_frame()).collect::<Vec<_>>();
        assert_eq!(frames(&mut m), frames(&mut copy));
    }

    #[test]
    fn frame_rate_matches_cycles_per_five_frames() {
        assert_eq!(
            5 * 11_800_000 * FRAME_RATE_DEN,
            CYCLES_PER_5_FRAMES * FRAME_RATE_NUM
        );
    }
}
