//! The board's serial EEPROM: a 93C46 holding 64 sixteen-bit words.
//!
//! The program drives it through three bits of the port at `804040` and
//! reads its data out on bit 0 of `804020`. Every level it returns to the
//! program is checked against MAME's bus log by the games' power-on tests,
//! so this follows the behaviour MAME shows where a real part and MAME
//! could differ: when the busy line clears.

/// Bits of the port at `804040`.
const DI: u16 = 0x1000;
const CLK: u16 = 0x2000;
const CS: u16 = 0x4000;

/// An erase is busy for 1 ms and a write for 1.75 ms, counted in CPU cycles
/// at 11.8 MHz from the clock edge that completes the command. Across the
/// 64 erases and 64 writes in MAME's log, the program still reads busy
/// 11,668 cycles after an erase completes and reads ready at 11,928; for a
/// write the two figures are 20,492 and 20,752.
const ERASE_CYCLES: u64 = 11_800;
const WRITE_CYCLES: u64 = 20_650;

const ADDRESS_BITS: u32 = 6;
const DATA_BITS: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Chip select is low.
    Idle,
    WaitForStart,
    Command,
    Reading,
    WriteData,
    /// A command has finished and nothing more is expected until chip
    /// select drops.
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eeprom {
    pub words: [u16; 64],
    port: u16,
    state: State,
    accumulated: u32,
    count: u32,
    address: usize,
    shift: u16,
    data_out: bool,
    write_enabled: bool,
    /// The cycle on which the last erase or write stops being busy.
    busy_until: u64,
}

impl Eeprom {
    /// A blank part: every word reads `ffff`.
    pub fn blank() -> Self {
        Self {
            words: [0xffff; 64],
            port: 0,
            state: State::Idle,
            accumulated: 0,
            count: 0,
            address: 0,
            shift: 0,
            data_out: true,
            write_enabled: false,
            busy_until: 0,
        }
    }

    /// The program wrote `value` to `804040` on cycle `now`.
    pub fn write_port(&mut self, value: u16, now: u64) {
        let previous = self.port;
        self.port = value;
        if (previous ^ value) & CS != 0 {
            self.state = if value & CS != 0 { State::WaitForStart } else { State::Idle };
        }
        if previous & CLK == 0 && value & CLK != 0 {
            self.clock_rise(value & DI != 0, now);
        }
    }

    fn clock_rise(&mut self, di: bool, now: u64) {
        match self.state {
            State::Idle | State::Done => {}
            State::WaitForStart => {
                // A start bit is ignored while the part is busy. The program
                // leaves the last data bit on the line while it polls after
                // a write, and MAME still reports busy through those polls.
                if di && now >= self.busy_until {
                    self.state = State::Command;
                    self.accumulated = 0;
                    self.count = 0;
                }
            }
            State::Command => {
                self.accumulated = (self.accumulated << 1) | u32::from(di);
                self.count += 1;
                if self.count == 2 + ADDRESS_BITS {
                    self.run_command(now);
                }
            }
            State::WriteData => {
                self.accumulated = (self.accumulated << 1) | u32::from(di);
                self.count += 1;
                if self.count == DATA_BITS {
                    if self.write_enabled {
                        self.words[self.address] = self.accumulated as u16;
                        self.busy_until = now + WRITE_CYCLES;
                    }
                    self.state = State::Done;
                }
            }
            State::Reading => {
                self.data_out = self.shift & 0x8000 != 0;
                self.shift <<= 1;
                self.count += 1;
                if self.count == DATA_BITS {
                    // The part carries on into the next word.
                    self.address = (self.address + 1) & 0x3f;
                    self.shift = self.words[self.address];
                    self.count = 0;
                }
            }
        }
    }

    fn run_command(&mut self, now: u64) {
        let opcode = self.accumulated >> ADDRESS_BITS;
        self.address = (self.accumulated & 0x3f) as usize;
        match opcode {
            // Read: a dummy zero now, then the word, high bit first.
            0b10 => {
                self.shift = self.words[self.address];
                self.data_out = false;
                self.count = 0;
                self.state = State::Reading;
            }
            // Write: sixteen data bits follow.
            0b01 => {
                self.accumulated = 0;
                self.count = 0;
                self.state = State::WriteData;
            }
            // Erase.
            0b11 => {
                if self.write_enabled {
                    self.words[self.address] = 0xffff;
                    self.busy_until = now + ERASE_CYCLES;
                }
                self.state = State::Done;
            }
            // The top two address bits pick one of four more commands.
            _ => {
                match self.address >> 4 {
                    0b11 => self.write_enabled = true,
                    0b00 => self.write_enabled = false,
                    other => panic!("EEPROM command 00 {other:02b} (erase all or write all) is not modelled"),
                }
                self.state = State::Done;
            }
        }
    }

    /// The level on the data out line on cycle `now`.
    ///
    /// With chip select high and no command started, the line shows whether
    /// the last erase or write has finished.
    pub fn data_out(&self, now: u64) -> bool {
        match self.state {
            // With chip select low the line reads high. `sfa3`'s interrupt
            // handler reads IN2 every frame with the part deselected, and
            // MAME returns 1 there after a read whose last bit was 0.
            State::Idle => true,
            State::WaitForStart => now >= self.busy_until,
            State::Reading => self.data_out,
            // MAME's 93Cxx model pulls DO high in command, write-data
            // and completed states, and MAME's bus log is consistent with
            // that. A poll can enter Command on the first clock after busy
            // ends while DI is still high.
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clock `bits` of `value` in, high bit first, as the program does.
    fn send(eeprom: &mut Eeprom, value: u32, bits: u32, now: &mut u64) {
        for bit in (0..bits).rev() {
            let di = if value >> bit & 1 != 0 { DI } else { 0 };
            eeprom.write_port(CS | di, *now);
            eeprom.write_port(CS | CLK | di, *now + 10);
            eeprom.write_port(CS | di, *now + 20);
            *now += 30;
        }
    }

    fn read_word(eeprom: &mut Eeprom, address: u32, now: &mut u64) -> u16 {
        eeprom.write_port(CS, *now);
        send(eeprom, 0b110_000000 | address, 10, now);
        let mut word = 0;
        for _ in 0..16 {
            eeprom.write_port(CS | CLK, *now);
            eeprom.write_port(CS, *now + 10);
            word = (word << 1) | u16::from(eeprom.data_out(*now + 20));
            *now += 30;
        }
        eeprom.write_port(0, *now);
        word
    }

    #[test]
    fn a_blank_part_reads_all_ones() {
        let mut eeprom = Eeprom::blank();
        let mut now = 0;
        assert_eq!(read_word(&mut eeprom, 5, &mut now), 0xffff);
    }

    #[test]
    fn the_command_state_pulls_data_out_high_after_a_zero_bit() {
        let mut eeprom = Eeprom::blank();
        eeprom.words[0] = 0;
        let mut now = 0;
        assert_eq!(read_word(&mut eeprom, 0, &mut now), 0);
        eeprom.write_port(CS, now);
        send(&mut eeprom, 1, 1, &mut now);
        assert!(eeprom.data_out(now));
    }

    #[test]
    fn a_write_needs_enabling_and_is_busy_until_it_completes() {
        let mut eeprom = Eeprom::blank();
        let mut now = 0;
        // Without the enable command a write changes nothing.
        eeprom.write_port(CS, now);
        send(&mut eeprom, 0b101_000011, 10, &mut now);
        send(&mut eeprom, 0x1234, 16, &mut now);
        eeprom.write_port(0, now);
        assert_eq!(read_word(&mut eeprom, 3, &mut now), 0xffff);

        eeprom.write_port(CS, now);
        send(&mut eeprom, 0b100_110000, 10, &mut now);
        eeprom.write_port(0, now);
        eeprom.write_port(CS, now);
        send(&mut eeprom, 0b101_000011, 10, &mut now);
        send(&mut eeprom, 0x1234, 16, &mut now);
        // The last data bit rose 20 cycles before the end of `send`.
        let completed = now - 20;
        eeprom.write_port(0, now);
        eeprom.write_port(CS, now);
        assert!(!eeprom.data_out(completed + WRITE_CYCLES - 1));
        assert!(eeprom.data_out(completed + WRITE_CYCLES));
        eeprom.write_port(0, now);
        // A command sent while the part is busy is ignored, so wait it out.
        now = completed + WRITE_CYCLES;
        assert_eq!(read_word(&mut eeprom, 3, &mut now), 0x1234);
        assert_eq!(read_word(&mut eeprom, 4, &mut now), 0xffff);
    }
}
