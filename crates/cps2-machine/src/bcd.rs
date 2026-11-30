// SPDX-License-Identifier: BSD-3-Clause
// Copyright holders: Olivier Galibert.
// Adapted from MAME 0.289, src/devices/cpu/m68000/m68000.h (alu_abcd8):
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

//! The decimal forms `abcd` and `sbcd` on memory. The decimal addition in
//! `abcd_mem_predec` follows MAME's `alu_abcd8` step for step, so this file
//! keeps MAME's licence; `sbcd_mem_predec` sits beside it. The rest of
//! [`crate::ops`] is MIT OR Apache-2.0.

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

    let x = u16::from(extend);
    let low = u16::from(b & 0x0f).wrapping_sub(u16::from(a & 0x0f)).wrapping_sub(x);
    let mut result = u16::from(b).wrapping_sub(u16::from(a)).wrapping_sub(x);
    if low > 9 {
        result = result.wrapping_sub(6);
    }
    let borrow = result > 0x99;
    if borrow {
        result = result.wrapping_sub(0x60);
    }
    m.fetch(1);
    m.write8(*destination, result as u8);
    borrow
}

