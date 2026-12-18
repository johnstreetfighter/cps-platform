//! Instruction forms with explicit 68000 interrupt sample points.
//! Use these when the board can take an interrupt between the last
//! prefetch and the end of an instruction. The ordinary ops keep their
//! existing bus timing for boards that depend on it.
use crate::{
    ops::{self, Ea},
    Board, Machine,
};

/// Immediate bit operations and MULU on a register fetch two words.
/// The remaining clocks depend on the operation and the multiplier.
pub fn immediate_register<B: Board>(m: &mut Machine<B>, cycles: u64) {
    assert!(cycles >= 8 && cycles % 2 == 0);
    m.boundary();
    m.fetch(2);
    m.last_bus = m.clock;
    m.idle((cycles - 8) / 2);
}

/// OR.L and SUB.L with a memory source sample before the final two clocks.
pub fn long_source<B: Board>(m: &mut Machine<B>, address: Ea) -> u32 {
    let value = ops::op_l_mem_reg(m, address);
    m.last_bus = m.clock - 2;
    value
}

/// LEA with a word index samples after the first fetch and index calculation.
pub fn indexed_lea<B: Board>(m: &mut Machine<B>) {
    ops::lea_index(m);
    m.last_bus = m.clock - 6;
}

/// The displacement compare, like SUB.L, has two clocks after sampling.
pub fn compare_long<B: Board>(m: &mut Machine<B>, address: u32) -> u32 {
    let value = ops::cmp_l_disp(m, address);
    m.last_bus = m.clock - 2;
    value
}

pub fn bit_test<B: Board>(m: &mut Machine<B>) {
    immediate_register(m, 10);
}

/// ADDA, SUBA, ADDI and SUBI with an immediate long all sample at +12.
pub fn long_immediate<B: Board>(m: &mut Machine<B>) {
    ops::adda_l_imm(m);
    m.last_bus = m.clock - 4;
}

pub fn long_mask<B: Board>(m: &mut Machine<B>) {
    ops::and_l_imm(m);
    m.last_bus = m.clock - 4;
}

pub fn address_compare<B: Board>(m: &mut Machine<B>) {
    ops::cmpa_l(m);
    m.last_bus = m.clock - 2;
}

/// ANDI to CCR has its last prefetch at +16.
pub fn mask_ccr<B: Board>(m: &mut Machine<B>) {
    ops::reg(m, 20);
    m.last_bus = m.clock - 4;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_board::{machine, Bare};

    #[test]
    fn interrupt_samples_are_relative_to_instruction_entry() {
        type Op = fn(&mut Machine<Bare>);
        let cases: [(Op, u64, u64); 8] = [
            (bit_test, 10, 8),
            (|m| immediate_register(m, 46), 46, 8),
            (|m| immediate_register(m, 12), 12, 8),
            (indexed_lea, 12, 6),
            (long_immediate, 16, 12),
            (long_mask, 16, 12),
            (address_compare, 6, 4),
            (mask_ccr, 20, 16),
        ];
        let mut m = machine(16);
        for (op, cost, sample) in cases {
            let start = m.clock;
            op(&mut m);
            assert_eq!((m.clock - start, m.last_bus - start), (cost, sample));
        }
    }

    #[test]
    fn long_reads_keep_both_words_and_sample_before_the_final_idle() {
        let mut m = machine(16);
        m.write16(0xff_0100, 0x1234);
        m.write16(0xff_0102, 0x5678);
        let start = m.clock;
        assert_eq!(long_source(&mut m, Ea::Ind(0xff_0100)), 0x1234_5678);
        assert_eq!((m.clock - start, m.last_bus - start), (14, 12));
        let start = m.clock;
        assert_eq!(compare_long(&mut m, 0xff_0100), 0x1234_5678);
        assert_eq!((m.clock - start, m.last_bus - start), (18, 16));
    }
}
