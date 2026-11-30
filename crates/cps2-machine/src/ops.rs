//! Instruction forms and what they cost.
//!
//! Each helper spends the cycles of one 68000 instruction form in the
//! processor's own order: `fetch` is a program fetch (4 cycles), `idle` an
//! internal period (2 cycles), and each data access a bus cycle (4 cycles).
//! A long operand is two bus cycles. Every form starts at
//! [`Machine::boundary`], where the level 2 interrupt is taken.
//!
//! Each form is checked against MAME's bus log by the games that use it
//! (sfa-definitive's and sf2-definitive's `tests/power_on.rs` and their
//! parity runs): a wrong cost or order moves an access off the cycle MAME
//! stamps it with. The tests here check the interrupt's sampling point on a
//! board with no hooks.
//!
//! Every form is generic over the game's [`Board`], so it is compiled once
//! per game and costs nothing at run time. The forms that take a const
//! count (`movem_l_load::<N>` and the like) take the machine as
//! `&mut Machine<impl Board>`, so a caller can still name the count alone.

use crate::machine::{Board, Machine};

pub use crate::bcd::{abcd_mem_predec, sbcd_mem_predec};

/// `cmpi.l #imm,D0` with a 32-bit immediate (14 cycles), which `sfa3` uses
/// throughout as a guard that changes only condition codes nothing reads.
pub fn guard<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(3);
    m.idle(1);
}

/// `move.w #imm,(xxx).L` (20 cycles).
pub fn move_w_imm_abs<B: Board>(m: &mut Machine<B>, address: u32, value: u16) {
    m.boundary();
    m.fetch(3);
    m.write16(address, value);
    m.fetch(1);
}

/// `move.w Dn,(xxx).L` (16 cycles).
pub fn move_w_reg_abs<B: Board>(m: &mut Machine<B>, address: u32, value: u16) {
    m.boundary();
    m.fetch(2);
    m.write16(address, value);
    m.fetch(1);
}

/// `move.w #imm,(d16,An)` (16 cycles).
pub fn move_w_imm_disp<B: Board>(m: &mut Machine<B>, address: u32, value: u16) {
    m.boundary();
    m.fetch(2);
    m.write16(address, value);
    m.fetch(1);
}

/// `move.w Dn,(d16,An)` (12 cycles).
pub fn move_w_reg_disp<B: Board>(m: &mut Machine<B>, address: u32, value: u16) {
    m.boundary();
    m.fetch(1);
    m.write16(address, value);
    m.fetch(1);
}

/// `move.b #imm,(d16,An)` (16 cycles).
pub fn move_b_imm_disp<B: Board>(m: &mut Machine<B>, address: u32, value: u8) {
    m.boundary();
    m.fetch(2);
    m.write8(address, value);
    m.fetch(1);
}

/// `move.w Dn,(An)+` (8 cycles).
pub fn move_w_reg_postinc<B: Board>(m: &mut Machine<B>, a: &mut u32, value: u16) {
    m.boundary();
    m.write16(*a, value);
    *a += 2;
    m.fetch(1);
}

/// `move.b Dn,(An)+` (8 cycles).
pub fn move_b_reg_postinc<B: Board>(m: &mut Machine<B>, a: &mut u32, value: u8) {
    m.boundary();
    m.write8(*a, value);
    *a += 1;
    m.fetch(1);
}

/// `move.l Dn,(An)+` or `move.l Dn,(An)` (12 cycles), high word first.
pub fn move_l_reg_mem<B: Board>(m: &mut Machine<B>, address: u32, value: u32) {
    m.boundary();
    m.write16(address, (value >> 16) as u16);
    m.write16(address + 2, value as u16);
    m.fetch(1);
}

/// `move.l (An),Dn` (12 cycles), high word first.
pub fn move_l_mem_reg<B: Board>(m: &mut Machine<B>, address: u32) -> u32 {
    m.boundary();
    let high = m.read16(address);
    let low = m.read16(address + 2);
    m.fetch(1);
    (u32::from(high) << 16) | u32::from(low)
}

/// `move.b (An)+,Dn` (8 cycles).
pub fn move_b_postinc_reg<B: Board>(m: &mut Machine<B>, a: &mut u32) -> u8 {
    m.boundary();
    let value = m.read8(*a);
    *a += 1;
    m.fetch(1);
    value
}

/// `lea (d16,PC),An`, `lea (d16,An),An` (8 cycles).
pub fn lea_disp<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(2);
}

/// `lea (xxx).L,An`, `movea.l #imm,An`, `move.l #imm,Dn` (12 cycles).
pub fn load_long<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(3);
}

/// `moveq`, `lea (An),An`, `movea.l An,An`, `addq.w #n,Dn` (4 cycles).
pub fn short_op<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(1);
}

/// `move.w #imm,Dn` (8 cycles).
pub fn move_w_imm_reg<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(2);
}

/// `adda.l #imm,An` (16 cycles).
pub fn adda_l_imm<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(3);
    m.idle(2);
}

/// `cmpa.l An,An` (6 cycles).
pub fn cmpa_l<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(1);
    m.idle(1);
}

/// `bra` (10 cycles), and `jmp (An)` (8 cycles) for the return.
pub fn bra<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.idle(1);
    m.fetch(2);
}

pub fn jmp_reg<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(2);
}

/// A short conditional branch: 10 cycles taken, 8 not taken.
pub fn bcc_short<B: Board>(m: &mut Machine<B>, taken: bool) {
    m.boundary();
    if taken {
        m.idle(1);
        m.fetch(2);
    } else {
        // The fetch comes first and the internal periods after. No bus
        // access shows the order, but the interrupt does: in frame 851 of
        // the bus log it is raised 4.6 cycles before the end of a branch
        // that is not taken, and MAME does not take it there, so the last
        // bus cycle of the branch had already started.
        m.fetch(1);
        m.idle(2);
    }
}

/// `dbra Dn`: 10 cycles when it loops, 14 when the counter runs out.
/// Returns whether it loops.
pub fn dbra<B: Board>(m: &mut Machine<B>, counter: &mut u16) -> bool {
    m.boundary();
    *counter = counter.wrapping_sub(1);
    m.idle(1);
    if *counter != 0xffff {
        m.fetch(2);
        true
    } else {
        m.fetch(3);
        false
    }
}

/// The `lea (ret,PC),An` and `bra` that make a call (18 cycles).
pub fn call<B: Board>(m: &mut Machine<B>) {
    lea_disp(m);
    bra(m);
}

/// Push a longword: the high word goes to the lower address first.
fn push32<B: Board>(m: &mut Machine<B>, value: u32) {
    m.a7 -= 4;
    m.write16(m.a7, (value >> 16) as u16);
    m.write16(m.a7 + 2, value as u16);
}

/// `jsr (xxx).L` (20 cycles). `ret` is the address of the next instruction.
pub fn jsr_abs<B: Board>(m: &mut Machine<B>, ret: u32) {
    m.boundary();
    m.fetch(2);
    push32(m, ret);
    m.fetch(1);
}

/// `jsr (An)` (16 cycles).
pub fn jsr_reg<B: Board>(m: &mut Machine<B>, ret: u32) {
    m.boundary();
    m.fetch(1);
    push32(m, ret);
    m.fetch(1);
}

/// `bsr` (18 cycles), short or word.
pub fn bsr<B: Board>(m: &mut Machine<B>, ret: u32) {
    m.boundary();
    m.idle(1);
    push32(m, ret);
    m.fetch(2);
}

/// `rts` (16 cycles). Returns the address it popped.
pub fn rts<B: Board>(m: &mut Machine<B>) -> u32 {
    m.boundary();
    let high = m.read16(m.a7);
    let low = m.read16(m.a7 + 2);
    m.a7 += 4;
    m.fetch(2);
    (u32::from(high) << 16) | u32::from(low)
}

/// `move.b Dn,(d16,An)`, `move.w Dn,(d16,An)` with a byte (12 cycles).
pub fn move_b_reg_disp<B: Board>(m: &mut Machine<B>, address: u32, value: u8) {
    m.boundary();
    m.fetch(1);
    m.write8(address, value);
    m.fetch(1);
}

/// `move.l Dn,(d16,An)`, `move.l An,(d16,An)` (16 cycles).
pub fn move_l_reg_disp<B: Board>(m: &mut Machine<B>, address: u32, value: u32) {
    m.boundary();
    m.fetch(1);
    m.write16(address, (value >> 16) as u16);
    m.write16(address + 2, value as u16);
    m.fetch(1);
}

/// `move.l Dn,(d8,An,Xn)` (18 cycles).
pub fn move_l_reg_index<B: Board>(m: &mut Machine<B>, address: u32, value: u32) {
    m.boundary();
    m.idle(1);
    m.fetch(1);
    m.write16(address, (value >> 16) as u16);
    m.write16(address + 2, value as u16);
    m.fetch(1);
}

/// `move.w (d16,An),Dn` (12 cycles).
pub fn move_w_disp_reg<B: Board>(m: &mut Machine<B>, address: u32) -> u16 {
    m.boundary();
    m.fetch(1);
    let value = m.read16(address);
    m.fetch(1);
    value
}

/// `move.w (xxx).L,Dn` (16 cycles).
pub fn move_w_abs_reg<B: Board>(m: &mut Machine<B>, address: u32) -> u16 {
    m.boundary();
    m.fetch(2);
    let value = m.read16(address);
    m.fetch(1);
    value
}

/// `move.b #imm,(xxx).L` (20 cycles).
pub fn move_b_imm_abs<B: Board>(m: &mut Machine<B>, address: u32, value: u8) {
    m.boundary();
    m.fetch(3);
    m.write8(address, value);
    m.fetch(1);
}

/// `clr.b (d16,An)` (16 cycles). The 68000 reads the byte before clearing,
/// and the write is the instruction's last bus cycle.
pub fn clr_b_disp<B: Board>(m: &mut Machine<B>, address: u32) {
    m.boundary();
    m.fetch(1);
    m.read8(address);
    m.fetch(1);
    m.write8(address, 0);
}

/// `andi.w #imm,Dn`, `cmpi.w #imm,Dn`, `addi.w #imm,Dn`, `subi.b #imm,Dn`,
/// `move.b #imm,Dn` (8 cycles).
pub fn imm_op<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(2);
}

/// `andi #imm,CCR` (20 cycles). The caller keeps the flags it needs.
pub fn and_ccr<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(1);
    m.idle(4);
    m.fetch(2);
}

/// `lea (d8,An,Xn),An` (12 cycles).
pub fn lea_index<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.idle(1);
    m.fetch(1);
    m.idle(1);
    m.fetch(1);
}

/// A register shift or rotate by `count`: 6 + 2n cycles for a byte or
/// word, 8 + 2n for a long.
///
/// Nonzero shifts run two internal periods before their 4-cycle prefetch
/// (`last_bus = start + 4`, sampled through `start + 4.8`), then the remaining
/// shift periods: `lsl.l #6` (+2.2 in, frame 918) and `ror.w #4` (+3.0 and
/// +3.4 in, frames 11589 and 11625) take the interrupt, while `ror.w #4`
/// (+6.2 in, frame 11617) and `lsr.w #3` (+7.4 in, frame 9040) leave it for
/// the next instruction.
pub fn shift<B: Board>(m: &mut Machine<B>, count: u64, long: bool) {
    m.boundary();
    if count == 0 {
        m.idle(if long { 2 } else { 1 });
        m.fetch(1);
    } else {
        m.idle(2);
        m.fetch(1);
        m.idle(count - 1 + u64::from(long));
    }
}

/// `movem.l <regs>,(An)` or `(d16,An)`: each register high word first, in
/// ascending addresses. 8 + 8n cycles, 4 more with a displacement.
pub fn movem_l_store<B: Board>(m: &mut Machine<B>, address: u32, values: &[u32], displacement: bool) {
    m.boundary();
    m.fetch(if displacement { 2 } else { 1 });
    let mut a = address;
    for value in values {
        m.write16(a, (value >> 16) as u16);
        m.write16(a + 2, *value as u16);
        a += 4;
    }
    m.fetch(1);
}

/// `movem.l <regs>,-(An)` (8 + 8n cycles). `values` are in the order the
/// 68000 stores them, last register of the list first. Returns the new An.
pub fn movem_l_predec<B: Board>(m: &mut Machine<B>, address: u32, values: &[u32]) -> u32 {
    m.boundary();
    m.fetch(1);
    let mut a = address;
    for value in values {
        a -= 2;
        m.write16(a, *value as u16);
        a -= 2;
        m.write16(a, (value >> 16) as u16);
    }
    m.fetch(1);
    a
}

/// `movem.l (An)+,<regs>` or `(d16,An),<regs>`: 12 + 8n cycles, 4 more
/// with a displacement. After the last register the 68000 reads one more
/// word, which it discards.
pub fn movem_l_load<const N: usize>(m: &mut Machine<impl Board>, address: u32, displacement: bool) -> [u32; N] {
    m.boundary();
    m.fetch(if displacement { 2 } else { 1 });
    let mut values = [0u32; N];
    let mut a = address;
    for value in &mut values {
        let high = m.read16(a);
        let low = m.read16(a + 2);
        *value = (u32::from(high) << 16) | u32::from(low);
        a += 4;
    }
    m.read16(a);
    m.fetch(1);
    values
}

/// `movem.w (An)+,<regs>`: 12 + 4n cycles, with the same discarded read
/// after the last register as the long form.
pub fn movem_w_load<const N: usize>(m: &mut Machine<impl Board>, address: u32) -> [u16; N] {
    m.boundary();
    m.fetch(1);
    let mut values = [0u16; N];
    let mut a = address;
    for value in &mut values {
        *value = m.read16(a);
        a += 2;
    }
    m.read16(a);
    m.fetch(1);
    values
}

/// `movem.w (d16,PC),<regs>` (16 + 4n cycles), reading the decrypted
/// program view. In MAME's debugger the pinned 4cba handler reads them
/// through this PC-relative bus.
pub fn movem_w_pc_load<const N: usize>(m: &mut Machine<impl Board>, address: usize, pc: u32) -> Result<[u16; N], u32> {
    m.boundary();
    m.fetch(2);
    let mut values = [0; N];
    for (i, value) in values.iter_mut().enumerate() {
        *value = pc_word(m, address + i * 2, pc)?;
        m.fetch(1);
    }
    m.fetch(2);
    Ok(values)
}

/// `movem.l (d8,PC,Xn),<regs>` (18 + 8n cycles), reading the decrypted
/// program view.
pub fn movem_l_pc_index_load<const N: usize>(m: &mut Machine<impl Board>, address: usize, pc: u32) -> Result<[u32; N], u32> {
    m.boundary();
    m.fetch(1);
    m.idle(1);
    m.fetch(1);
    let mut values = [0; N];
    for (i, value) in values.iter_mut().enumerate() {
        *value = pc_long(m, address + i * 4, pc)?;
        m.fetch(2);
    }
    m.fetch(2);
    Ok(values)
}

/// `movem.w (d8,An,Xn),<regs>`: 18 + 4n cycles. Nothing on the bus shows
/// where its internal period falls among the two fetches before the reads.
pub fn movem_w_index_load<const N: usize>(m: &mut Machine<impl Board>, address: u32) -> [u16; N] {
    m.boundary();
    m.fetch(1);
    m.idle(1);
    m.fetch(1);
    let mut values = [0u16; N];
    let mut a = address;
    for value in &mut values {
        *value = m.read16(a);
        a += 2;
    }
    m.read16(a);
    m.fetch(1);
    values
}

/// `movem.w <regs>,(An)` or `(d16,An)`: 8 + 4n cycles, 4 more with a
/// displacement.
pub fn movem_w_store<B: Board>(m: &mut Machine<B>, address: u32, values: &[u16], displacement: bool) {
    m.boundary();
    m.fetch(if displacement { 2 } else { 1 });
    let mut a = address;
    for value in values {
        m.write16(a, *value);
        a += 2;
    }
    m.fetch(1);
}

/// `or.b (d16,An),Dn`, `tst.b (d16,An)`, `move.b (d16,An),Dn` (12 cycles).
pub fn read_b_disp<B: Board>(m: &mut Machine<B>, address: u32) -> u8 {
    m.boundary();
    m.fetch(1);
    let value = m.read8(address);
    m.fetch(1);
    value
}

/// `move.b (An),Dn` (8 cycles).
pub fn move_b_mem_reg<B: Board>(m: &mut Machine<B>, address: u32) -> u8 {
    m.boundary();
    let value = m.read8(address);
    m.fetch(1);
    value
}

/// `move.w (An)+,Dn`, `cmp.w (An)+,Dn` (8 cycles).
pub fn read_w_postinc<B: Board>(m: &mut Machine<B>, a: &mut u32) -> u16 {
    m.boundary();
    let value = m.read16(*a);
    *a += 2;
    m.fetch(1);
    value
}

/// `cmp.l (An)+,Dn` (14 cycles).
pub fn cmp_l_postinc<B: Board>(m: &mut Machine<B>, a: &mut u32) -> u32 {
    m.boundary();
    let high = m.read16(*a);
    let low = m.read16(*a + 2);
    *a += 4;
    m.fetch(1);
    m.idle(1);
    (u32::from(high) << 16) | u32::from(low)
}

/// `cmp.l (d16,An),Dn` (18 cycles).
pub fn cmp_l_disp<B: Board>(m: &mut Machine<B>, address: u32) -> u32 {
    m.boundary();
    m.fetch(1);
    let high = m.read16(address);
    let low = m.read16(address + 2);
    m.fetch(1);
    m.idle(1);
    (u32::from(high) << 16) | u32::from(low)
}

/// `move.w (An)+,(An)+` (12 cycles).
pub fn move_w_postinc_postinc<B: Board>(m: &mut Machine<B>, source: &mut u32, target: &mut u32) {
    m.boundary();
    let value = m.read16(*source);
    *source += 2;
    m.write16(*target, value);
    *target += 2;
    m.fetch(1);
}

/// `movea.l (d16,An),An` (16 cycles).
pub fn move_l_disp_reg<B: Board>(m: &mut Machine<B>, address: u32) -> u32 {
    m.boundary();
    m.fetch(1);
    let high = m.read16(address);
    let low = m.read16(address + 2);
    m.fetch(1);
    (u32::from(high) << 16) | u32::from(low)
}

/// `move.l #imm,(d16,An)` (24 cycles).
pub fn move_l_imm_disp<B: Board>(m: &mut Machine<B>, address: u32, value: u32) {
    m.boundary();
    m.fetch(3);
    m.write16(address, (value >> 16) as u16);
    m.write16(address + 2, value as u16);
    m.fetch(1);
}

/// `move.w (d16,An),(d16,An)` (20 cycles).
pub fn move_w_disp_disp<B: Board>(m: &mut Machine<B>, source: u32, target: u32) -> u16 {
    m.boundary();
    m.fetch(1);
    let value = m.read16(source);
    m.fetch(1);
    m.write16(target, value);
    m.fetch(1);
    value
}

/// `move.b (d16,An),(d16,An)` (20 cycles).
pub fn move_b_disp_disp<B: Board>(m: &mut Machine<B>, source: u32, target: u32) -> u8 {
    m.boundary();
    m.fetch(1);
    let value = m.read8(source);
    m.fetch(1);
    m.write8(target, value);
    m.fetch(1);
    value
}

/// `move.l (d16,An),(d16,An)` (28 cycles).
pub fn move_l_disp_disp<B: Board>(m: &mut Machine<B>, source: u32, target: u32) -> u32 {
    m.boundary();
    m.fetch(1);
    let high = m.read16(source);
    let low = m.read16(source + 2);
    m.fetch(1);
    m.write16(target, high);
    m.write16(target + 2, low);
    m.fetch(1);
    (u32::from(high) << 16) | u32::from(low)
}

/// `move.w (d8,PC,Xn),Dn` (14 cycles). The value comes from the decrypted
/// side, so the caller holds it as a constant.
pub fn pc_index_read<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.idle(1);
    m.fetch(3);
}

/// `move.b (d8,PC,Xn),(d16,An)` (22 cycles), with the same kind of source.
pub fn move_b_pc_index_disp<B: Board>(m: &mut Machine<B>, target: u32, value: u8) {
    m.boundary();
    m.idle(1);
    m.fetch(3);
    m.write8(target, value);
    m.fetch(1);
}

/// `move.w (d8,PC,Xn),(d16,An)` (22 cycles).
pub fn move_w_pc_index_disp<B: Board>(m: &mut Machine<B>, target: u32, value: u16) {
    m.boundary();
    m.idle(1);
    m.fetch(3);
    m.write16(target, value);
    m.fetch(1);
}

/// `move.l (d8,PC,Xn),(d16,An)` (30 cycles).
pub fn move_l_pc_index_disp<B: Board>(m: &mut Machine<B>, target: u32, value: u32) {
    m.boundary();
    m.idle(1);
    m.fetch(4);
    m.write16(target, (value >> 16) as u16);
    m.write16(target + 2, value as u16);
    m.fetch(1);
}

/// `move.l (d16,PC),(d16,An)` (28 cycles).
pub fn move_l_pc_disp<B: Board>(m: &mut Machine<B>, target: u32, value: u32) {
    m.boundary();
    m.fetch(4);
    m.write16(target, (value >> 16) as u16);
    m.write16(target + 2, value as u16);
    m.fetch(1);
}

/// `move.w (d8,PC,Xn),(An)` (18 cycles).
pub fn move_w_pc_index_ind<B: Board>(m: &mut Machine<B>, target: u32, value: u16) {
    m.boundary();
    m.idle(1);
    m.fetch(2);
    m.write16(target, value);
    m.fetch(1);
}

/// `add.l <mem>,Dn`, `sub.l <mem>,Dn` and the like: a long read, the next
/// fetch and one more period. Returns what was read.
pub fn op_l_mem_reg<B: Board>(m: &mut Machine<B>, src: Ea) -> u32 {
    let value = mv_l(m, src, Ea::Reg(0));
    m.idle(1);
    value
}

/// `adda.w <mem>,An`: a word read, the next fetch and two more periods.
/// Returns what was read.
pub fn op_w_mem_areg<B: Board>(m: &mut Machine<B>, src: Ea) -> u16 {
    let value = rd_w(m, src, false);
    m.idle(2);
    value
}

/// `cmpi.l #imm,(d16,An)` (24 cycles).
pub fn cmpi_l_disp<B: Board>(m: &mut Machine<B>, address: u32) -> u32 {
    m.boundary();
    m.fetch(3);
    let high = m.read16(address);
    let low = m.read16(address + 2);
    m.fetch(1);
    (u32::from(high) << 16) | u32::from(low)
}

/// `cmpi.b #imm,(d16,An)` (16 cycles).
pub fn cmpi_b_disp<B: Board>(m: &mut Machine<B>, address: u32) -> u8 {
    m.boundary();
    m.fetch(2);
    let value = m.read8(address);
    m.fetch(1);
    value
}

/// A word conditional branch that is not taken (12 cycles).
pub fn bcc_word_not_taken<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.idle(2);
    m.fetch(2);
}

/// `subq.l #n,Dn` (8 cycles).
pub fn subq_l<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(1);
    m.idle(2);
}

/// `jsr (d16,PC)` (18 cycles).
pub fn jsr_pc<B: Board>(m: &mut Machine<B>, ret: u32) {
    m.boundary();
    m.idle(1);
    m.fetch(1);
    push32(m, ret);
    m.fetch(1);
}

/// `jsr (d8,PC,Xn)` (22 cycles).
pub fn jsr_index<B: Board>(m: &mut Machine<B>, ret: u32) {
    m.boundary();
    m.idle(3);
    m.fetch(1);
    push32(m, ret);
    m.fetch(1);
}

/// `trap #n` (34 cycles). Pushes the low word of the return address, then
/// the status register, then the high word, on the supervisor stack. The
/// caller puts the mode back after the matching `rte`.
pub fn trap<B: Board>(m: &mut Machine<B>, ret: u32, sr: u16) {
    m.boundary();
    m.idle(2);
    m.set_supervisor(true);
    m.write16(m.a7 - 2, ret as u16);
    m.write16(m.a7 - 6, sr);
    m.write16(m.a7 - 4, (ret >> 16) as u16);
    m.a7 -= 6;
    m.fetch(4);
    m.idle(1);
}

/// `rte` (20 cycles). Returns the status register and address it popped.
pub fn rte<B: Board>(m: &mut Machine<B>) -> (u16, u32) {
    m.boundary();
    let sr = m.read16(m.a7);
    let high = m.read16(m.a7 + 2);
    let low = m.read16(m.a7 + 4);
    m.a7 += 6;
    m.fetch(2);
    (sr, (u32::from(high) << 16) | u32::from(low))
}

/// `tst.b (d8,An,Xn)` (14 cycles).
pub fn tst_b_index<B: Board>(m: &mut Machine<B>, address: u32) -> u8 {
    m.boundary();
    m.idle(1);
    m.fetch(1);
    let value = m.read8(address);
    m.fetch(1);
    value
}

/// `move.w #imm,(d8,An,Xn)` (18 cycles).
pub fn move_w_imm_index<B: Board>(m: &mut Machine<B>, address: u32, value: u16) {
    m.boundary();
    m.fetch(1);
    m.idle(1);
    m.fetch(1);
    m.write16(address, value);
    m.fetch(1);
}

/// `move.w Dn,(d8,An,Xn)` (14 cycles).
pub fn move_w_reg_index<B: Board>(m: &mut Machine<B>, address: u32, value: u16) {
    m.boundary();
    m.idle(1);
    m.fetch(1);
    m.write16(address, value);
    m.fetch(1);
}

// --- Composable forms ---------------------------------------------------------
//
// The six forms sf2-definitive's start-up slice (`ssf2xj` `0000c0-000227`)
// first wrote out by hand are these movers. sf2-definitive's bus log
// confirms each order, cycle for cycle:
//
// - `move.w #imm,(An)` is `mv_w(Imm, Ind)`, 12 cycles: fetch, write, fetch.
// - `move.l #imm,(An)+` is `mv_l(Imm, Ind)`, 20 cycles: two fetches, two
//   writes, a fetch.
// - `move.l (An)+,(d16,An)` and `move.l (An),(d16,An)` are
//   `mv_l(Ind, Disp)`, 24 cycles: two reads, a fetch, two writes, a fetch.
// - `move.l (An)+,(An)+` is `mv_l(Ind, Ind)`, 20 cycles: two reads, two
//   writes, a fetch.
// - `move.l (An)+,-(An)` is `mv_l(Ind, PreDec)`, 20 cycles: two reads,
//   then the prefetch, then the low word written before the high word. A
//   version with the prefetch last put the first write 4 cycles early at
//   `000170`.
// - `move.b (xxx).L,Dn` is `mv_b(Abs, Reg)`, 16 cycles: two fetches, a
//   read, a fetch.
//
// The caller steps the address registers for `(An)+` and `-(An)`.

/// An operand, with the address already worked out by the caller.
#[derive(Debug, Clone, Copy)]
pub enum Ea {
    /// `Dn` or `An`, holding this value.
    Reg(u32),
    /// `#imm`.
    Imm(u32),
    /// `(An)` or `(An)+`.
    Ind(u32),
    /// `-(An)`, with the address after the decrement.
    PreDec(u32),
    /// `(d16,An)` or `(d16,PC)`.
    Disp(u32),
    /// `(d8,An,Xn)`.
    Index(u32),
    /// `(xxx).L`.
    Abs(u32),
}

impl Ea {
    /// The cycles an operand's extension words cost before its access.
    fn extend<B: Board>(self, m: &mut Machine<B>, long: bool) {
        match self {
            Ea::Reg(_) | Ea::Ind(_) => {}
            // As a source, or as the operand of an instruction that changes
            // it in place. A move's destination does not come through here.
            Ea::PreDec(_) => m.idle(1),
            Ea::Imm(_) => m.fetch(if long { 2 } else { 1 }),
            Ea::Disp(_) => m.fetch(1),
            Ea::Index(_) => {
                m.idle(1);
                m.fetch(1);
            }
            Ea::Abs(_) => m.fetch(2),
        }
    }

    /// The extension words of a move's destination. When the source was
    /// read from memory and the destination is `(xxx).L`, the 68000 fetches
    /// only the first address word before the write and the second after
    /// it. Returns how many fetches are owed after the write.
    fn extend_for_move<B: Board>(self, m: &mut Machine<B>, src: Ea) -> u64 {
        let from_memory = !matches!(src, Ea::Reg(_) | Ea::Imm(_));
        if from_memory && matches!(self, Ea::Abs(_)) {
            m.fetch(1);
            1
        } else {
            self.extend(m, false);
            0
        }
    }

    fn address(self) -> u32 {
        match self {
            Ea::Ind(a) | Ea::PreDec(a) | Ea::Disp(a) | Ea::Index(a) | Ea::Abs(a) => a,
            Ea::Reg(_) | Ea::Imm(_) => panic!("operand has no address"),
        }
    }

    fn fetch_b<B: Board>(self, m: &mut Machine<B>) -> u8 {
        self.extend(m, false);
        match self {
            Ea::Reg(v) | Ea::Imm(v) => v as u8,
            _ => m.read8(self.address()),
        }
    }

    fn fetch_w<B: Board>(self, m: &mut Machine<B>) -> u16 {
        self.extend(m, false);
        match self {
            Ea::Reg(v) | Ea::Imm(v) => v as u16,
            _ => m.read16(self.address()),
        }
    }

    fn fetch_l<B: Board>(self, m: &mut Machine<B>) -> u32 {
        self.extend(m, true);
        match self {
            Ea::Reg(v) | Ea::Imm(v) => v,
            _ => {
                let a = self.address();
                let high = m.read16(a);
                let low = m.read16(a + 2);
                (u32::from(high) << 16) | u32::from(low)
            }
        }
    }
}

/// `move.b <src>,<dst>`. Returns the value moved.
pub fn mv_b<B: Board>(m: &mut Machine<B>, src: Ea, dst: Ea) -> u8 {
    m.boundary();
    let value = src.fetch_b(m);
    match dst {
        Ea::Reg(_) => m.fetch(1),
        Ea::PreDec(a) => {
            m.fetch(1);
            m.write8(a, value);
        }
        _ => {
            let late = dst.extend_for_move(m, src);
            m.write8(dst.address(), value);
            m.fetch(1 + late);
        }
    }
    value
}

/// `move.w <src>,<dst>`. Returns the value moved.
pub fn mv_w<B: Board>(m: &mut Machine<B>, src: Ea, dst: Ea) -> u16 {
    m.boundary();
    let value = src.fetch_w(m);
    match dst {
        Ea::Reg(_) => m.fetch(1),
        Ea::PreDec(a) => {
            m.fetch(1);
            m.write16(a, value);
        }
        _ => {
            let late = dst.extend_for_move(m, src);
            m.write16(dst.address(), value);
            m.fetch(1 + late);
        }
    }
    value
}

/// `move.l <src>,<dst>`. Returns the value moved. A push writes the low
/// word first; any other destination gets the high word first.
pub fn mv_l<B: Board>(m: &mut Machine<B>, src: Ea, dst: Ea) -> u32 {
    m.boundary();
    let value = src.fetch_l(m);
    match dst {
        Ea::Reg(_) => m.fetch(1),
        Ea::PreDec(a) => {
            m.fetch(1);
            m.write16(a + 2, value as u16);
            m.write16(a, (value >> 16) as u16);
        }
        _ => {
            let late = dst.extend_for_move(m, src);
            let a = dst.address();
            m.write16(a, (value >> 16) as u16);
            m.write16(a + 2, value as u16);
            m.fetch(1 + late);
        }
    }
    value
}

/// A byte read into a register operation: `tst.b`, `cmp.b`, `or.b`,
/// `add.b` and the like with a memory source, and `cmpi.b` or `btst #`
/// when `immediate` is set. Returns the byte.
pub fn rd_b<B: Board>(m: &mut Machine<B>, src: Ea, immediate: bool) -> u8 {
    m.boundary();
    if immediate {
        m.fetch(1);
    }
    let value = src.fetch_b(m);
    m.fetch(1);
    value
}

/// The word form of [`rd_b`].
pub fn rd_w<B: Board>(m: &mut Machine<B>, src: Ea, immediate: bool) -> u16 {
    m.boundary();
    if immediate {
        m.fetch(1);
    }
    let value = src.fetch_w(m);
    m.fetch(1);
    value
}

/// A byte read, changed and written back in place: `addq.b`, `subq.b`,
/// `st`, `clr.b`, and `ori.b`, `eori.b` or `bset #` when `immediate` is
/// set. The write is the last bus cycle. Returns the byte written.
pub fn rmw_b<B: Board>(m: &mut Machine<B>, dst: Ea, immediate: bool, change: impl FnOnce(u8) -> u8) -> u8 {
    m.boundary();
    if immediate {
        m.fetch(1);
    }
    dst.extend(m, false);
    let value = change(m.read8(dst.address()));
    m.fetch(1);
    m.write8(dst.address(), value);
    value
}

/// The word form of [`rmw_b`]: `add.w Dn,(An)+`, `subq.w #n,(d16,An)`.
pub fn rmw_w<B: Board>(m: &mut Machine<B>, dst: Ea, immediate: bool, change: impl FnOnce(u16) -> u16) -> u16 {
    m.boundary();
    if immediate {
        m.fetch(1);
    }
    dst.extend(m, false);
    let value = change(m.read16(dst.address()));
    m.fetch(1);
    m.write16(dst.address(), value);
    value
}

/// The long form: `addq.l #n,(d16,An)`. The low word is written first.
pub fn rmw_l<B: Board>(m: &mut Machine<B>, dst: Ea, change: impl FnOnce(u32) -> u32) -> u32 {
    m.boundary();
    dst.extend(m, false);
    let a = dst.address();
    let high = m.read16(a);
    let low = m.read16(a + 2);
    let value = change((u32::from(high) << 16) | u32::from(low));
    m.fetch(1);
    m.write16(a + 2, value as u16);
    m.write16(a, (value >> 16) as u16);
    value
}

/// `addi.l #imm,(d16,An)` and the like (32 cycles): the long form with two
/// words of immediate first.
pub fn rmw_l_imm<B: Board>(m: &mut Machine<B>, dst: Ea, change: impl FnOnce(u32) -> u32) -> u32 {
    m.boundary();
    m.fetch(2);
    dst.extend(m, false);
    let a = dst.address();
    let high = m.read16(a);
    let low = m.read16(a + 2);
    let value = change((u32::from(high) << 16) | u32::from(low));
    m.fetch(1);
    m.write16(a + 2, value as u16);
    m.write16(a, (value >> 16) as u16);
    value
}

/// An instruction that touches only registers, costing `cycles`: one fetch,
/// then internal periods. Forms that fetch more than once have helpers of
/// their own, because the interrupt is sampled at the last bus cycle.
///
/// One with internal periods samples the interrupt at its prefetch slot
/// (`start + 4`), as a nonzero shift does. In frame 1988 of the attract bus log
/// VBlank is raised 2.2 cycles into an 8-cycle `or.l D6,D2` at `01fdac` and
/// MAME takes it when that instruction ends; in frame 8972 of the 10,800-frame
/// attract bus log VBlank is raised 5.8 cycles into an 8-cycle `or.l D6,D3` at
/// `01fdae` and MAME executes `01fdb0` before taking VBlank.
pub fn reg<B: Board>(m: &mut Machine<B>, cycles: u64) {
    m.boundary();
    let start = m.clock;
    m.fetch(1);
    if cycles > 4 {
        m.idle((cycles - 4) / 2);
        m.last_bus = start + 4;
    }
}

/// `jmp (xxx).L` (12 cycles).
pub fn jmp_abs<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(3);
}

/// `jmp (d8,PC,Xn)` (14 cycles).
pub fn jmp_index<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.idle(3);
    m.fetch(2);
}

/// `move.l (d8,PC,Xn),Dn` or `movea.l` (18 cycles). The value comes from
/// the decrypted side, so the caller holds it as a constant.
pub fn pc_index_read_l<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.idle(1);
    m.fetch(4);
}

/// `adda.w (d8,PC,Xn),An` (18 cycles). MAME samples the interrupt
/// between the two final internal periods, after three program reads.
pub fn adda_w_pc_index<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.idle(1);
    m.fetch(3);
    m.idle(2);
    m.last_bus = m.clock - 2;
}

/// The value of a PC-relative table word, after the caller has spent the
/// instruction's fetch cycles. The player's verified key supplies this bus.
pub fn pc_word<B: Board>(m: &Machine<B>, address: usize, pc: u32) -> Result<u16, u32> {
    let bytes = m.opcodes.get(address..address + 2).ok_or(pc)?;
    Ok(u16::from_be_bytes(bytes.try_into().unwrap()))
}

/// The longword form of [`pc_word`].
pub fn pc_long<B: Board>(m: &Machine<B>, address: usize, pc: u32) -> Result<u32, u32> {
    let bytes = m.opcodes.get(address..address + 4).ok_or(pc)?;
    Ok(u32::from_be_bytes(bytes.try_into().unwrap()))
}

/// `cmpi.l #imm,Dn` (14 cycles).
pub fn cmpi_l_reg<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(3);
    m.idle(1);
}

/// `andi.l #imm,Dn` (16 cycles).
///
/// The last program fetch does not follow the other two at once. No bus
/// access shows the order, but the interrupt does. In the survey's long
/// run 05 it is raised 9.0 cycles into this instruction at 018bd0, and
/// MAME 0.289 takes it at the instruction's end, 20 cycles sooner than
/// three fetches and four idle cycles would have it. With the last fetch
/// two cycles later, every interrupt of that run and of long run 13 is
/// taken on the cycle MAME takes it: 11,073 and 10,777 frames.
pub fn and_l_imm<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(2);
    m.idle(1);
    m.fetch(1);
    m.idle(1);
}

/// `btst #n,Dn` (10 cycles).
pub fn btst_imm_reg<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(2);
    m.idle(1);
}

/// `move #imm,SR` (16 cycles). Sets the interrupt mask and the mode.
pub fn move_to_sr<B: Board>(m: &mut Machine<B>, value: u16) {
    m.boundary();
    m.fetch(1);
    m.idle(2);
    m.fetch(2);
    m.mask = ((value >> 8) & 7) as u8;
    m.set_supervisor(value & 0x2000 != 0);
}

/// `pea (d16,PC)` (16 cycles).
pub fn pea_disp<B: Board>(m: &mut Machine<B>, value: u32) {
    m.boundary();
    m.fetch(2);
    m.a7 -= 4;
    m.write16(m.a7, (value >> 16) as u16);
    m.write16(m.a7 + 2, value as u16);
}

/// The mode and mask a status register sets, as `rte` restores them or a
/// trap handler's rewritten frame hands them back. The condition codes are
/// left to the caller, which keeps the flags it needs. It spends no
/// cycles, which is what sets it apart from [`move_to_sr`].
pub fn set_sr<B: Board>(m: &mut Machine<B>, sr: u16) {
    m.mask = ((sr >> 8) & 7) as u8;
    m.set_supervisor(sr & 0x2000 != 0);
}

// --- Forms first found in ssf2xj's power-on code ----------------------------
//
// sf2-definitive's power-on slice (`boot.rs`) first used these instructions,
// and its `tests/power_on.rs` checks each against MAME's bus log: the total
// cost, and the cycle each data access lands on. None of them has met the
// interrupt yet, so the order of fetches and internal periods in a form with
// no data access is not confirmed. Most of them cost the same, in the same
// order, as a form above, so they use that form:
//
// - `move.w #imm,(An)+` is `mv_w(Imm, Ind)`, 12 cycles: fetch, write, fetch.
//   The caller steps the address register.
// - `ori.l #imm,Dn` is `adda_l_imm`, 16 cycles: three fetches, two periods.
// - `adda.l Dn,An`, `addq.l #n,An` and `subq.l #n,An` are `subq_l`,
//   8 cycles: a fetch, two periods.
// - `cmp.b (d16,An),Dn` is `read_b_disp`, 12 cycles: fetch, read, fetch.
// - `lea (xxx).W,An` is `lea_disp`, 8 cycles: two fetches.
//
// `btst #n,(xxx).W` with its operand in the ROM keeps a form of its own,
// `guard_btst`. No form above is four fetches and nothing else.
// `rd_b(Disp(address), true)` costs the same, but it needs the operand's
// address and reads the ROM byte.

/// `btst #n,(xxx).W` (16 cycles) with its operand in the ROM. The read is
/// not in MAME's bus log, so it is counted with the fetches.
pub fn guard_btst<B: Board>(m: &mut Machine<B>) {
    m.boundary();
    m.fetch(4);
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn and_ccr_samples_interrupt_at_final_prefetch() {
        // The first frame interrupt rises at cycle 197862.4. MAME 0.289
        // samples it before the final prefetch, 16 cycles into ANDI CCR.
        for (start, taken) in [(197_840, false), (197_850, true)] {
            let mut m = ready(start);
            m.bus_trace = Some(Vec::new());

            and_ccr(&mut m);
            assert_eq!(m.clock, start + 20);
            m.boundary();
            assert_eq!(m.stopped.is_some(), taken, "instruction began at {start}");
            let writes: Vec<_> = m.bus_trace.unwrap().iter().map(|event| event.clock).collect();
            assert_eq!(writes, if taken { vec![197_876, 197_899, 197_903] } else { vec![] });
        }
    }

    #[test]
    fn shift_samples_interrupt_after_two_initial_periods() {
        // Frame 1 rises at 197862.4: nonzero shifts place their prefetch at
        // `start + 4` (sampled through `start + 4.8`), matching taken `lsl.l #6`
        // (+2.2 in), taken `ror.w #4` (+3.0 and +3.4 in), untaken `ror.w #4`
        // (+6.2 in) and untaken `lsr.w #3` (+7.4 in).
        for (start, count, long, duration, taken) in [
            (197_860, 6, true, 20, true),
            (197_859, 4, false, 14, true),
            (197_856, 4, false, 14, false),
            (197_855, 3, false, 12, false),
        ] {
            let mut m = ready(start);
            shift(&mut m, count, long);
            assert_eq!(m.clock, start + duration);
            m.boundary();
            assert_eq!(m.stopped.is_some(), taken, "shift began at {start}");
        }
    }

    #[test]
    fn a_trap_enters_supervisor_mode_on_the_supervisor_stack() {
        let mut m = machine(0x100);
        m.a7 = 0x0100_0000;
        move_to_sr(&mut m, 0x0600);
        assert!(!m.supervisor);
        m.a7 = 0xff_7000;
        trap(&mut m, 0x00_0736, 0x0614);
        assert!(m.supervisor);
        assert_eq!(m.a7, 0x00ff_fffa);
        assert_eq!(m.get16(0xff_fffa), 0x0614);
        assert_eq!(m.get32(0xff_fffc), 0x0000_0736);
        assert_eq!(m.other_a7, 0xff_7000);
    }

    #[test]
    fn set_sr_changes_the_mask_and_the_stack() {
        let mut m = machine(0);
        m.a7 = 0x00ff_8000;
        set_sr(&mut m, 0x0500);
        assert_eq!(m.mask, 5);
        assert!(!m.supervisor);
        assert_eq!(m.other_a7, 0x00ff_8000);
        set_sr(&mut m, 0x2700);
        assert_eq!((m.mask, m.supervisor, m.a7), (7, true, 0x00ff_8000));
    }

    #[test]
    fn a_pc_relative_read_without_a_program_side_stops() {
        let m = machine(0x100);
        assert_eq!(pc_word(&m, 0x80, 0x00_0772), Err(0x00_0772));
    }

    /// One access, as `(cycle into the form, word address, read, data)`.
    type Access = (u64, u32, bool, u16);

    /// Run one form on a fresh bare board and return its length, where its
    /// last bus cycle began (both counted from its start), and its accesses.
    fn run(form: impl FnOnce(&mut Machine<Bare>)) -> (u64, u64, Vec<Access>) {
        let mut m = machine(0);
        m.set32(0xff_1000, 0x1122_3344);
        m.bus_trace = Some(Vec::new());
        let start = m.clock;
        form(&mut m);
        let trace = m.bus_trace.take().unwrap();
        let accesses = trace.iter().map(|e| (e.clock - start, e.address, e.read, e.data)).collect();
        (m.clock - start, m.last_bus - start, accesses)
    }

    #[test]
    fn the_start_up_movers_cost_and_order_as_the_comment_says() {
        // `move.w #imm,(An)`: fetch, write, fetch.
        assert_eq!(
            run(|m| {
                mv_w(m, Ea::Imm(0x2600), Ea::Ind(0xff_2000));
            }),
            (12, 8, vec![(4, 0xff_2000, false, 0x2600)])
        );
        // `move.l #imm,(An)+`: two fetches, two writes, a fetch.
        assert_eq!(
            run(|m| {
                mv_l(m, Ea::Imm(0xaabb_ccdd), Ea::Ind(0xff_2000));
            }),
            (20, 16, vec![(8, 0xff_2000, false, 0xaabb), (12, 0xff_2002, false, 0xccdd)])
        );
        // `move.l (An)+,(d16,An)`: two reads, a fetch, two writes, a fetch.
        assert_eq!(
            run(|m| {
                mv_l(m, Ea::Ind(0xff_1000), Ea::Disp(0xff_2000));
            }),
            (
                24,
                20,
                vec![
                    (0, 0xff_1000, true, 0x1122),
                    (4, 0xff_1002, true, 0x3344),
                    (12, 0xff_2000, false, 0x1122),
                    (16, 0xff_2002, false, 0x3344),
                ]
            )
        );
        // `move.l (An)+,(An)+`: two reads, two writes, a fetch.
        assert_eq!(
            run(|m| {
                mv_l(m, Ea::Ind(0xff_1000), Ea::Ind(0xff_2000));
            }),
            (
                20,
                16,
                vec![
                    (0, 0xff_1000, true, 0x1122),
                    (4, 0xff_1002, true, 0x3344),
                    (8, 0xff_2000, false, 0x1122),
                    (12, 0xff_2002, false, 0x3344),
                ]
            )
        );
        // `move.l (An)+,-(An)`: two reads, the prefetch, then the low word
        // written before the high word.
        assert_eq!(
            run(|m| {
                mv_l(m, Ea::Ind(0xff_1000), Ea::PreDec(0xff_2000));
            }),
            (
                20,
                16,
                vec![
                    (0, 0xff_1000, true, 0x1122),
                    (4, 0xff_1002, true, 0x3344),
                    (12, 0xff_2002, false, 0x3344),
                    (16, 0xff_2000, false, 0x1122),
                ]
            )
        );
        // `move.b (xxx).L,Dn`: two fetches, a read, a fetch.
        assert_eq!(
            run(|m| {
                assert_eq!(mv_b(m, Ea::Abs(0xff_1001), Ea::Reg(0)), 0x22);
            }),
            (16, 12, vec![(8, 0xff_1000, true, 0x0022)])
        );
    }

    #[test]
    fn the_power_on_instructions_cost_the_same_as_the_forms_they_use() {
        // Each pair is the form the archived crate had, written out, and the
        // form the comment block maps the instruction to.
        type Form = Box<dyn Fn(&mut Machine<Bare>)>;
        let pairs: [(&str, Form, Form); 5] = [
            (
                "move.w #imm,(An)+",
                Box::new(|m| {
                    m.boundary();
                    m.fetch(1);
                    m.write16(0xff_2000, 0xabcd);
                    m.fetch(1);
                }),
                Box::new(|m| {
                    mv_w(m, Ea::Imm(0xabcd), Ea::Ind(0xff_2000));
                }),
            ),
            (
                "ori.l #imm,Dn",
                Box::new(|m| {
                    m.boundary();
                    m.fetch(3);
                    m.idle(2);
                }),
                Box::new(adda_l_imm),
            ),
            (
                "adda.l Dn,An",
                Box::new(|m| {
                    m.boundary();
                    m.fetch(1);
                    m.idle(2);
                }),
                Box::new(subq_l),
            ),
            (
                "cmp.b (d16,An),Dn",
                Box::new(|m| {
                    m.boundary();
                    m.fetch(1);
                    m.read8(0xff_1001);
                    m.fetch(1);
                }),
                Box::new(|m| {
                    assert_eq!(read_b_disp(m, 0xff_1001), 0x22);
                }),
            ),
            (
                "lea (xxx).W,An",
                Box::new(|m| {
                    m.boundary();
                    m.fetch(2);
                }),
                Box::new(lea_disp),
            ),
        ];
        for (name, archived, form) in pairs {
            assert_eq!(run(archived), run(form), "{name}");
        }
        assert_eq!(run(guard_btst), (16, 12, vec![]));
    }

    #[test]
    fn a_form_with_a_const_count_still_takes_the_count_alone() {
        let mut m = machine(0);
        m.set32(0xff_2000, 0x1234_5678);
        m.set32(0xff_2004, 0x9abc_def0);
        let values = movem_l_load::<2>(&mut m, 0xff_2000, false);
        assert_eq!(values, [0x1234_5678, 0x9abc_def0]);
    }

    #[test]
    fn the_decimal_forms_carry_and_borrow() {
        let mut m = machine(0);
        m.set8(0xff_3000, 0x45);
        m.set8(0xff_3010, 0x67);
        let (mut source, mut destination) = (0xff_3001, 0xff_3011);
        assert!(abcd_mem_predec(&mut m, &mut source, &mut destination, false));
        assert_eq!(m.get8(0xff_3010), 0x12);
        m.set8(0xff_3020, 0x50);
        m.set8(0xff_3030, 0x25);
        let (mut source, mut destination) = (0xff_3021, 0xff_3031);
        assert!(sbcd_mem_predec(&mut m, &mut source, &mut destination, false));
        assert_eq!(m.get8(0xff_3030), 0x75);
    }
}
