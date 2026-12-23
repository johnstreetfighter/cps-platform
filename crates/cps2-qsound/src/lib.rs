// SPDX-License-Identifier: BSD-3-Clause
// Copyright holders: superctr, Valley Bell.
// Adapted from MAME 0.289, src/devices/sound/qsoundhle.cpp and qsoundhle.h:
// https://github.com/mamedev/mame/tree/mame0289/src/devices/sound
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
// 1. Redistributions of source code must retain the above copyright notice,
//    this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright notice,
//    this list of conditions and the following disclaimer in the documentation
//    and/or other materials provided with the distribution.
// 3. Neither the name of the copyright holder nor the names of its contributors
//    may be used to endorse or promote products derived from this software
//    without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.

//! QSound stereo hardware, before routing, resampling or speaker gain.
//!
//! The PCM, ADPCM, echo, FIR and delay stages follow MAME 0.289's
//! `qsoundhle.cpp`. Sample bytes and DSP coefficients come from verified
//! player dumps. No DSP firmware or game sample is built into this module.

use std::sync::Arc;

pub const SAMPLE_RATE: u32 = 60_000_000 / 2 / 1248;
pub type StereoSample = [i16; 2];

/// The sample region and the DSP's first 4,096 little-endian words.
pub struct SampleRom {
    samples: Vec<u8>,
    mask: usize,
    dsp: Box<[u16; 4096]>,
}

impl SampleRom {
    /// Build a sample ROM from raw (unswapped) sample bytes and DSP firmware.
    ///
    /// `samples` must be a non-empty power of two (such as 4 MiB or 8 MiB);
    /// each pair of bytes is swapped to match `ROM_LOAD16_WORD_SWAP`.
    /// `dsp_firmware` must be at least 8,192 bytes; the first 4,096
    /// little-endian words are loaded.
    pub fn from_bytes(samples: Vec<u8>, dsp_firmware: &[u8]) -> Result<Self, String> {
        if samples.is_empty() || !samples.len().is_power_of_two() || samples.len() % 2 != 0 {
            return Err(format!(
                "sample ROM size {:#x} must be an even power of two",
                samples.len()
            ));
        }
        if dsp_firmware.len() < 8192 {
            return Err(format!(
                "DSP firmware size {:#x} is shorter than 8192 bytes",
                dsp_firmware.len()
            ));
        }
        let mut swapped = vec![0u8; samples.len()];
        for (target, pair) in swapped.chunks_exact_mut(2).zip(samples.chunks_exact(2)) {
            target[0] = pair[1];
            target[1] = pair[0];
        }
        let dsp = Box::new(std::array::from_fn(|i| {
            u16::from_le_bytes([dsp_firmware[i * 2], dsp_firmware[i * 2 + 1]])
        }));
        Self::from_swapped(swapped, dsp)
    }

    /// Build a sample ROM from already byte-swapped sample bytes and DSP words.
    pub fn from_swapped(samples: Vec<u8>, dsp: Box<[u16; 4096]>) -> Result<Self, String> {
        if samples.is_empty() || !samples.len().is_power_of_two() {
            return Err(format!(
                "sample ROM size {:#x} must be a non-zero power of two",
                samples.len()
            ));
        }
        let mask = samples.len() - 1;
        Ok(Self { samples, mask, dsp })
    }

    fn dsp(&self, address: u16) -> u16 {
        self.dsp[usize::from(address & 0xfff)]
    }

    fn sample(&self, bank: u16, address: u16) -> i16 {
        // The sample region mirrors across the DSP's 24-bit ROM space.
        let address = ((usize::from(bank & 0x7fff) << 16) | usize::from(address)) & self.mask;
        i16::from(self.samples[address]) << 8
    }
}

const INIT2: u16 = 0x61a;
const REFRESH1: u16 = 0x039;
const REFRESH2: u16 = 0x04f;
const NORMAL1: u16 = 0x314;
const NORMAL2: u16 = 0x6b2;

/// The ready-flag timing of the QSound DSP at `d007`, for callers that do not
/// have a loaded [`SampleRom`].
#[derive(Clone, Debug, Default)]
pub struct ReadyState {
    samples: u64,
    state: u16,
    counter: usize,
    next_state: u16,
    ready: bool,
    latch: u16,
}

impl ReadyState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Advance the DSP ready state through the inclusive sample index matching
    /// Z80 cycle `clock` at 8 MHz.
    pub fn update(&mut self, clock: u64) {
        let due = clock * u64::from(SAMPLE_RATE) / 8_000_000 + 1;
        while self.samples < due {
            self.samples += 1;
            match self.state {
                REFRESH1 => {
                    self.state = NORMAL1;
                    self.next_state = NORMAL1;
                }
                REFRESH2 => {
                    self.state = NORMAL2;
                    self.next_state = NORMAL2;
                }
                NORMAL1 | NORMAL2 => {
                    self.ready = true;
                    self.counter += 1;
                    if self.counter > 5 {
                        self.counter = 0;
                        self.state = self.next_state;
                    }
                }
                _ => match self.counter {
                    0 => {
                        self.next_state = if self.state == INIT2 {
                            REFRESH2
                        } else {
                            REFRESH1
                        };
                        self.ready = false;
                        self.counter = 1;
                    }
                    1 => self.counter = 2,
                    _ => {
                        self.counter = 0;
                        self.state = self.next_state;
                    }
                },
            }
        }
    }

    pub fn write(&mut self, port: u8, value: u8, clock: u64) {
        match port {
            0 => self.latch = (self.latch & 0x00ff) | (u16::from(value) << 8),
            1 => self.latch = (self.latch & 0xff00) | u16::from(value),
            2 => {
                self.update(clock);
                if value == 0xe3 {
                    self.next_state = self.latch;
                }
                self.ready = false;
            }
            _ => (),
        }
    }

    pub fn read(&mut self, clock: u64) -> u8 {
        self.update(clock);
        if self.ready {
            0x80
        } else {
            0
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    bank: u16,
    address: i16,
    phase: u16,
    rate: u16,
    loop_length: i16,
    end: i16,
    volume: i16,
    echo: i16,
}

impl Voice {
    fn update(&mut self, rom: &SampleRom, echo: &mut i32) -> i16 {
        let output = ((i32::from(self.volume)
            * i32::from(rom.sample(self.bank, self.address as u16)))
            >> 14) as i16;
        *echo = echo.wrapping_add((i32::from(output) * i32::from(self.echo)).wrapping_shl(2));
        let mut phase =
            i32::from(self.rate) + ((i32::from(self.address) << 12) | i32::from(self.phase >> 4));
        if phase >> 12 >= i32::from(self.end) {
            phase -= i32::from(self.loop_length) << 12;
        }
        phase = phase.clamp(-0x8000000, 0x7ffffff);
        self.address = (phase >> 12) as i16;
        self.phase = phase.wrapping_shl(4) as u16;
        output
    }
}

#[derive(Clone, Copy, Default)]
struct Adpcm {
    start: u16,
    end: u16,
    bank: u16,
    volume: i16,
    flag: u16,
    current_volume: i16,
    step_size: i16,
    address: u16,
}

impl Adpcm {
    fn update(&mut self, rom: &SampleRom, mut current: i16, nibble: usize) -> i16 {
        let mut step: i8;
        if nibble == 0 {
            if self.address == self.end {
                self.current_volume = 0;
            }
            if self.flag != 0 {
                current = 0;
                self.flag = 0;
                self.step_size = 10;
                self.current_volume = self.volume;
                self.address = self.start;
            }
            step = (rom.sample(self.bank, self.address) >> 8) as i8;
        } else {
            step = (rom.sample(self.bank, self.address) >> 4) as i8;
            self.address = self.address.wrapping_add(1);
        }
        step >>= 4;
        let mut delta = ((1 + (i32::from(step) << 1).abs()) * i32::from(self.step_size)) >> 1;
        if step <= 0 {
            delta = -delta;
        }
        delta = (delta + i32::from(current)).clamp(-32768, 32767);
        self.step_size = ((i32::from(rom.dsp((0x9dc + 8 + i32::from(step)) as u16))
            * i32::from(self.step_size))
            >> 6) as i16;
        self.step_size = self.step_size.clamp(1, 2000);
        ((delta * i32::from(self.current_volume)) >> 16) as i16
    }
}

#[derive(Clone)]
struct Fir {
    count: usize,
    position: usize,
    table: u16,
    taps: [i16; 95],
    delay: [i16; 95],
}

impl Default for Fir {
    fn default() -> Self {
        Self {
            count: 0,
            position: 0,
            table: 0,
            taps: [0; 95],
            delay: [0; 95],
        }
    }
}

impl Fir {
    fn refresh(&mut self, rom: &SampleRom, count: usize) {
        self.count = count;
        self.position = 0;
        for i in 0..count {
            self.taps[i] = rom.dsp(self.table.wrapping_add(i as u16)) as i16;
        }
    }

    fn apply(&mut self, input: i16) -> i32 {
        let mut output: i32 = 0;
        let history = self.count.saturating_sub(1);
        for tap in &self.taps[..history] {
            output = output.wrapping_sub(
                (i32::from(*tap) * i32::from(self.delay[self.position])).wrapping_shl(2),
            );
            self.position += 1;
            if self.position >= history {
                self.position = 0;
            }
        }
        output =
            output.wrapping_sub((i32::from(self.taps[history]) * i32::from(input)).wrapping_shl(2));
        self.delay[self.position] = input;
        self.position += 1;
        if self.position >= history {
            self.position = 0;
        }
        output
    }
}

#[derive(Clone, Copy)]
struct Delay {
    delay: i16,
    volume: i16,
    write: usize,
    read: usize,
    line: [i16; 51],
}

impl Default for Delay {
    fn default() -> Self {
        Self {
            delay: 0,
            volume: 0,
            write: 0,
            read: 0,
            line: [0; 51],
        }
    }
}

impl Delay {
    fn apply(&mut self, input: i32) -> i32 {
        self.line[self.write] = (input >> 16) as i16;
        self.write = (self.write + 1) % 51;
        let output = i32::from(self.line[self.read]) * i32::from(self.volume);
        self.read = (self.read + 1) % 51;
        output
    }
    fn update(&mut self) {
        self.read = (self.write as i32 - i32::from(self.delay)).rem_euclid(51) as usize;
    }
}

#[derive(Clone)]
struct Echo {
    end: u16,
    feedback: i16,
    length: i16,
    last: i16,
    line: [i16; 1024],
    position: usize,
}

impl Default for Echo {
    fn default() -> Self {
        Self {
            end: 0,
            feedback: 0,
            length: 0,
            last: 0,
            line: [0; 1024],
            position: 0,
        }
    }
}

impl Echo {
    fn apply(&mut self, input: i32) -> i16 {
        let old = self.line[self.position];
        let average = (i32::from(old) + i32::from(self.last)) >> 1;
        self.last = old;
        let next = input.wrapping_add((average * i32::from(self.feedback)).wrapping_shl(2));
        self.line[self.position] = (next >> 16) as i16;
        self.position += 1;
        if self.position as i32 >= i32::from(self.length) {
            self.position = 0;
        }
        average as i16
    }
}

/// The DSP hardware state, with samples indexed from machine power-on.
#[derive(Clone)]
pub struct QSound {
    rom: Arc<SampleRom>,
    samples: u64,
    latch: u16,
    output: StereoSample,
    voices: [Voice; 16],
    adpcm: [Adpcm; 3],
    pan: [u16; 19],
    voice_output: [i16; 19],
    echo: Echo,
    filter: [Fir; 2],
    alt_filter: [Fir; 2],
    wet: [Delay; 2],
    dry: [Delay; 2],
    state: u16,
    next_state: u16,
    delay_update: u16,
    counter: usize,
    ready: bool,
}

impl QSound {
    pub fn new(rom: Arc<SampleRom>) -> Self {
        Self {
            rom,
            samples: 0,
            latch: 0,
            output: [0; 2],
            voices: [Voice::default(); 16],
            adpcm: [Adpcm::default(); 3],
            pan: [0; 19],
            voice_output: [0; 19],
            echo: Echo::default(),
            filter: std::array::from_fn(|_| Fir::default()),
            alt_filter: std::array::from_fn(|_| Fir::default()),
            wet: [Delay::default(); 2],
            dry: [Delay::default(); 2],
            state: 0,
            next_state: 0,
            delay_update: 0,
            counter: 0,
            ready: false,
        }
    }

    pub fn sample_count(&self) -> u64 {
        self.samples
    }

    /// Produce samples up to an exclusive index. At positive machine time
    /// `t`, MAME flushes through `floor(t * SAMPLE_RATE)`, inclusive.
    pub fn render_until(&mut self, end: u64, output: &mut Vec<StereoSample>) {
        while self.samples < end {
            self.update_sample();
            output.push(self.output);
            self.samples += 1;
        }
    }

    /// The address port flushes the stream before applying the command.
    /// The two data-latch ports leave the stream alone.
    pub fn write(&mut self, port: u8, value: u8, end: u64, output: &mut Vec<StereoSample>) {
        match port {
            0 => self.latch = (self.latch & 0x00ff) | (u16::from(value) << 8),
            1 => self.latch = (self.latch & 0xff00) | u16::from(value),
            2 => {
                self.render_until(end, output);
                self.register(value, self.latch);
                self.ready = false;
            }
            _ => (),
        }
    }

    pub fn read(&mut self, end: u64, output: &mut Vec<StereoSample>) -> u8 {
        self.render_until(end, output);
        if self.ready {
            0x80
        } else {
            0
        }
    }

    fn register(&mut self, register: u8, data: u16) {
        match register {
            0x00..=0x7f => {
                let voice = usize::from(register / 8);
                match register & 7 {
                    0 => self.voices[(voice + 1) % 16].bank = data,
                    1 => self.voices[voice].address = data as i16,
                    2 => self.voices[voice].rate = data,
                    3 => self.voices[voice].phase = data,
                    4 => self.voices[voice].loop_length = data as i16,
                    5 => self.voices[voice].end = data as i16,
                    6 => self.voices[voice].volume = data as i16,
                    _ => (),
                }
            }
            0x80..=0x8f => self.pan[usize::from(register - 0x80)] = data,
            0x90..=0x92 => self.pan[16 + usize::from(register - 0x90)] = data,
            0x93 => self.echo.feedback = data as i16,
            0xba..=0xc9 => self.voices[usize::from(register - 0xba)].echo = data as i16,
            0xca..=0xd5 => {
                let voice = &mut self.adpcm[usize::from((register - 0xca) / 4)];
                match (register - 0xca) & 3 {
                    0 => voice.start = data,
                    1 => voice.end = data,
                    2 => voice.bank = data,
                    3 => voice.volume = data as i16,
                    _ => unreachable!(),
                }
            }
            0xd6..=0xd8 => self.adpcm[usize::from(register - 0xd6)].flag = data,
            0xd9 => self.echo.end = data,
            0xda | 0xdc => self.filter[usize::from((register - 0xda) / 2)].table = data,
            0xdb | 0xdd => self.alt_filter[usize::from((register - 0xdb) / 2)].table = data,
            0xde | 0xe0 => self.wet[usize::from((register - 0xde) / 2)].delay = data as i16,
            0xdf | 0xe1 => self.dry[usize::from((register - 0xdf) / 2)].delay = data as i16,
            0xe2 => self.delay_update = data,
            0xe3 => self.next_state = data,
            0xe4 | 0xe6 => self.wet[usize::from((register - 0xe4) / 2)].volume = data as i16,
            0xe5 | 0xe7 => self.dry[usize::from((register - 0xe5) / 2)].volume = data as i16,
            _ => (),
        }
    }

    fn update_sample(&mut self) {
        match self.state {
            REFRESH1 => {
                for filter in &mut self.filter {
                    filter.refresh(&self.rom, 95);
                }
                self.state = NORMAL1;
                self.next_state = NORMAL1;
            }
            REFRESH2 => {
                for filter in &mut self.filter {
                    filter.refresh(&self.rom, 45);
                }
                for filter in &mut self.alt_filter {
                    filter.refresh(&self.rom, 44);
                }
                self.state = NORMAL2;
                self.next_state = NORMAL2;
            }
            NORMAL1 | NORMAL2 => self.normal(),
            _ => self.init(),
        }
    }

    fn init(&mut self) {
        if self.counter >= 2 {
            self.counter = 0;
            self.state = self.next_state;
            return;
        } else if self.counter == 1 {
            self.counter += 1;
            return;
        }
        self.voices = [Voice {
            bank: 0x8000,
            ..Voice::default()
        }; 16];
        self.adpcm = [Adpcm {
            bank: 0x8000,
            ..Adpcm::default()
        }; 3];
        self.filter = std::array::from_fn(|_| Fir::default());
        self.alt_filter = std::array::from_fn(|_| Fir::default());
        self.wet = [Delay::default(); 2];
        self.dry = [Delay::default(); 2];
        self.echo = Echo::default();
        self.pan = [0x110 + 0x10; 19];
        self.voice_output = [0; 19];
        if self.state == INIT2 {
            self.wet[0].delay = 1;
            self.filter[0].table = 0xf73;
            self.filter[1].table = 0xfa4;
            self.alt_filter[0].table = 0xf73;
            self.alt_filter[1].table = 0xfa4;
            self.echo.end = 0x53c + 6;
            self.next_state = REFRESH2;
        } else {
            self.dry[0].delay = 46;
            self.dry[1].delay = 48;
            self.filter[0].table = 0xd53 + 95;
            self.filter[1].table = 0xd53 + 95 * 2;
            self.echo.end = 0x554 + 6;
            self.next_state = REFRESH1;
        }
        for delay in self.wet.iter_mut().chain(self.dry.iter_mut()) {
            delay.volume = 0x3fff;
        }
        self.delay_update = 1;
        self.ready = false;
        self.counter = 1;
    }

    fn normal(&mut self) {
        self.ready = true;
        self.echo.length =
            self.echo
                .end
                .wrapping_sub(if self.state == NORMAL2 { 0x53c } else { 0x554 }) as i16;
        self.echo.length = self.echo.length.clamp(0, 1024);
        let mut echo_input = 0;
        for (voice, output) in self.voices.iter_mut().zip(&mut self.voice_output[..16]) {
            *output = voice.update(&self.rom, &mut echo_input);
        }
        let adpcm = self.counter % 3;
        self.voice_output[16 + adpcm] =
            self.adpcm[adpcm].update(&self.rom, self.voice_output[16 + adpcm], self.counter / 3);
        let echo = self.echo.apply(echo_input);
        for channel in 0..2 {
            let mut wet: i32 = if channel == 1 {
                i32::from(echo) << 14
            } else {
                0
            };
            let mut dry: i32 = if channel == 0 {
                i32::from(echo) << 14
            } else {
                0
            };
            for (pan, output) in self.pan.iter().zip(self.voice_output) {
                let index = pan.wrapping_add(channel as u16 * 196);
                dry = dry.wrapping_sub(i32::from(output) * i32::from(self.rom.dsp(index) as i16));
                wet = wet.wrapping_sub(
                    i32::from(output) * i32::from(self.rom.dsp(index.wrapping_add(98)) as i16),
                );
            }
            dry = dry.clamp(-0x1fffffff, 0x1fffffff).wrapping_shl(2);
            wet = wet.clamp(-0x1fffffff, 0x1fffffff).wrapping_shl(2);
            wet = self.filter[channel].apply((wet >> 16) as i16);
            if self.state == NORMAL2 {
                dry = self.alt_filter[channel].apply((dry >> 16) as i16);
            }
            let output = self.wet[channel]
                .apply(wet)
                .wrapping_add(self.dry[channel].apply(dry));
            let rounded = output.wrapping_add(0x2000) & !0x3fff;
            self.output[channel] = (rounded >> 14).clamp(-0x7fff, 0x7fff) as i16;
            if self.delay_update != 0 {
                self.wet[channel].update();
                self.dry[channel].update();
            }
        }
        self.delay_update = 0;
        self.counter += 1;
        if self.counter > 5 {
            self.counter = 0;
            self.state = self.next_state;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_rom_validates_and_swaps_pairs() {
        assert!(SampleRom::from_bytes(vec![0; 3], &[0; 8192]).is_err());
        assert!(SampleRom::from_bytes(vec![0; 4], &[0; 100]).is_err());
        let rom = SampleRom::from_bytes(vec![0x12, 0x34, 0x56, 0x78], &[0; 8192]).unwrap();
        assert_eq!(rom.sample(0, 0), 0x3400);
        assert_eq!(rom.sample(0, 1), 0x1200);
        // Mirrors across power-of-two sample size.
        assert_eq!(rom.sample(0, 4), 0x3400);
    }

    #[test]
    fn ready_state_matches_full_qsound_model() {
        let rom = Arc::new(SampleRom::from_bytes(vec![0; 0x100], &[0; 8192]).unwrap());
        let mut full = QSound::new(rom);
        let mut ready = ReadyState::new();
        let mut out = Vec::new();
        for clock in (0..20_000).step_by(333) {
            let end = clock * u64::from(SAMPLE_RATE) / 8_000_000 + 1;
            assert_eq!(full.read(end, &mut out), ready.read(clock));
        }
        full.write(0, 0x06, 0, &mut out);
        ready.write(0, 0x06, 0);
        full.write(1, 0x1a, 0, &mut out);
        ready.write(1, 0x1a, 0);
        let end = 20_500 * u64::from(SAMPLE_RATE) / 8_000_000 + 1;
        full.write(2, 0xe3, end, &mut out);
        ready.write(2, 0xe3, 20_500);
        for clock in (21_000..40_000).step_by(333) {
            let end = clock * u64::from(SAMPLE_RATE) / 8_000_000 + 1;
            assert_eq!(full.read(end, &mut out), ready.read(clock));
        }
    }
}
