// SPDX-License-Identifier: BSD-3-Clause
// Copyright holders: Olivier Galibert.
// Adapted from MAME 0.289, src/devices/cpu/m68000/m68000.h (alu_abcd8 and alu_sbcd8):
// https://github.com/mamedev/mame/tree/mame0289/src/devices/cpu/m68000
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

//! The decimal forms `abcd` and `sbcd` on memory. The decimal arithmetic in
//! `abcd_mem_predec` and `sbcd_mem_predec` follows MAME's `alu_abcd8` and
//! `alu_sbcd8` step for step, on every input including bytes that are not
//! valid BCD, so this file keeps MAME's licence. The rest of [`crate::ops`]
//! is MIT OR Apache-2.0. A game built with this crate copies
//! `THIRD-PARTY-NOTICES.md` into its releases.
//!
//! The forms return X (the same as C) and write the result byte. They do
//! not model N, V or Z: a caller that needs Z clears it when the byte
//! written is nonzero and leaves it alone otherwise, as the 68000 does.

use crate::machine::{Board, Machine};

/// `abcd -(A2),-(A3)` (18 cycles): read both data bytes, prefetch, then write.
/// The caller keeps only X between the eight decimal additions.
pub fn abcd_mem_predec<B: Board>(m: &mut Machine<B>, source: &mut u32, destination: &mut u32, extend: bool) -> bool {
    m.boundary();
    m.idle(1);
    *source = source.wrapping_sub(1);
    let a = m.read8(*source);
    *destination = destination.wrapping_sub(1);
    let b = m.read8(*destination);

    let x = u16::from(extend);
    let low = u16::from(a & 0x0f) + u16::from(b & 0x0f) + x;
    let mut result = u16::from(a) + u16::from(b) + x + if low > 9 { 6 } else { 0 };
    if result > 0x9f {
        result += 0x60;
    }
    let carry = result & 0x0300 != 0;
    m.fetch(1);
    m.write8(*destination, result as u8);
    carry
}

/// `sbcd -(A0),-(A1)` (18 cycles): read source and destination bytes, prefetch, then write.
pub fn sbcd_mem_predec<B: Board>(m: &mut Machine<B>, source: &mut u32, destination: &mut u32, extend: bool) -> bool {
    m.boundary();
    m.idle(1);
    *source = source.wrapping_sub(1);
    let a = m.read8(*source);
    *destination = destination.wrapping_sub(1);
    let b = m.read8(*destination);

    let x = u8::from(extend);
    let low = (b & 0x0f).wrapping_sub(a & 0x0f).wrapping_sub(x);
    let difference = u16::from(b).wrapping_sub(u16::from(a)).wrapping_sub(u16::from(x));
    let mut result = difference.wrapping_sub(if low & 0x10 != 0 { 6 } else { 0 });
    if difference & 0x0100 != 0 {
        result = result.wrapping_sub(0x60);
    }
    let borrow = result & 0x0300 != 0;
    m.fetch(1);
    m.write8(*destination, result as u8);
    borrow
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_board::machine;

    /// What MAME 0.289's `alu_abcd8(a, b)` and `alu_sbcd8(a, b)` give for
    /// `b + a + X` and `b - a - X`: the result byte, X and C (set
    /// together), and the Z, N and V bits it sets in its flag word.
    #[derive(Debug, PartialEq, Eq)]
    struct Alu {
        result: u8,
        xc: bool,
        z: bool,
        n: bool,
        v: bool,
    }

    fn alu_abcd8(a: u8, b: u8, x: bool) -> Alu {
        let x = u16::from(x);
        let hr = (b & 0xf) + (a & 0xf) + x as u8;
        let lcor = hr > 9;
        let r1 = u16::from(b) + u16::from(a) + x;
        let mut r = r1 + if lcor { 6 } else { 0 };
        if r > 0x9f {
            r += 0x60;
        }
        Alu { result: r as u8, xc: r & 0x300 != 0, z: r & 0xff == 0, n: r & 0x80 != 0, v: r & 0x80 != 0 && r1 & 0x80 == 0 }
    }

    fn alu_sbcd8(a: u8, b: u8, x: bool) -> Alu {
        let x = u16::from(x);
        let hr = (b & 0xf).wrapping_sub(a & 0xf).wrapping_sub(x as u8);
        let lcor = hr & 0x10 != 0;
        let r1 = u16::from(b).wrapping_sub(u16::from(a)).wrapping_sub(x);
        let mut r = r1.wrapping_sub(if lcor { 6 } else { 0 });
        if r1 & 0x100 != 0 {
            r = r.wrapping_sub(0x60);
        }
        Alu { result: r as u8, xc: r & 0x300 != 0, z: r & 0xff == 0, n: r & 0x80 != 0, v: r & 0x80 == 0 && r1 & 0x80 != 0 }
    }

    type Form = fn(&mut Machine<crate::test_board::Bare>, &mut u32, &mut u32, bool) -> bool;

    /// Run `form` on every byte pair and both values of X, and compare the
    /// byte it writes and the X it returns with `reference`. Z follows from
    /// the byte, by the rule in this module's documentation.
    fn every_input(form: Form, reference: fn(u8, u8, bool) -> Alu) -> usize {
        let mut m = machine(0);
        let mut cases = 0;
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                for x in [false, true] {
                    m.set8(0xff_1000, a);
                    m.set8(0xff_2000, b);
                    let (mut source, mut destination) = (0xff_1001, 0xff_2001);
                    let start = m.clock;
                    let xc = form(&mut m, &mut source, &mut destination, x);
                    assert_eq!(m.clock - start, 18);
                    assert_eq!((source, destination), (0xff_1000, 0xff_2000));
                    let expected = reference(a, b, x);
                    let result = m.get8(0xff_2000);
                    assert_eq!((result, xc), (expected.result, expected.xc), "a={a:02x} b={b:02x} x={x}");
                    // Z is cleared on a nonzero result and kept otherwise:
                    // MAME's flag word marks exactly the zero results.
                    assert_eq!(result == 0, expected.z, "a={a:02x} b={b:02x} x={x}");
                    cases += 1;
                }
            }
        }
        cases
    }

    #[test]
    fn abcd_matches_mame_on_every_input() {
        assert_eq!(every_input(abcd_mem_predec, alu_abcd8), 131_072);
    }

    #[test]
    fn sbcd_matches_mame_on_every_input() {
        assert_eq!(every_input(sbcd_mem_predec, alu_sbcd8), 131_072);
    }

    #[test]
    fn sbcd_keeps_a_byte_that_is_not_bcd_as_mame_does() {
        // 0a - 00 with X clear: MAME gives 0a and leaves X clear.
        assert_eq!(alu_sbcd8(0x00, 0x0a, false), Alu { result: 0x0a, xc: false, z: false, n: false, v: false });
        let mut m = machine(0);
        m.set8(0xff_1000, 0x00);
        m.set8(0xff_2000, 0x0a);
        let (mut source, mut destination) = (0xff_1001, 0xff_2001);
        assert!(!sbcd_mem_predec(&mut m, &mut source, &mut destination, false));
        assert_eq!(m.get8(0xff_2000), 0x0a);
    }
}
