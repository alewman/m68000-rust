// SPDX-License-Identifier: MIT
//! Rules the test sets never reach, carried from m68000-python's tests at `de16351`.
//!
//! The expected values are the reference's: the Motorola manuals' (PRM, UM) where its tests
//! cite them, else what it records as OBSERVED (WinUAE's tester core and MAME, run as closed
//! boxes). Each test names the Python test it carries; none takes a value from this crate.
//! `reference_sweep.rs` compares far more, but by check sums; these say which rule broke.

use m68000_rust::{Bus, BusError, CpuState, Cycle, StartError, AUTOVECTOR, M68000, SPURIOUS};

const NOP: u16 = 0x4E71;
const START: u32 = 0x1000;
const STACK: u32 = 0x8000;
const X: u16 = 0x10;
const N: u16 = 8;
const Z: u16 = 4;
const V: u16 = 2;
const C: u16 = 1;

/// Flat RAM with a write log, a bus-error window and every hook of [`Bus`].
struct Ram {
    bytes: Vec<u8>,
    writes: Vec<(u32, u16)>,
    /// (address, `step_clocks` - 4) of every word read.
    reads: Vec<(u32, u32)>,
    faulty: std::ops::Range<u32>,
    write_faulty: std::ops::Range<u32>,
    answer: i32,
    levels: Vec<(u8, u8)>,
    credit: u64,
    tas: Option<Vec<(u32, u8)>>,
    pulses: u32,
    irc: Vec<u16>,
}

impl Ram {
    fn word(&self, a: u32) -> u16 {
        u16::from_be_bytes([self.bytes[a as usize], self.bytes[a as usize + 1]])
    }
    fn long(&self, a: u32) -> u32 {
        u32::from(self.word(a)) << 16 | u32::from(self.word(a + 2))
    }
    fn set_long(&mut self, a: u32, value: u32) {
        self.bytes[a as usize..a as usize + 4].copy_from_slice(&value.to_be_bytes());
    }
    fn load(&mut self, a: u32, words: &[u16]) {
        for (index, word) in words.iter().enumerate() {
            let at = a as usize + 2 * index;
            self.bytes[at..at + 2].copy_from_slice(&word.to_be_bytes());
        }
    }
    fn check(&self, a: u32, write: bool) -> Result<(), BusError> {
        if self.faulty.contains(&a) || write && self.write_faulty.contains(&a) {
            return Err(BusError);
        }
        Ok(())
    }
}

impl Bus for Ram {
    fn read_byte(&mut self, a: u32, _: Cycle) -> Result<u8, BusError> {
        self.check(a, false)?;
        Ok(self.bytes[a as usize])
    }
    fn read_word(&mut self, a: u32, cycle: Cycle) -> Result<u16, BusError> {
        self.check(a, false)?;
        self.reads.push((a, cycle.step_clocks - 4));
        Ok(self.word(a))
    }
    fn write_byte(&mut self, a: u32, value: u8, cycle: Cycle) -> Result<(), BusError> {
        self.check(a, true)?;
        self.irc.push(cycle.irc);
        self.writes.push((a, value.into()));
        self.bytes[a as usize] = value;
        Ok(())
    }
    fn write_word(&mut self, a: u32, value: u16, _: Cycle) -> Result<(), BusError> {
        self.check(a, true)?;
        self.writes.push((a, value));
        self.load(a, &[value]);
        Ok(())
    }
    fn acknowledge(&mut self, level: u8, cycle: Cycle) -> i32 {
        self.levels.push((level, cycle.fc));
        self.answer
    }
    fn acknowledge_clock_credit(&mut self) -> u64 {
        self.credit
    }
    fn tas_write(&mut self, a: u32, value: u8, cycle: Cycle) -> Result<(), BusError> {
        match &mut self.tas {
            Some(log) => log.push((a, value)),
            None => return self.write_byte(a, value, cycle),
        }
        Ok(())
    }
    fn reset_devices(&mut self) {
        self.pulses += 1;
    }
}

type Cpu = M68000<Ram>;

/// The reference's `with_vectors`: vector n's handler is at $2000 + 16n, all NOPs.
fn cpu() -> Cpu {
    let mut ram = Ram {
        bytes: vec![0; 1 << 24],
        writes: Vec::new(),
        reads: Vec::new(),
        faulty: 0..0,
        write_faulty: 0..0,
        answer: AUTOVECTOR,
        levels: Vec::new(),
        credit: 0,
        tas: None,
        pulses: 0,
        irc: Vec::new(),
    };
    for vector in 0..256 {
        ram.set_long(vector * 4, handler(vector));
    }
    ram.load(0x2000, &[NOP; 0x800]);
    M68000::new(ram)
}

fn handler(vector: u32) -> u32 {
    0x2000 + 16 * vector
}

/// The reference's `restart`: a program at $1000, SR and the active stack pointer set.
fn restart(cpu: &mut Cpu, words: &[u16], sr: u16) {
    cpu.bus.load(START, words);
    cpu.sr = sr;
    cpu.r[15] = STACK;
    cpu.set_pc(START).unwrap();
    cpu.clock = 0;
    cpu.bus.writes.clear();
}

/// The status register and the PC of the three-word frame on the stack.
fn frame(cpu: &Cpu) -> (u16, u32) {
    (cpu.bus.word(cpu.r[15]), cpu.bus.long(cpu.r[15] + 2))
}

fn at(cpu: &Cpu, vector: u32) -> bool {
    cpu.program_counter() == handler(vector)
}

// -- operands the test sets do not have --------------------------------------------------

/// `test_moveq_every_register_and_every_byte`: PRM 4-134.
#[test]
fn moveq_sign_extends_every_byte() {
    let mut cpu = cpu();
    for word in (0x7000..0x8000u16).filter(|word| word & 0x100 == 0) {
        let (register, data) = (usize::from(word >> 9 & 7), word as u8 as i8);
        restart(&mut cpu, &[word], 0x2700 | X | V | C);
        assert_eq!(cpu.step(), 4);
        assert_eq!(cpu.r[register], i32::from(data) as u32, "{word:04X}");
        let flags = X | if data < 0 { N } else { 0 } | if data == 0 { Z } else { 0 };
        assert_eq!(cpu.sr & 0x1F, flags, "{word:04X}");
    }
}

/// `test_addq_and_subq_on_an_address_register...` and `..._wrap_at_32_bits`: PRM 4-11, 4-182.
#[test]
fn addq_and_subq_change_all_of_an_address_register_and_no_flag() {
    let mut cpu = cpu();
    for (word, before, after) in [
        (0x504Au16, 0x0001_FFFFu32, 0x0002_0007u32), // ADDQ.W #8,A2
        (0x524A, 0x0001_FFFF, 0x0002_0000),
        (0x534A, 0x0002_0000, 0x0001_FFFF), // SUBQ.W #1,A2
        (0x518A, 4, 0xFFFF_FFFC),           // SUBQ.L #8,A2
        (0x514A, 0, 0xFFFF_FFF8),
        (0x528A, 0xFFFF_FFFF, 0),
        (0x504A, 0xFFFF_FFFA, 2),
    ] {
        restart(&mut cpu, &[word], 0x271F);
        cpu.r[10] = before;
        cpu.step();
        assert_eq!(cpu.r[10], after, "{word:04X} from {before:08X}");
        assert_eq!(cpu.sr & 0x1F, 0x1F, "{word:04X}");
    }
}

/// `test_move_combinations_the_gate_never_runs` and `test_addi_word_to_absolute_short`.
#[test]
fn moves_between_absolute_and_pc_relative_operands() {
    const D: u32 = 0xA1B2_C3D4;
    let programs: [(&[u16], usize, u32); 16] = [
        (&[0x11F8, 0x4000, 0x4100], 1, 0xA1),
        (&[0x13F8, 0x4000, 0, 0x4100], 1, 0xA1),
        (&[0x13F9, 0, 0x4000, 0, 0x4100], 1, 0xA1),
        (&[0x11FA, 0x001E, 0x4100], 1, 0xA1),
        (&[0x11FB, 0x001E, 0x4100], 1, 0xA1),
        (&[0x33F8, 0x4000, 0, 0x4100], 2, 0xA1B2),
        (&[0x33F9, 0, 0x4000, 0, 0x4100], 2, 0xA1B2),
        (&[0x31FA, 0x001E, 0x4100], 2, 0xA1B2),
        (&[0x33FA, 0x001E, 0, 0x4100], 2, 0xA1B2),
        (&[0x33FB, 0x001E, 0, 0x4100], 2, 0xA1B2),
        (&[0x33FC, 0x1234, 0, 0x4100], 2, 0x1234),
        (&[0x23F8, 0x4000, 0, 0x4100], 4, D),
        (&[0x21F9, 0, 0x4000, 0x4100], 4, D),
        (&[0x23F9, 0, 0x4000, 0, 0x4100], 4, D),
        (&[0x23FB, 0x001E, 0, 0x4100], 4, D),
        (&[0x21FC, 0x1234, 0x5678, 0x4100], 4, 0x1234_5678),
    ];
    let mut cpu = cpu();
    for (program, size, value) in programs {
        restart(&mut cpu, program, 0x2710);
        for address in [0x4000, 0x1020] {
            cpu.bus.set_long(address, D);
        }
        cpu.bus.set_long(0x4100, 0);
        cpu.step();
        let shift = 8 * (4 - size);
        assert_eq!(cpu.bus.long(0x4100), value << shift, "{program:04X?}");
        let negative = value << shift & 0x8000_0000 != 0;
        assert_eq!(cpu.sr & 0x1F, X | if negative { N } else { 0 });
    }
    restart(&mut cpu, &[0x0678, 0x1111, 0x4000], 0x2700); // ADDI.W #$1111,$4000.W
    cpu.bus.load(0x4000, &[0x2222]);
    assert_eq!(cpu.step(), 20); // UM Tables 8-5 and 8-1
    assert_eq!(cpu.bus.word(0x4000), 0x3333);
}

/// `test_move_long_with_a_zero_low_word_is_not_zero`: PRM 4-116.
#[test]
fn a_long_with_a_zero_low_word_is_not_zero() {
    let mut cpu = cpu();
    for program in [
        &[0x2080u16][..],
        &[0x20C0],
        &[0x2100],
        &[0x2140, 0x10],
        &[0x21C0, 0x4100],
        &[0x23C0, 0, 0x4100],
    ] {
        for (value, flags) in [(0x1234_0000, 0), (0x8000_0000, N), (0, Z)] {
            restart(&mut cpu, program, 0x2700);
            (cpu.r[0], cpu.r[8]) = (value, 0x4100);
            cpu.step();
            assert_eq!(cpu.sr & 0x1F, flags, "{program:04X?} {value:08X}");
        }
    }
}

/// `test_divu_overflow_at_the_boundary...`, `test_divs_at_the_signed_boundaries` and
/// `test_multiply_at_the_operand_boundaries`: PRM 4-96, 4-93, 4-141, 4-139.
#[test]
fn multiply_and_divide_at_the_edges() {
    let mut cpu = cpu();
    let mut run = |word: u16, d0: u32, d1: u32| {
        restart(&mut cpu, &[word], 0x2700);
        (cpu.r[0], cpu.r[1]) = (d0, d1);
        cpu.step();
        assert_eq!(cpu.program_counter(), START + 2, "no exception");
        (cpu.r[0], cpu.sr & 0xF)
    };
    for divisor in [1u32, 2, 0x1234, 0x7FFF, 0x8000, 0xFFFF] {
        let (kept, flags) = run(0x80C1, divisor << 16, divisor); // DIVU D1,D0
        assert!(kept == divisor << 16 && flags & V != 0, "{divisor:04X}");
        let fits = (divisor << 16) - 1;
        let (result, flags) = run(0x80C1, fits, divisor);
        assert_eq!(result, ((fits % divisor) << 16) | (fits / divisor));
        assert_eq!(flags & (V | C), 0);
    }
    for (dividend, divisor, quotient) in [
        (-32768i32, 1i32, Some(-32768i32)),
        (65535, 2, Some(32767)),
        (i32::MIN, -1, None),
        (32768, 1, None),
        (-32769, 1, None),
        (7, -2, Some(-3)),
        (-7, 2, Some(-3)),
    ] {
        let (result, flags) = run(0x81C1, dividend as u32, divisor as u32 & 0xFFFF);
        let Some(quotient) = quotient else {
            assert!(result == dividend as u32 && flags & V != 0, "{dividend}");
            continue;
        };
        let remainder = dividend - quotient * divisor;
        assert_eq!(result, (remainder as u32) << 16 | quotient as u16 as u32);
        assert_eq!(flags, if quotient < 0 { N } else { 0 }, "{dividend}");
    }
    let flags_of = |product: u32| {
        if product == 0 {
            Z
        } else if product >> 31 != 0 {
            N
        } else {
            0
        }
    };
    for (a, b) in [
        (0u16, 0u16),
        (0, 0xFFFF),
        (0xFFFF, 0),
        (0xFFFF, 0xFFFF),
        (1, 0x8000),
        (0x8000, 0x8000),
        (0x7FFF, 0x8000),
    ] {
        let unsigned = u32::from(a) * u32::from(b);
        let signed = (i32::from(a as i16) * i32::from(b as i16)) as u32;
        for (word, product) in [(0xC0C1, unsigned), (0xC1C1, signed)] {
            let got = run(word, 0xABCD_0000 | u32::from(a), b.into());
            assert_eq!(got, (product, flags_of(product)), "{a:04X} * {b:04X}");
        }
    }
}

/// `test_movem_with_an_empty_and_a_full_register_list`: PRM 4-128, UM Table 8-10.
#[test]
fn movem_with_no_register_and_with_all_sixteen() {
    let mut cpu = cpu();
    restart(&mut cpu, &[0x48A0, 0], 0x2700); // MOVEM.W <none>,-(A0)
    cpu.r[8] = 0x5000;
    assert_eq!(cpu.step(), 8);
    assert!(cpu.r[8] == 0x5000 && cpu.bus.writes.is_empty());
    restart(&mut cpu, &[0x4890, 0xFFFF], 0x2700); // MOVEM.W all,(A0)
    cpu.r = std::array::from_fn(|n| 0x1111_0000 + n as u32);
    cpu.r[8] = 0x5000;
    assert_eq!(cpu.step(), 8 + 4 * 16);
    for index in 0..16 {
        assert_eq!(
            cpu.bus.word(0x5000 + 2 * index),
            cpu.r[index as usize] as u16
        );
    }
    restart(&mut cpu, &[0x4C90, 0xFFFF], 0x2700); // MOVEM.W (A0),all
    cpu.bus.load(
        0x5000,
        &std::array::from_fn::<_, 16, _>(|n| 0x8000 + n as u16),
    );
    cpu.r[8] = 0x5000;
    assert_eq!(cpu.step(), 12 + 4 * 16);
    assert_eq!(cpu.r, std::array::from_fn(|n| 0xFFFF_8000 + n as u32));
}

// -- exceptions ---------------------------------------------------------------------------

/// `test_divide_by_zero_flags`, `..._traps_whatever_the_dividend` and
/// `test_exception_clocks_the_gate_never_measures`: UM 6.3.5, Table 8-14; flags OBSERVED.
#[test]
fn divide_by_zero() {
    let mut cpu = cpu();
    for incoming in [0, 0x1F] {
        for dividend in [
            0x1234u32,
            0,
            0x7FFF_0000,
            0x8000_1234,
            0xFFFF_0000,
            0x1_0000,
        ] {
            let upper = (dividend >> 16) as u16;
            let unsigned = if upper & 0x8000 != 0 { N } else { 0 } | if upper == 0 { Z } else { 0 };
            for (word, flags) in [(0x80C1, unsigned), (0x81C1, Z)] {
                restart(&mut cpu, &[word], 0x2700 | incoming);
                (cpu.r[0], cpu.r[1]) = (dividend, 0);
                assert_eq!(cpu.step(), 38);
                assert!(at(&cpu, 5) && cpu.r[0] == dividend, "{word:04X}");
                let expected = 0x2700 | incoming & X | flags;
                assert_eq!(
                    frame(&cpu),
                    (expected, START + 2),
                    "{word:04X} {dividend:X}"
                );
            }
        }
    }
}

/// `test_chk_flags_when_the_register_is_zero`: PRM 4-69; flags OBSERVED.
#[test]
fn chk_of_zero() {
    let mut cpu = cpu();
    for (bound, traps) in [(0u32, false), (1, false), (0x7FFF, false), (0xFFFF, true)] {
        restart(&mut cpu, &[0x4181], 0x271F); // CHK D1,D0
        (cpu.r[0], cpu.r[1]) = (0, bound);
        cpu.step();
        let status = if traps { frame(&cpu).0 } else { cpu.sr };
        assert_eq!(at(&cpu, 6), traps, "{bound:X}");
        assert_eq!(status & 0x1F, X | Z, "{bound:X}");
    }
}

/// `test_a_traced_trap_takes_the_trap_then_the_trace` and
/// `test_no_trace_follows_an_instruction_that_was_not_executed`: UM 6.3.8.
#[test]
fn trace_follows_what_was_executed_and_nothing_else() {
    let mut cpu = cpu();
    restart(&mut cpu, &[0x4E40], 0xA700); // TRAP #0, traced
    cpu.step();
    assert!(at(&cpu, 32));
    assert_eq!(cpu.step(), 34); // UM Table 8-14
    assert!(at(&cpu, 9));
    assert_eq!(frame(&cpu).1, handler(32));
    for (program, sr, vector) in [
        (&[0x4AFCu16][..], 0xA700, 4),
        (&[0x4AFD], 0xA700, 4),
        (&[0xA000], 0xA700, 10),
        (&[0xF000], 0xA700, 11),
        (&[0x4E70], 0x8000, 8),
        (&[0x027C, 0xFFFF], 0x8000, 8),
    ] {
        restart(&mut cpu, program, sr);
        cpu.set_ssp(STACK);
        cpu.step();
        assert!(at(&cpu, vector), "{program:04X?}");
        assert_eq!(frame(&cpu).1, START, "its own address");
        cpu.step();
        assert_eq!(cpu.program_counter(), handler(vector) + 2, "no trace");
    }
}

/// `test_an_address_error_inside_exception_processing...` and
/// `test_trapv_with_an_odd_vector_stacks_trapv_as_the_ir`: UM Figure 6-7; group 2 OBSERVED.
#[test]
fn an_odd_vector_faults_with_i_n_set_for_group_1_only() {
    for (word, vector, i_n) in [(0x4AFCu16, 4u32, 8u16), (0x4E40, 32, 0), (0x80C1, 5, 0)] {
        let mut cpu = cpu();
        cpu.bus.set_long(vector * 4, 0x4001);
        restart(&mut cpu, &[word], 0x2000);
        cpu.step();
        assert!(at(&cpu, 3), "{word:04X}");
        assert_eq!(cpu.bus.word(cpu.r[15]) & 0x1F, 0x10 | i_n | 6, "{word:04X}");
        assert_eq!(cpu.bus.long(cpu.r[15] + 2), 0x4001);
    }
    let mut cpu = cpu();
    cpu.bus.set_long(7 * 4, 0x5001);
    restart(&mut cpu, &[0x4E76, 0x1234], 0x2702); // TRAPV with V set
    cpu.step();
    let sp = cpu.r[15];
    assert_eq!(cpu.bus.word(sp + 6), 0x4E76, "IR is TRAPV");
    assert_eq!(cpu.bus.word(sp), 0x4E60 | 0x10 | 6, "I/N clear, a read");
    assert_eq!(
        (cpu.bus.long(sp + 10), cpu.bus.long(sp + 16)),
        (0x1002, 0x1002)
    );
}

/// `test_a_bus_error_takes_vector_two...`, `test_a_bus_error_on_a_queue_refill...`,
/// `test_a_prefetch_bus_error_frame` and `test_a_bus_error_on_the_write_half_of_tas...`:
/// UM 6.3.9.1, Figure 6-7 and Table 3-2.
#[test]
fn a_bus_error_on_each_kind_of_access() {
    let edge = 0x8F_FFFC; // the word after next is the first faulty one
    for (start, program, information, address) in [
        (START, &[0x3039u16, 0x90, 0][..], 0x15, 0x90_0000u32),
        (START, &[0x33C0, 0x90, 0], 0x05, 0x90_0000),
        (START, &[0x1039, 0x90, 1], 0x15, 0x90_0001),
        (START, &[0x13C0, 0x90, 1], 0x05, 0x90_0001),
        (START, &[0x4EF9, 0x90, 0], 0x16, 0x90_0000),
        (0x8F_F000, &[0x103A, 0x0FFF], 0x16, 0x90_0001),
        (0x8F_F000, &[0x303A, 0x0FFE], 0x16, 0x90_0000),
        (edge, &[NOP, 0x1234], 0x16, 0x90_0000),
        (edge, &[0x303C, 0x1234], 0x16, 0x90_0000),
        (edge, &[0x4850], 0x16, 0x90_0000), // PEA (A0), before its push
    ] {
        let mut cpu = cpu();
        cpu.bus.faulty = 0x90_0000..0x91_0000;
        cpu.bus.load(start, program);
        cpu.sr = 0x2700;
        cpu.r[15] = STACK;
        cpu.set_pc(start).unwrap();
        cpu.step();
        assert!(at(&cpu, 2), "{program:04X?}");
        let sp = cpu.r[15];
        assert_eq!(sp, STACK - 14, "a seven-word frame");
        assert_eq!(cpu.bus.word(sp) & 0x1F, information, "{program:04X?}");
        assert_eq!(cpu.bus.long(sp + 2), address, "{program:04X?}");
        assert_eq!(cpu.bus.word(sp + 8) & 0xFF00, 0x2700);
        if program[0] == NOP {
            // The next opcode has already moved to IR, and the PC is the faulting address.
            assert_eq!(
                (cpu.bus.word(sp + 6), cpu.bus.long(sp + 10)),
                (0x1234, 0x90_0000)
            );
        }
    }
    let mut cpu = cpu();
    restart(&mut cpu, &[0x4AD0], 0x2700); // TAS (A0): only its write half faults
    cpu.r[8] = 0x4000;
    cpu.bus.write_faulty = 0x4000..0x4001;
    cpu.step();
    let sp = cpu.r[15];
    assert!(at(&cpu, 2) && sp == STACK - 14);
    assert_eq!(cpu.bus.word(sp) & 0x1F, 0x05, "a write, supervisor data");
    assert_eq!(cpu.bus.long(sp + 2), 0x4000);
}

// -- reset, interrupts and the host contract ------------------------------------------------

/// `test_the_reset_exception_takes_40_clocks_and_reads_the_ssp_vector_after_14` and
/// `test_reset_loads_the_stack_pointer_and_program_counter_from_the_vectors`: UM 6.3.1.
#[test]
fn reset_from_user_mode_with_trace_on() {
    let mut cpu = cpu();
    cpu.bus.set_long(0, 0x1_2340);
    cpu.bus.set_long(4, 0x5000);
    cpu.sr = 0x8004;
    assert_eq!(cpu.step_clocks(), 0, "nothing has run");
    assert_eq!(cpu.reset(), 40);
    let starts = [
        (0, 14),
        (2, 18),
        (4, 22),
        (6, 26),
        (0x5000, 30),
        (0x5002, 36),
    ];
    assert_eq!(cpu.bus.reads, starts);
    assert_eq!((cpu.clock, cpu.step_clocks()), (40, 40));
    assert_eq!((cpu.ssp(), cpu.r[15]), (0x1_2340, 0x1_2340));
    assert_eq!(cpu.program_counter(), 0x5000);
    assert_eq!(cpu.sr & 0xA700, 0x2700, "S set, T clear, mask 7");
    assert!(cpu.bus.writes.is_empty());
    cpu.bus.set_long(4, 0x12_5000);
    cpu.reset();
    assert_eq!(cpu.program_counter(), 0x12_5000, "both words of the vector");
}

/// `test_acknowledge_answers_a_vector_spurious_or_uninitialized`, `..._gets_the_level` and
/// `test_an_interrupt_is_not_traced`: UM 6.3.2 to 6.3.4, 6.2.5.
#[test]
fn an_interrupt_takes_the_vector_the_host_answers() {
    for (answer, vector) in [
        (0x40, 0x40),
        (255, 255),
        (SPURIOUS, 24),
        (AUTOVECTOR, 29),
        (256, 15),
        (300, 15),
    ] {
        let mut cpu = cpu();
        cpu.bus.answer = answer;
        restart(&mut cpu, &[NOP], 0xA000);
        cpu.set_ipl(5);
        let clocks = cpu.step();
        assert!(at(&cpu, vector), "{answer}");
        assert!(answer == AUTOVECTOR || clocks == 44, "UM Table 8-14");
        assert_eq!(cpu.bus.levels, [(5, 7)], "the level, in CPU space");
        assert_eq!(cpu.sr, 0x2500, "T clear, the mask raised");
        cpu.step();
        assert_eq!(cpu.program_counter(), handler(vector) + 2, "not traced");
    }
}

/// `test_level_seven_held_and_reasserted_is_taken_once`: UM 6.3.2.
#[test]
fn level_seven_set_again_is_not_a_new_edge() {
    let mut cpu = cpu();
    restart(&mut cpu, &[NOP; 8], 0x2700);
    for _ in 0..8 {
        cpu.set_ipl(7);
        cpu.step();
    }
    assert_eq!(cpu.r[15], STACK - 6, "one frame");
}

/// `test_autovector_clocks_at_each_e_clock_phase` (MAME, T3), and this crate's
/// `acknowledge_clock_credit`, which moves the phase as setting `clock` does there.
#[test]
fn the_autovector_wait_follows_the_e_clock() {
    for (phase, clocks) in [55u32, 54, 53, 52, 51, 50, 49, 58, 57, 56]
        .iter()
        .enumerate()
    {
        for credit in 0..10 {
            let mut cpu = cpu();
            restart(&mut cpu, &[NOP], 0x2000);
            cpu.clock = (phase as u64 + 10 - credit) % 10;
            let start = cpu.clock;
            cpu.bus.credit = credit;
            cpu.set_ipl(1);
            assert_eq!(cpu.step(), *clocks, "phase {phase}, credit {credit}");
            assert_eq!(cpu.last_acknowledge_phase, phase as u32);
            assert_eq!(cpu.clock, start + credit + u64::from(*clocks));
        }
    }
}

/// `test_the_host_contract_edges` and `test_the_reset_instruction_calls_the_host_hook...`.
#[test]
fn the_hooks_see_tas_and_reset() {
    let mut cpu = cpu();
    cpu.bus.tas = Some(Vec::new());
    restart(&mut cpu, &[0x4AD0, 0x4E70], 0x2000); // TAS (A0); RESET
    cpu.r[8] = 0x4000;
    cpu.bus.bytes[0x4000] = 1;
    cpu.step();
    assert_eq!(cpu.bus.tas, Some(vec![(0x4000, 0x81)]));
    assert_eq!(cpu.bus.bytes[0x4000], 1, "not written by write_byte");
    let (r, sr) = (cpu.r, cpu.sr);
    assert_eq!(cpu.step(), 132); // UM Table 8-12
    assert_eq!((cpu.bus.pulses, cpu.r, cpu.sr), (1, r, sr));
}

/// `Cycle::irc`, which docs/layout.md describes: the word after the instruction in IR.
#[test]
fn a_data_access_carries_the_next_opcode_word() {
    let mut cpu = cpu();
    restart(&mut cpu, &[0x1080, 0x1234], 0x2700); // MOVE.B D0,(A0)
    cpu.r[8] = 0x4000;
    cpu.step();
    assert_eq!(cpu.bus.irc, [0x1234]);
}

#[test]
#[should_panic(expected = "0-7")]
fn set_ipl_refuses_level_eight() {
    cpu().set_ipl(8);
}

/// `test_set_pc_refuses_an_odd_address`; and starting somewhere ends a STOP (`cpu.py`).
#[test]
fn set_pc_refuses_an_odd_address_and_ends_a_stop() {
    let mut cpu = cpu();
    restart(&mut cpu, &[0x4E72, 0x2700], 0x2700);
    cpu.step();
    assert_eq!(cpu.set_pc(0x1001), Err(StartError::OddAddress));
    assert!(cpu.stopped);
    cpu.set_pc(0x2000).unwrap();
    assert!(!cpu.stopped && cpu.program_counter() == 0x2000);
}

/// `test_stop_has_ended_when_its_trace_entry_faults` (2026-12-31): an odd trace vector, and the
/// address error's handler runs on.
#[test]
fn stop_has_ended_when_its_trace_entry_faults() {
    let mut cpu = cpu();
    restart(&mut cpu, &[0x4E72, 0x2000], 0xA000);
    cpu.bus.set_long(9 * 4, 0x3001);
    cpu.bus.set_long(3 * 4, 0x2000);
    cpu.bus.load(0x2000, &[0x7001, 0x7002]);
    cpu.step();
    assert!(cpu.stopped);
    cpu.step();
    assert!(!cpu.stopped);
    cpu.step();
    cpu.step();
    assert_eq!(cpu.r[0], 2);
}

/// `test_the_stack_pointers_can_be_read_and_written_in_either_mode`: PRM 1.3.
#[test]
fn the_two_stack_pointers_in_either_mode() {
    let mut cpu = cpu();
    cpu.r[15] = 0x1111;
    cpu.set_usp(0x2222);
    assert_eq!((cpu.ssp(), cpu.usp()), (0x1111, 0x2222));
    cpu.set_ssp(0x3333);
    assert_eq!(cpu.r[15], 0x3333);
    cpu.set_sr(0);
    assert_eq!(cpu.r[15], 0x2222);
    cpu.set_usp(0x4444);
    assert_eq!(cpu.r[15], 0x4444);
    cpu.set_ssp(0x5555);
    assert_eq!((cpu.ssp(), cpu.r[15]), (0x5555, 0x4444));
}

/// `test_restore_puts_each_stack_pointer_in_its_place`, `test_cpu_state_rejects_values...`,
/// the `a7` line of `test_cpu_state_is_immutable...` and `test_a_halted_step_reports...`.
#[test]
fn a_restored_state_and_a_halted_step() {
    let mut cpu = cpu();
    let user = CpuState {
        sr: 0x15,
        usp: 0x1234,
        ssp: 0x5678,
        halted: true,
        ..CpuState::default()
    };
    let system = CpuState {
        sr: 0x2015,
        ..user.clone()
    };
    assert_eq!((user.a7(), system.a7()), (0x1234, 0x5678));
    cpu.restore_state(&user);
    assert_eq!((cpu.r[15], cpu.ssp()), (0x1234, 0x5678));
    assert_eq!(cpu.capture_state(), user);
    restart(&mut cpu, &[NOP], 0x2700);
    cpu.halted = true;
    cpu.set_ipl(7);
    cpu.reset();
    cpu.halted = true;
    assert_eq!((cpu.step(), cpu.step_clocks(), cpu.clock), (4, 4, 44));
    cpu.reset();
    assert!(!cpu.halted, "RESET ends a halt (UM 5.4.4)");
    assert_eq!(CpuState::default().ssp, 0);
    let at_seven = CpuState {
        ipl: 7,
        ..user.clone()
    };
    assert_eq!(at_seven.validate(), Ok(()));
    for (change, field) in [
        (
            CpuState {
                sr: 0x4000,
                ..user.clone()
            },
            "sr",
        ),
        (
            CpuState {
                sr: 0x0080,
                ..user.clone()
            },
            "sr",
        ),
        (
            CpuState {
                pc: 0x1001,
                ..user.clone()
            },
            "pc",
        ),
        (
            CpuState {
                ipl: 8,
                ..user.clone()
            },
            "ipl",
        ),
    ] {
        assert!(change.validate().unwrap_err().starts_with(field));
    }
    assert_eq!(user.validate(), Ok(()));
}

/// `test_defined_word_count_matches_the_opcode_map` and `test_known_words`: PRM Section 8.
#[test]
fn the_opcode_map_has_45815_words() {
    use m68000_rust::dispatch::{decode, names, Op};
    for word in 0..=0xFFFFu16 {
        assert_eq!(decode(word), names()[usize::from(word)], "{word:04X}");
    }
    let count = |op: Op| names().iter().filter(|name| **name == op).count();
    assert_eq!((count(Op::line_a), count(Op::line_f)), (4096, 4096));
    assert_eq!(count(Op::illegal), 65536 - 45815 - 8192); // ILLEGAL itself included
    for (word, op) in [
        (0x4E71, Op::nop),
        (0x4AFC, Op::illegal),
        (0x61FF, Op::bsr),
        (0x0108, Op::movep),
        (0x4E7A, Op::illegal),
        (0x42C0, Op::illegal),
        (0x307C, Op::movea),
        (0x13FC, Op::r#move),
        (0x107C, Op::illegal),
    ] {
        assert_eq!(names()[word], op, "{word:04X}");
    }
}

/// What `capture_state` of a new `M68000CPU` and a `CPUState()` hold.
#[test]
fn a_new_cpu_is_in_the_reference_s_first_state() {
    let zero = CpuState::default();
    assert_eq!((zero.sr, zero.pc, zero.ir, zero.irc), (0x2700, 0, 0, 0));
    let new = M68000::new(cpu().bus).capture_state();
    let first = CpuState {
        pc: 0xFFFF_FFFC,
        ..zero
    };
    assert_eq!(new, first);
}
