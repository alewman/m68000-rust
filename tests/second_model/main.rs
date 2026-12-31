// SPDX-License-Identifier: MIT
//! A second, smaller 68000 beside the crate, on random programs with every request a host can make.
//!
//! The model shares no code with `src/` and works another way. The crate runs an instruction: it
//! reads, reckons and writes as it goes. Here an instruction is first *planned*, whole, from the
//! registers and the memory as they stand: a list of [`Act`]s, each a bus cycle, some idle
//! clocks, or one register or flag that changes at that place. Then the list is *played* on the
//! bus. A fault at any access cuts the list there, so what the frame shows and what the registers
//! hold are what stands before the cut, and no handler has to say so. The arithmetic is done on
//! wide integers whose range decides V and C, a shift on a row of bits.
//!
//! Its rules are those of m68000-python's pages: `docs/timing.md` (the clocks, UM Section 8),
//! `start-here.md` (encodings, flags, exceptions, the queue), `undocumented-behavior.md` (the
//! order of the accesses, what a fault leaves; recorded there from SingleStepTests/m68000),
//! `interrupt-lifecycle.md` (interrupts, STOP, the sample clock) and `cpu-state.md`; of the host
//! itself, this repository's `docs/layout.md`. It cannot show that those rules are the chip's,
//! only that the crate and a second reading of them agree: every field of `CpuState`, the clocks,
//! and every access in its order with its function code, its clock and the queue behind it.
//!
//! What the pages leave open is not judged: the model takes it over from the crate and goes on
//! ([`Model::fault`]).

mod side_by_side;

use m68000_rust::{Bus, BusError, CpuState, Cycle, AUTOVECTOR, M68000, SPURIOUS};

const T: u16 = 0x8000;
const S: u16 = 0x2000;
const SP: usize = 15;
const X: u16 = 16;
const N: u16 = 8;
const Z: u16 = 4;
const V: u16 = 2;
const C: u16 = 1;

// ------------------------------------------------------------------------------- the world outside

/// What the host sees, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    Read(u32, u32, Cycle),
    Write(u32, u32, u16, Cycle),
    TasWrite(u32, u8, Cycle),
    Acknowledge(u8, Cycle),
    Credit,
    Odd(u32, bool, u8),
    Pulse,
}

/// A ROM of 256 vectors, and 64 KiB of RAM seen again and again in the rest of the 16 MiB.
#[derive(Clone)]
struct World {
    vectors: Vec<u8>,
    ram: Vec<u8>,
    log: Vec<Seen>,
    /// The accesses of the coming call that end in BERR, by their number.
    fail: Vec<usize>,
    accesses: usize,
    answer: i32,
    credit: u64,
    drops_tas: bool,
}

impl World {
    fn peek(&self, at: u32) -> u8 {
        let at = at as usize & 0xFF_FFFF;
        *self.vectors.get(at).unwrap_or(&self.ram[at & 0xFFFF])
    }
    fn peek_word(&self, at: u32) -> u16 {
        u16::from_be_bytes([self.peek(at), self.peek(at.wrapping_add(1))])
    }
    fn poke(&mut self, at: u32, value: u8) {
        if at & 0xFF_FFFF >= 0x400 {
            self.ram[at as usize & 0xFFFF] = value;
        }
    }
    fn poke_word(&mut self, at: u32, value: u16) {
        let [high, low] = value.to_be_bytes();
        self.poke(at, high);
        self.poke(at.wrapping_add(1), low);
    }
    fn begin(&mut self, fail: &[usize]) {
        self.log.clear();
        self.accesses = 0;
        self.fail = fail.to_vec();
    }
    fn note(&mut self, seen: Seen) -> Result<(), BusError> {
        self.log.push(seen);
        self.accesses += 1;
        if self.fail.contains(&(self.accesses - 1)) {
            return Err(BusError);
        }
        Ok(())
    }
}

impl Bus for World {
    fn read_byte(&mut self, at: u32, cycle: Cycle) -> Result<u8, BusError> {
        self.note(Seen::Read(at, 1, cycle))?;
        Ok(self.peek(at))
    }
    fn read_word(&mut self, at: u32, cycle: Cycle) -> Result<u16, BusError> {
        self.note(Seen::Read(at, 2, cycle))?;
        Ok(self.peek_word(at))
    }
    fn write_byte(&mut self, at: u32, value: u8, cycle: Cycle) -> Result<(), BusError> {
        self.note(Seen::Write(at, 1, u16::from(value), cycle))?;
        self.poke(at, value);
        Ok(())
    }
    fn write_word(&mut self, at: u32, value: u16, cycle: Cycle) -> Result<(), BusError> {
        self.note(Seen::Write(at, 2, value, cycle))?;
        self.poke_word(at, value);
        Ok(())
    }
    fn tas_write(&mut self, at: u32, value: u8, cycle: Cycle) -> Result<(), BusError> {
        self.note(Seen::TasWrite(at, value, cycle))?;
        if !self.drops_tas {
            self.poke(at, value);
        }
        Ok(())
    }
    fn acknowledge(&mut self, level: u8, cycle: Cycle) -> i32 {
        self.log.push(Seen::Acknowledge(level, cycle));
        self.answer
    }
    fn acknowledge_clock_credit(&mut self) -> u64 {
        self.log.push(Seen::Credit);
        self.credit
    }
    fn address_error(&mut self, at: u32, write: bool, fc: u8) {
        self.log.push(Seen::Odd(at, write, fc));
    }
    fn reset_devices(&mut self) {
        self.log.push(Seen::Pulse);
    }
}

// ----------------------------------------------------------------------------------- the registers

/// The registers of the mode the CPU is in, A7 last, and the A7 of the other mode.
#[derive(Clone, Copy, Debug)]
struct File {
    r: [u32; 16],
    other: u32,
    sr: u16,
}

impl File {
    fn supervisor(&self) -> bool {
        self.sr & S != 0
    }
    /// The whole SR: five bits of it are not there, and A7 follows S.
    fn set_sr(&mut self, value: u16) {
        let was = self.supervisor();
        self.sr = value & 0xA71F;
        if self.supervisor() != was {
            std::mem::swap(&mut self.other, &mut self.r[SP]);
        }
    }
    fn stacks(&self) -> (u32, u32) {
        if self.supervisor() {
            (self.other, self.r[SP])
        } else {
            (self.r[SP], self.other)
        }
    }
    fn code(&self, program: bool) -> u8 {
        (if self.supervisor() { 5 } else { 1 }) + u8::from(program)
    }
}

// ---------------------------------------------------------------------------------- the arithmetic

fn signed(value: u32, size: u32) -> i64 {
    let bits = 8 * size;
    let value = i64::from(value) & ((1 << bits) - 1);
    if value >> (bits - 1) == 0 {
        value
    } else {
        value - (1 << bits)
    }
}
fn extend(value: u32, size: u32) -> u32 {
    signed(value, size) as u32
}
fn cut(value: u32, size: u32) -> u32 {
    (u64::from(value) % (1 << (8 * size))) as u32
}
fn nz(value: u32, size: u32) -> u16 {
    let value = signed(value, size);
    (if value < 0 { N } else { 0 }) | (if value == 0 { Z } else { 0 })
}

/// A sum or difference of three, and X N Z V C: V when the signed one is out of the size's range,
/// C and X when the unsigned one is.
fn reckon(minus: bool, a: u32, b: u32, x: bool, size: u32) -> (u32, u16) {
    let of = |a: i64, b: i64| {
        let b = b + i64::from(x);
        a + if minus { -b } else { b }
    };
    let range = 1i64 << (8 * size);
    let plain = of(i64::from(cut(a, size)), i64::from(cut(b, size)));
    let with_signs = of(signed(a, size), signed(b, size));
    let result = plain.rem_euclid(range) as u32;
    let v = !(-range / 2..range / 2).contains(&with_signs);
    let c = !(0..range).contains(&plain);
    let flags = nz(result, size) | if v { V } else { 0 } | if c { X | C } else { 0 };
    (result, flags)
}

/// ABCD, SBCD and NBCD: the binary sum, then 6 for each digit that left its range. N is the sign
/// of the result; V, that the correction moved the sign, up for a sum and down for a difference.
fn decimal(minus: bool, a: u32, b: u32, x: bool) -> (u32, u16) {
    let (a, b, x) = (a as i32 & 0xFF, b as i32 & 0xFF, i32::from(x));
    let (plain, corrected) = if minus {
        let plain = a - b - x;
        let low = if (a & 15) - (b & 15) - x < 0 { 6 } else { 0 };
        (plain, plain - low - if plain < 0 { 0x60 } else { 0 })
    } else {
        let plain = a + b + x;
        let low = if (a & 15) + (b & 15) + x > 9 { 6 } else { 0 };
        (plain, plain + low + if plain > 0x99 { 0x60 } else { 0 })
    };
    let result = corrected as u8;
    let v = (plain as u8 ^ result) & 0x80 != 0 && (result & 0x80 == 0) == minus;
    let c = !(0..256).contains(&corrected);
    let flags = nz(u32::from(result), 1) | if v { V } else { 0 } | if c { X | C } else { 0 };
    (u32::from(result), flags)
}

/// The kind of a shift as its two bits say it: AS, LS, ROX, RO. The bits stand in a row, the one
/// that goes out next first, and X is one of the row for ROX.
fn shift(kind: u16, left: bool, value: u32, count: u32, size: u32, x: bool) -> (u32, u16) {
    let bits = 8 * size;
    let from = |n: u32| if left { bits - 1 - n } else { n };
    let mut row: std::collections::VecDeque<bool> =
        (0..bits).map(|n| value >> from(n) & 1 == 1).collect();
    let sign = |row: &std::collections::VecDeque<bool>| row[if left { 0 } else { row.len() - 1 }];
    let (mut c, mut new_x, mut v) = (kind == 2 && x, x, false);
    for _ in 0..count {
        let before = sign(&row);
        let out = row.pop_front().unwrap();
        row.push_back(match kind {
            0 => !left && before,
            1 => false,
            2 => new_x,
            _ => out,
        });
        c = out;
        if kind != 3 {
            new_x = out;
        }
        v |= kind == 0 && sign(&row) != before;
    }
    let result = row
        .iter()
        .enumerate()
        .fold(0, |sum, (n, bit)| sum | u32::from(*bit) << from(n as u32));
    let flags = nz(result, size)
        | if v { V } else { 0 }
        | if c { C } else { 0 }
        | if new_x { X } else { 0 };
    (result, flags)
}

/// PRM Table 3-19; an odd number is the even one's opposite.
fn holds(condition: u16, sr: u16) -> bool {
    let [n, z, v, c] = [N, Z, V, C].map(|flag| sr & flag != 0);
    let even = match condition >> 1 {
        0 => true,
        1 => !(c || z),
        2 => !c,
        3 => !z,
        4 => !v,
        5 => !n,
        6 => n == v,
        _ => n == v && !z,
    };
    even == (condition & 1 == 0)
}

/// The clocks of a division, docs/timing.md under Table 8-4.
fn division_clocks(a: i64, b: i64, with_signs: bool) -> u32 {
    let (top, by) = (a.unsigned_abs(), b.unsigned_abs());
    let minus = u32::from(with_signs && a < 0);
    if top >> 16 >= by {
        return if with_signs { 16 + 2 * minus } else { 10 };
    }
    let quotient = top / by;
    if with_signs {
        let zeros = (1..16).filter(|bit| quotient >> bit & 1 == 0).count() as u32;
        return 120 + 4 * minus + 2 * u32::from((a < 0) != (b < 0)) + 2 * zeros;
    }
    let mut rest = top >> 16; // the partial remainder of the pencil-and-paper division
    let mut clocks = 76;
    for bit in (1..16).rev() {
        let one = quotient >> bit & 1;
        clocks += match (rest >> 15, one) {
            (1, _) => 0,
            (_, 1) => 2,
            _ => 4,
        };
        rest = 2 * rest + (top >> bit & 1) - one * by;
    }
    clocks
}

// ----------------------------------------------------------------------------------- the encodings

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[rustfmt::skip]
enum Op {
    Add, Sub, Cmp, And, Or, Eor,
    Addi, Subi, Cmpi, Andi, Ori, Eori,
    AndiCcr, OriCcr, EoriCcr, AndiSr, OriSr, EoriSr,
    Addq, Subq, Adda, Suba, Cmpa, Addx, Subx, Abcd, Sbcd, Cmpm,
    Neg, Negx, Not, Clr, Nbcd, Tst, Tas,
    Mulu, Muls, Divu, Divs, Chk,
    Btst, Bchg, Bclr, Bset, Shift, ShiftMemory,
    Move, Movea, Moveq, Movem, Movep, Lea, Pea, Exg, Swap, Ext, Link, Unlk, MoveUsp,
    MoveFromSr, MoveToCcr, MoveToSr,
    Bra, Bsr, Bcc, Dbcc, Scc, Jmp, Jsr, Rts, Rtr, Rte,
    Trap, Trapv, Reset, Nop, Stop, Illegal, LineA, LineF,
}

const PRIVILEGED: [Op; 8] = [
    Op::AndiSr,
    Op::OriSr,
    Op::EoriSr,
    Op::MoveToSr,
    Op::MoveUsp,
    Op::Rte,
    Op::Stop,
    Op::Reset,
];

// The twelve modes, numbered down the table of start-here.md.
const DN: u16 = 0;
const AN: u16 = 1;
const AT: u16 = 2;
const UP: u16 = 3;
const DOWN: u16 = 4;
const D16: u16 = 5;
const INDEX: u16 = 6;
const SHORT: u16 = 7;
const LONG: u16 = 8;
const PC16: u16 = 9;
const PC_INDEX: u16 = 10;
const IMMEDIATE: u16 = 11;

fn mode_of(field: u16) -> u16 {
    match (field >> 3 & 7, field & 7) {
        (7, n) if n < 5 => 7 + n,
        (7, _) => 99,
        (mode, _) => mode,
    }
}
fn data(mode: u16) -> bool {
    mode != AN && mode <= IMMEDIATE
}
fn data_alterable(mode: u16) -> bool {
    data(mode) && mode <= LONG
}
fn memory_alterable(mode: u16) -> bool {
    (AT..=LONG).contains(&mode)
}
fn control(mode: u16) -> bool {
    mode == AT || (D16..=PC_INDEX).contains(&mode)
}

/// PRM Section 8, by the fields of the word.
fn decode(word: u16) -> Op {
    let (high, op, size, low) = (word >> 9 & 7, word >> 6 & 7, word >> 6 & 3, word & 7);
    let mode = mode_of(word);
    let bit_8 = word & 0x100 != 0;
    let when = |good: bool, op: Op| if good { op } else { Op::Illegal };
    let bits = [Op::Btst, Op::Bchg, Op::Bclr, Op::Bset][usize::from(size)];
    match word >> 12 {
        0 if bit_8 && mode == AN => Op::Movep,
        0 if bit_8 && size == 0 => when(data(mode), bits),
        0 if high == 4 && !bit_8 && size == 0 => when(data(mode) && mode != IMMEDIATE, bits),
        0 if bit_8 || high == 4 => when(data_alterable(mode), bits),
        0 => {
            let i = usize::from(high);
            let status = [
                [Op::OriCcr, Op::OriSr],
                [Op::AndiCcr, Op::AndiSr],
                [Op::EoriCcr, Op::EoriSr],
            ];
            if mode == IMMEDIATE && size < 2 && matches!(high, 0 | 1 | 5) {
                return status[i.min(2)][usize::from(size)];
            }
            #[rustfmt::skip]
            let op = [Op::Ori, Op::Andi, Op::Subi, Op::Addi, Op::Illegal, Op::Eori, Op::Cmpi, Op::Illegal][i];
            when(size < 3 && data_alterable(mode), op)
        }
        line @ 1..=3 => {
            let from = data(mode) || (mode == AN && line != 1);
            match mode_of(op << 3 | high) {
                AN => when(from && line != 1, Op::Movea),
                to => when(from && data_alterable(to), Op::Move),
            }
        }
        4 if bit_8 => match size {
            2 => when(data(mode), Op::Chk),
            3 => when(control(mode), Op::Lea),
            _ => Op::Illegal,
        },
        4 => match (high, size) {
            (0, 3) => when(data_alterable(mode), Op::MoveFromSr),
            (2, 3) => when(data(mode), Op::MoveToCcr),
            (3, 3) => when(data(mode), Op::MoveToSr),
            (0, _) => when(data_alterable(mode), Op::Negx),
            (1, 0..=2) => when(data_alterable(mode), Op::Clr),
            (2, _) => when(data_alterable(mode), Op::Neg),
            (3, _) => when(data_alterable(mode), Op::Not),
            (4, 0) => when(data_alterable(mode), Op::Nbcd),
            (4, 1) if mode == DN => Op::Swap,
            (4, 1) => when(control(mode), Op::Pea),
            (4, _) if mode == DN => Op::Ext,
            (4, _) => when(mode == DOWN || (control(mode) && mode <= LONG), Op::Movem),
            (5, 3) => when(data_alterable(mode), Op::Tas),
            (5, _) => when(data_alterable(mode), Op::Tst),
            (6, 2 | 3) => when(mode == UP || control(mode), Op::Movem),
            (7, 2) => when(control(mode), Op::Jsr),
            (7, 3) => when(control(mode), Op::Jmp),
            (7, 1) => match (word >> 3 & 7, low) {
                (0 | 1, _) => Op::Trap,
                (2, _) => Op::Link,
                (3, _) => Op::Unlk,
                (4 | 5, _) => Op::MoveUsp,
                (6, 0) => Op::Reset,
                (6, 1) => Op::Nop,
                (6, 2) => Op::Stop,
                (6, 3) => Op::Rte,
                (6, 5) => Op::Rts,
                (6, 6) => Op::Trapv,
                (6, 7) => Op::Rtr,
                _ => Op::Illegal,
            },
            _ => Op::Illegal,
        },
        5 if size == 3 && mode == AN => Op::Dbcc,
        5 if size == 3 => when(data_alterable(mode), Op::Scc),
        5 => {
            let to = data_alterable(mode) || (mode == AN && size != 0);
            when(to, if bit_8 { Op::Subq } else { Op::Addq })
        }
        6 => match word >> 8 & 15 {
            0 => Op::Bra,
            1 => Op::Bsr,
            _ => Op::Bcc,
        },
        7 => when(!bit_8, Op::Moveq),
        line @ (8 | 12) => {
            let (multiply, logic) = (line == 12, if line == 12 { Op::And } else { Op::Or });
            match (bit_8, size) {
                (false, 3) => when(data(mode), if multiply { Op::Mulu } else { Op::Divu }),
                (true, 3) => when(data(mode), if multiply { Op::Muls } else { Op::Divs }),
                (true, 0) if mode <= AN => [Op::Sbcd, Op::Abcd][usize::from(multiply)],
                (true, 1) if mode <= AN => when(multiply, Op::Exg),
                (true, 2) if mode <= AN => when(multiply && mode == AN, Op::Exg),
                (true, _) => when(memory_alterable(mode), logic),
                (false, _) => when(data(mode), logic),
            }
        }
        line @ (9 | 13) => {
            let minus = line == 9;
            let of = |sub: Op, add: Op| if minus { sub } else { add };
            match (bit_8, size) {
                (_, 3) => when(mode <= IMMEDIATE, of(Op::Suba, Op::Adda)),
                (true, _) if mode <= AN => of(Op::Subx, Op::Addx),
                (true, _) => when(memory_alterable(mode), of(Op::Sub, Op::Add)),
                _ => when(
                    data(mode) || (mode == AN && size != 0),
                    of(Op::Sub, Op::Add),
                ),
            }
        }
        10 => Op::LineA,
        11 => match (bit_8, size) {
            (_, 3) => when(mode <= IMMEDIATE, Op::Cmpa),
            (true, _) if mode == AN => Op::Cmpm,
            (true, _) => when(data_alterable(mode), Op::Eor),
            _ => when(data(mode) || (mode == AN && size != 0), Op::Cmp),
        },
        14 if size == 3 => when(high < 4 && memory_alterable(mode), Op::ShiftMemory),
        14 => Op::Shift,
        _ => Op::LineF,
    }
}

// ---------------------------------------------------------------------------------------- the plan

/// One thing an instruction does, at its place among the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Idle(u32),
    /// A program word from the fetch address into the queue; the address moves on.
    Word,
    /// The fetch address is this from now on: a jump, or the queue read again.
    Go(u32),
    Read(u32, u32, bool),
    Write(u32, u32, u32),
    TasWrite(u32, u32),
    Reg(usize, u32),
    Sr(u16),
    /// The PC a fault stacks catches up with the fetch address (undocumented-behavior.md, "The
    /// stacked PC of an address error"), or with a target.
    Mark,
    MarkAt(u32),
    /// The decoder takes the next instruction's word: what a fault stacks as IR.
    Decode,
    /// Exception processing starts, of group 1 or not; the two words of a frame's PC and its SR.
    Exception(bool),
    Acknowledge(u8),
    /// The vector is read and becomes the fetch address; None: the acknowledged one.
    Vector(Option<u32>),
    Pulse,
    Stop,
    /// The interrupt inputs are looked at, where it is not the closing prefetch.
    Sample,
}

/// Where an operand is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Register(usize),
    Memory(u32),
    Queue,
}

struct Plan<'a> {
    world: &'a World,
    word: u16,
    irc: u16,
    pc: u32,
    /// The address of the next extension word.
    next: u32,
    file: File,
    acts: Vec<Act>,
}

impl Plan<'_> {
    // ----- small steps

    fn act(&mut self, act: Act) {
        self.acts.push(act);
    }
    fn set(&mut self, n: usize, value: u32) {
        self.file.r[n] = value;
        self.act(Act::Reg(n, value));
    }
    /// The low byte or word of a register, or all of it.
    fn set_part(&mut self, n: usize, size: u32, value: u32) {
        let old = self.file.r[n];
        self.set(n, old - cut(old, size) + cut(value, size));
    }
    fn set_sr(&mut self, value: u16) {
        self.file.set_sr(value);
        self.act(Act::Sr(value));
    }
    /// The flags the mask names; the others stay.
    fn flags(&mut self, value: u16, mask: u16) {
        self.set_sr(self.file.sr & !mask | value & mask);
    }
    fn x(&self) -> bool {
        self.file.sr & X != 0
    }
    /// The first extension word is in the queue already, the others are still in memory.
    fn extension(&mut self) -> u32 {
        let at = self.next;
        self.next = at.wrapping_add(2);
        u32::from(if at == self.pc.wrapping_add(2) {
            self.irc
        } else {
            self.world.peek_word(at)
        })
    }
    fn long_extension(&mut self) -> u32 {
        self.extension() << 16 | self.extension()
    }
    fn peek(&self, at: u32, size: u32) -> u32 {
        (0..size).fold(0, |value, n| {
            value << 8 | u32::from(self.world.peek(at.wrapping_add(n)))
        })
    }
    /// A long is two words, the high one first.
    fn read(&mut self, at: u32, size: u32, program: bool) -> u32 {
        for n in 0..size.div_ceil(2) {
            self.act(Act::Read(at.wrapping_add(2 * n), size.min(2), program));
        }
        self.peek(at, size)
    }
    fn write(&mut self, at: u32, size: u32, value: u32) {
        if size == 4 {
            self.act(Act::Write(at, 2, value >> 16));
            self.act(Act::Write(at.wrapping_add(2), 2, value & 0xFFFF));
        } else {
            self.act(Act::Write(at, size, cut(value, size)));
        }
    }
    /// A result goes back low word first.
    fn write_back(&mut self, at: u32, size: u32, value: u32) {
        self.write(at, size, value);
        if size == 4 {
            let n = self.acts.len();
            self.acts.swap(n - 2, n - 1);
        }
    }
    fn push_long(&mut self, value: u32) {
        let at = self.file.r[SP].wrapping_sub(4);
        self.set(SP, at);
        self.write(at, 4, value);
    }
    /// The last prefetch, before which the stacked PC catches up.
    fn close(&mut self) {
        self.act(Act::Mark);
        self.act(Act::Word);
    }
    fn close_and_idle(&mut self, clocks: u32) {
        self.close();
        self.act(Act::Idle(clocks));
    }
    fn go(&mut self, target: u32) {
        self.act(Act::Go(target));
        self.act(Act::Word);
        self.act(Act::Word);
    }

    // ----- operands

    /// What (An)+ and -(An) move by: a byte moves the stack pointer by two.
    fn step_of(n: usize, size: u32) -> u32 {
        if n == SP && size == 1 {
            2
        } else {
            size
        }
    }
    fn indexed(&mut self, base: u32) -> u32 {
        let word = self.extension();
        let index = self.file.r[word as usize >> 12];
        let index = if word & 0x800 != 0 {
            index
        } else {
            extend(index, 2)
        };
        base.wrapping_add(index).wrapping_add(extend(word, 1))
    }
    /// The address of a control mode, with the clocks and prefetches of Table 8-1.
    fn address(&mut self, field: u16) -> u32 {
        let an = self.file.r[8 + usize::from(field & 7)];
        let here = self.next;
        let mode = mode_of(field);
        match mode {
            AT => an,
            D16 | PC16 | SHORT => {
                let word = extend(self.extension(), 2);
                if mode == SHORT {
                    self.act(Act::Mark);
                }
                self.act(Act::Word);
                match mode {
                    D16 => an.wrapping_add(word),
                    PC16 => here.wrapping_add(word),
                    _ => word,
                }
            }
            INDEX | PC_INDEX => {
                self.act(Act::Idle(2));
                self.act(Act::Word);
                self.indexed(if mode == INDEX { an } else { here })
            }
            LONG => {
                self.act(Act::Word);
                self.act(Act::Mark);
                self.act(Act::Word);
                self.long_extension()
            }
            _ => unreachable!("{mode} is no control mode"),
        }
    }
    /// An operand read: where it is, and its value.
    fn operand(&mut self, field: u16, size: u32) -> (Place, u32) {
        let n = usize::from(field & 7) + 8;
        let mode = mode_of(field);
        match mode {
            DN | AN => {
                let n = usize::from(field & 15);
                (Place::Register(n), cut(self.file.r[n], size))
            }
            IMMEDIATE => {
                let value = if size == 4 {
                    self.act(Act::Word);
                    self.long_extension()
                } else {
                    self.extension()
                };
                self.act(Act::Mark);
                self.act(Act::Word);
                (Place::Queue, cut(value, size))
            }
            UP => {
                let at = self.file.r[n];
                let after = at.wrapping_add(Self::step_of(n, size));
                if size < 4 {
                    self.set(n, after); // a long moves An between its words
                }
                let value = self.read(at, size, false);
                if size == 4 {
                    self.set(n, after);
                }
                (Place::Memory(at), value)
            }
            DOWN => {
                let at = self.file.r[n].wrapping_sub(Self::step_of(n, size));
                self.act(Act::Idle(2));
                if size < 4 {
                    self.act(Act::Mark);
                }
                self.set(n, at);
                (Place::Memory(at), self.read(at, size, false))
            }
            _ => {
                let at = self.address(field);
                (Place::Memory(at), self.read(at, size, mode >= PC16))
            }
        }
    }
    /// The closing prefetch with the result: into the register, a long's with idle clocks more,
    /// or to memory after it.
    fn close_with(&mut self, place: Place, size: u32, value: u32, idle: u32) {
        self.close();
        match place {
            Place::Register(n) => {
                self.set_part(n, size, value);
                if size == 4 {
                    self.act(Act::Idle(idle));
                }
            }
            Place::Memory(at) => self.write_back(at, size, value),
            Place::Queue => unreachable!(),
        }
    }

    // ----- exceptions

    /// UM 6.2.5 and Figure 6-5; `idle` clocks before the first push.
    fn exception(&mut self, group_1: bool, vector: u32, pc: u32, idle: u32, saved: u16) {
        self.act(Act::Exception(group_1));
        self.set_sr((self.file.sr | S) & !T);
        self.act(Act::Idle(idle));
        self.frame(pc, saved, None);
        self.act(Act::Vector(Some(vector)));
        self.enter();
    }
    /// PC low, SR, PC high; an interrupt has its acknowledge cycle after the first.
    fn frame(&mut self, pc: u32, saved: u16, acknowledge: Option<u8>) {
        let sp = self.file.r[SP].wrapping_sub(6);
        self.set(SP, sp);
        self.write(sp.wrapping_add(4), 2, pc);
        if let Some(level) = acknowledge {
            self.act(Act::Acknowledge(level));
        }
        self.write(sp, 2, u32::from(saved));
        self.write(sp.wrapping_add(2), 2, pc >> 16);
    }
    fn enter(&mut self) {
        self.act(Act::Word);
        self.act(Act::Idle(2));
        self.act(Act::Word);
    }

    // ----- the instructions

    fn size(&self) -> u32 {
        1 << (self.word >> 6 & 3)
    }
    fn high(&self) -> usize {
        usize::from(self.word >> 9 & 7)
    }
    fn combine(&mut self, op: Op, a: u32, b: u32, size: u32) -> u32 {
        let logic = |value: u32| (value, nz(value, size));
        let ((result, flags), mask) = match op {
            Op::Add | Op::Addi | Op::Addq => (reckon(false, a, b, false, size), 31),
            Op::Sub | Op::Subi | Op::Subq => (reckon(true, a, b, false, size), 31),
            Op::Cmp | Op::Cmpi | Op::Cmpa | Op::Cmpm => (reckon(true, a, b, false, size), 15),
            Op::And | Op::Andi => (logic(a & b), 15),
            Op::Or | Op::Ori => (logic(a | b), 15),
            Op::Eor | Op::Eori => (logic(a ^ b), 15),
            _ => unreachable!(),
        };
        self.flags(flags, mask);
        result
    }

    fn instruction(&mut self, op: Op) {
        let (word, field) = (self.word, self.word & 63);
        let (low, high) = (usize::from(word & 7), self.high());
        let user = !self.file.supervisor();
        match op {
            Op::Illegal | Op::LineA | Op::LineF => {
                let vector = [(Op::Illegal, 4), (Op::LineA, 10), (Op::LineF, 11)];
                let vector = vector.iter().find(|row| row.0 == op).unwrap().1;
                self.exception(true, vector, self.pc, 4, self.file.sr);
            }
            _ if user && PRIVILEGED.contains(&op) => {
                self.exception(true, 8, self.pc, 4, self.file.sr);
            }
            Op::Add | Op::Sub | Op::And | Op::Or | Op::Eor | Op::Cmp => {
                let size = self.size();
                let to_ea = op == Op::Eor || (word & 0x100 != 0 && op != Op::Cmp);
                let (place, value) = self.operand(field, size);
                let mine = self.file.r[high];
                if to_ea {
                    let result = self.combine(op, value, mine, size);
                    self.close_with(place, size, result, 4);
                    return;
                }
                let result = self.combine(op, mine, value, size);
                let short = op == Op::Cmp || matches!(place, Place::Memory(_));
                self.close();
                if op != Op::Cmp {
                    self.set_part(high, size, result);
                }
                self.act(Act::Idle(if size < 4 {
                    0
                } else if short {
                    2
                } else {
                    4
                }));
            }
            Op::Addi | Op::Subi | Op::Cmpi | Op::Andi | Op::Ori | Op::Eori => {
                let size = self.size();
                let (_, value) = self.operand(0x3C, size);
                let (place, old) = self.operand(field, size);
                let result = self.combine(op, old, value, size);
                if op != Op::Cmpi {
                    // ANDI.L to Dn too: 16 clocks, not the 14 of Table 8-5 (docs/timing.md, "Where
                    // the core leaves a row", which has the 10 of BTST Dn,#n as well).
                    self.close_with(place, size, result, 4);
                } else if size == 4 && place == Place::Register(low) {
                    self.close_and_idle(2);
                } else {
                    self.close();
                }
            }
            Op::Addq | Op::Subq => {
                let amount = if high == 0 { 8 } else { high as u32 };
                if mode_of(field) == AN {
                    let old = self.file.r[8 + low];
                    let (new, _) = reckon(op == Op::Subq, old, amount, false, 4);
                    self.close();
                    self.set(8 + low, new);
                    self.act(Act::Idle(4));
                    return;
                }
                let (place, old) = self.operand(field, self.size());
                let result = self.combine(op, old, amount, self.size());
                self.close_with(place, self.size(), result, 4);
            }
            Op::Adda | Op::Suba | Op::Cmpa => {
                let size = if word & 0x100 != 0 { 4 } else { 2 };
                let (place, value) = self.operand(field, size);
                let (mine, value) = (self.file.r[8 + high], extend(value, size));
                if op == Op::Cmpa {
                    self.combine(op, mine, value, 4);
                    self.close_and_idle(2);
                    return;
                }
                self.close();
                self.set(8 + high, reckon(op == Op::Suba, mine, value, false, 4).0);
                let short = size == 4 && matches!(place, Place::Memory(_));
                self.act(Act::Idle(if short { 2 } else { 4 }));
            }
            Op::Addx | Op::Subx | Op::Abcd | Op::Sbcd => self.extended(op),
            Op::Cmpm => {
                let size = self.size();
                self.act(Act::Mark);
                let (y, x) = (8 + low, 8 + high);
                let at = self.file.r[y];
                if size > 1 {
                    self.set(y, at.wrapping_add(2)); // Ay goes a word at a time
                }
                let source = self.read(at, size, false);
                self.set(y, at.wrapping_add(Self::step_of(y, size)));
                let at = self.file.r[x];
                let value = self.read(at, size, false); // and Ax after its operand
                self.set(x, at.wrapping_add(Self::step_of(x, size)));
                self.combine(op, value, source, size);
                self.close();
                let reads = self.count(|act| matches!(act, Act::Read(..)));
                self.sample_at(reads / 2, |act| matches!(act, Act::Read(..)));
            }
            Op::Neg | Op::Negx | Op::Not | Op::Clr | Op::Nbcd => {
                let size = if op == Op::Nbcd { 1 } else { self.size() };
                let (place, old) = self.operand(field, size);
                let zero_stays = !Z | self.file.sr;
                let (result, flags, mask) = match op {
                    Op::Not => (!old, nz(!old, size), 15),
                    Op::Clr => (0, Z, 15),
                    _ => {
                        let x = op != Op::Neg && self.x();
                        let (result, flags) = if op == Op::Nbcd {
                            decimal(true, 0, old, x)
                        } else {
                            reckon(true, 0, old, x, size)
                        };
                        let kept = if op == Op::Neg { !0 } else { zero_stays };
                        (result, flags & kept, 31)
                    }
                };
                self.flags(flags, mask);
                self.close_with(place, size, result, 2);
                if op == Op::Nbcd && mode_of(field) == DN {
                    self.act(Act::Idle(2));
                }
            }
            Op::Tst => {
                let (_, value) = self.operand(field, self.size());
                self.flags(nz(value, self.size()), 15);
                self.close();
            }
            Op::Tas => {
                let (place, value) = self.operand(field, 1);
                self.flags(nz(value, 1), 15);
                match place {
                    Place::Memory(at) => {
                        self.act(Act::Idle(2));
                        self.act(Act::TasWrite(at, value | 0x80));
                    }
                    _ => self.set_part(low, 1, value | 0x80),
                }
                self.close();
            }
            Op::Mulu | Op::Muls => {
                let (_, value) = self.operand(field, 2);
                let mine = self.file.r[high];
                let (product, n) = if op == Op::Mulu {
                    (cut(mine, 2) * value, value.count_ones())
                } else {
                    let row = value << 1; // a 0 beside bit 0; each place where two bits differ
                    let edges = (row ^ row >> 1) & 0xFFFF;
                    (
                        (signed(mine, 2) * signed(value, 2)) as u32,
                        edges.count_ones(),
                    )
                };
                self.close();
                self.set(high, product);
                self.flags(nz(product, 4), 15);
                self.act(Act::Idle(34 + 2 * n));
            }
            Op::Divu | Op::Divs => self.divide(op == Op::Divs),
            Op::Chk => {
                let (_, bound) = self.operand(field, 2);
                let (bound, value) = (signed(bound, 2), signed(self.file.r[high], 2));
                self.flags(nz(value as u32, 2), 15);
                if value > bound {
                    self.exception(false, 6, self.next, 8, self.file.sr);
                } else if value < 0 {
                    // found second; the difference is taken in 16 bits
                    let idle = if signed((bound - value) as u32, 2) < 0 {
                        8
                    } else {
                        10
                    };
                    self.exception(false, 6, self.next, idle, self.file.sr);
                } else {
                    self.act(Act::Idle(6));
                    self.close();
                }
            }
            Op::Btst | Op::Bchg | Op::Bclr | Op::Bset => {
                let number = if word & 0x100 != 0 {
                    self.file.r[high]
                } else {
                    self.operand(0x3C, 2).1
                };
                let register = mode_of(field) == DN;
                let (place, value) = self.operand(field, if register { 4 } else { 1 });
                let bit = 1 << (number % if register { 32 } else { 8 });
                self.flags(if value & bit == 0 { Z } else { 0 }, Z);
                let result = match op {
                    Op::Bchg => value ^ bit,
                    Op::Bclr => value & !bit,
                    Op::Bset => value | bit,
                    _ => value,
                };
                self.close();
                match place {
                    Place::Memory(at) if op != Op::Btst => self.write(at, 1, result),
                    Place::Memory(_) => {}
                    Place::Queue => self.act(Act::Idle(2)),
                    Place::Register(n) => {
                        self.set(n, result);
                        let far = u32::from(bit > 0x8000);
                        self.act(Act::Idle(match op {
                            Op::Btst => 2,
                            Op::Bclr => 4 + 2 * far,
                            _ => 2 + 2 * far,
                        }));
                    }
                }
            }
            Op::Shift => {
                let size = self.size();
                let count = match (word & 0x20 != 0, high) {
                    (true, n) => self.file.r[n] % 64,
                    (false, 0) => 8,
                    (false, n) => n as u32,
                };
                let old = self.file.r[low];
                let left = word & 0x100 != 0;
                let (result, flags) = shift(word >> 3 & 3, left, old, count, size, self.x());
                self.flags(flags, 31);
                self.close();
                self.set_part(low, size, result);
                self.act(Act::Idle(2 * count + if size == 4 { 4 } else { 2 }));
            }
            Op::ShiftMemory => {
                let (place, old) = self.operand(field, 2);
                let left = word & 0x100 != 0;
                let (result, flags) = shift(word >> 9 & 3, left, old, 1, 2, self.x());
                self.flags(flags, 31);
                self.close_with(place, 2, result, 0);
            }
            Op::Move => self.moving(),
            Op::Movea => {
                let size = if word >> 12 == 3 { 2 } else { 4 };
                let (_, value) = self.operand(field, size);
                self.close();
                self.set(8 + high, extend(value, size));
            }
            Op::Moveq => {
                let value = extend(u32::from(word), 1);
                self.flags(nz(value, 4), 15);
                self.close();
                self.set(high, value);
            }
            Op::Movem => self.moving_many(),
            Op::Movep => {
                let size = if word & 0x40 != 0 { 4 } else { 2 };
                let at = self.address(0x28 | word & 7);
                let places = (0..size).map(|n| at.wrapping_add(2 * n));
                if word & 0x80 != 0 {
                    for (n, at) in places.enumerate() {
                        let byte = self.file.r[high] >> (8 * (size - 1 - n as u32));
                        self.write(at, 1, byte);
                    }
                    self.close();
                } else {
                    let value = places.fold(0, |value, at| value << 8 | self.read(at, 1, false));
                    self.set_part(high, size, value);
                    self.close();
                    self.sample_at(size as usize - 1, |act| matches!(act, Act::Read(..)));
                }
            }
            Op::Lea | Op::Pea => {
                let at = self.address(field);
                let mode = mode_of(field);
                let late = if matches!(mode, INDEX | PC_INDEX) {
                    2
                } else {
                    0
                };
                if op == Op::Pea && matches!(mode, SHORT | LONG) {
                    self.push_long(at);
                    self.close();
                    return;
                }
                self.act(Act::Idle(late));
                self.close();
                if op == Op::Lea {
                    self.set(8 + high, at);
                    return;
                }
                self.push_long(at);
                if late > 0 {
                    self.sample_at(1, |act| *act == Act::Idle(2));
                }
            }
            Op::Exg => {
                let (x, y) = match word >> 3 & 31 {
                    8 => (high, low),
                    9 => (8 + high, 8 + low),
                    _ => (high, 8 + low),
                };
                let (a, b) = (self.file.r[x], self.file.r[y]);
                self.set(x, b);
                self.set(y, a);
                self.close_and_idle(2);
            }
            Op::Swap => {
                let value = self.file.r[low].rotate_left(16);
                self.set(low, value);
                self.flags(nz(value, 4), 15);
                self.close();
            }
            Op::Ext => {
                let size = if word & 0x40 != 0 { 4 } else { 2 };
                let value = extend(self.file.r[low], size / 2);
                self.set_part(low, size, value);
                self.flags(nz(value, size), 15);
                self.close();
            }
            Op::Link => {
                let old = self.file.r[8 + low];
                let by = extend(self.extension(), 2);
                self.act(Act::Word);
                let at = self.file.r[SP].wrapping_sub(4);
                self.write(at, 4, old); // LINK A7 pushes A7 as it was
                self.set(8 + low, at);
                self.set(SP, at.wrapping_add(by));
                self.close();
                self.sample_at(0, |act| matches!(act, Act::Write(..)));
            }
            Op::Unlk => {
                self.act(Act::Mark);
                let at = self.file.r[8 + low];
                let old = self.read(at, 4, false);
                self.set(SP, at.wrapping_add(4));
                self.set(8 + low, old);
                self.close();
                self.sample_at(1, |act| matches!(act, Act::Read(..)));
            }
            Op::MoveUsp => {
                if word & 8 != 0 {
                    self.set(8 + low, self.file.other);
                } else {
                    // the other stack pointer is A7 of the mode this is not
                    let (sr, value) = (self.file.sr, self.file.r[8 + low]);
                    self.set_sr(sr & !S);
                    self.set(SP, value);
                    self.set_sr(sr);
                }
                self.close();
            }
            Op::MoveFromSr => {
                let (place, _) = self.operand(field, 2);
                self.close_with(place, 2, u32::from(self.file.sr), 0);
                if mode_of(field) == DN {
                    self.act(Act::Idle(2));
                }
            }
            Op::MoveToCcr | Op::MoveToSr => {
                let (_, value) = self.operand(field, 2);
                self.act(Act::Idle(4));
                self.status(value as u16, op == Op::MoveToSr);
            }
            Op::AndiCcr | Op::OriCcr | Op::EoriCcr | Op::AndiSr | Op::OriSr | Op::EoriSr => {
                let (value, sr) = (self.operand(0x3C, 2).1 as u16, self.file.sr);
                self.act(Act::Idle(8));
                match op {
                    Op::AndiCcr => self.status(sr & value, false),
                    Op::OriCcr => self.status(sr | value, false),
                    Op::EoriCcr => self.status(sr ^ value, false),
                    Op::AndiSr => self.status(sr & value, true),
                    Op::OriSr => self.status(sr | value, true),
                    _ => self.status(sr ^ value, true),
                }
            }
            Op::Bra | Op::Bsr | Op::Bcc => {
                let here = self.next;
                let long = word & 0xFF == 0;
                let by = if long {
                    extend(self.extension(), 2)
                } else {
                    extend(u32::from(word), 1)
                };
                if op == Op::Bcc && !holds(word >> 8 & 15, self.file.sr) {
                    self.act(Act::Idle(4));
                    if long {
                        self.act(Act::Word);
                    }
                    self.close();
                    return;
                }
                let target = here.wrapping_add(by);
                self.act(Act::Idle(2));
                if op == Op::Bsr {
                    self.push_long(self.next);
                    self.act(Act::MarkAt(target));
                }
                self.go(target);
            }
            Op::Dbcc => {
                let here = self.next;
                let target = here.wrapping_add(extend(self.extension(), 2));
                if holds(word >> 8 & 15, self.file.sr) {
                    self.act(Act::Idle(4));
                    self.act(Act::Word);
                    self.close();
                    return;
                }
                let count = cut(self.file.r[low].wrapping_sub(1), 2);
                self.act(Act::Idle(2));
                self.act(Act::Mark);
                self.act(Act::Go(target)); // read even when the count has run out
                self.act(Act::Word);
                self.set_part(low, 2, count);
                if count == 0xFFFF {
                    self.go(self.next);
                } else {
                    self.act(Act::Word);
                }
            }
            Op::Scc => {
                let true_ = holds(word >> 8 & 15, self.file.sr);
                let (place, _) = self.operand(field, 1);
                self.close_with(place, 1, if true_ { 0xFF } else { 0 }, 0);
                if true_ && mode_of(field) == DN {
                    self.act(Act::Idle(2));
                }
            }
            Op::Jmp | Op::Jsr => {
                // Table 8-10: no prefetch for a word the jump throws away
                let mode = mode_of(field);
                let target = self.address(field);
                self.acts.clear();
                match mode {
                    AT => {}
                    LONG => self.act(Act::Word),
                    INDEX | PC_INDEX => self.act(Act::Idle(6)),
                    _ => self.act(Act::Idle(2)),
                }
                if op == Op::Jsr && mode != AT {
                    self.act(Act::Mark);
                }
                self.act(Act::Go(target));
                self.act(Act::Word);
                if op == Op::Jsr {
                    self.push_long(self.next);
                }
                self.act(Act::Word);
            }
            Op::Rts | Op::Rtr | Op::Rte => {
                let mut at = self.file.r[SP];
                let mut status = 0;
                if op != Op::Rts {
                    status = self.read(at, 2, false) as u16;
                    at = at.wrapping_add(2);
                }
                let target = self.read(at, 4, false);
                self.set(SP, at.wrapping_add(4));
                match op {
                    Op::Rtr => self.flags(status, 31),
                    Op::Rte => self.set_sr(status),
                    _ => {}
                }
                self.go(target);
            }
            Op::Trap => {
                self.exception(false, 32 + u32::from(word & 15), self.next, 4, self.file.sr);
            }
            Op::Trapv if self.file.sr & V == 0 => self.close(),
            Op::Trapv => {
                // the prefetch comes first, and in supervisor mode already (34(5/3))
                let saved = self.file.sr;
                self.set_sr((saved | S) & !T);
                self.close();
                self.exception(false, 7, self.next, 0, saved);
            }
            Op::Reset => {
                self.act(Act::Idle(2));
                self.act(Act::Sample);
                self.act(Act::Pulse);
                self.act(Act::Idle(126));
                self.close();
            }
            Op::Nop => self.close(),
            Op::Stop => {
                let value = self.extension() as u16;
                self.set_sr(value);
                self.act(Act::Idle(4));
                self.act(Act::Stop);
            }
        }
    }

    /// SR or CCR written, and the queue read again.
    fn status(&mut self, value: u16, whole: bool) {
        self.flags(value, if whole { !0 } else { 31 });
        self.go(self.next);
    }

    /// The sample at the act of this sort that has so many of them before it.
    fn sample_at(&mut self, nth: usize, sort: fn(&Act) -> bool) {
        let mut places = (0..self.acts.len()).filter(|n| sort(&self.acts[*n]));
        let place = places.nth(nth).unwrap();
        self.acts.insert(place, Act::Sample);
    }
    fn count(&self, sort: fn(&Act) -> bool) -> usize {
        self.acts.iter().filter(|act| sort(act)).count()
    }

    /// ADDX, SUBX, ABCD, SBCD: Z is only ever cleared.
    fn extended(&mut self, op: Op) {
        let bcd = matches!(op, Op::Abcd | Op::Sbcd);
        let minus = matches!(op, Op::Subx | Op::Sbcd);
        let size = if bcd { 1 } else { self.size() };
        let (y, x) = (usize::from(self.word & 7), self.high());
        let combine = |plan: &mut Self, a: u32, b: u32| {
            let (result, flags) = if bcd {
                decimal(minus, a, b, plan.x())
            } else {
                reckon(minus, a, b, plan.x(), size)
            };
            plan.flags(flags & (!Z | plan.file.sr), 31);
            result
        };
        if self.word & 8 == 0 {
            let result = combine(self, self.file.r[x], self.file.r[y]);
            self.close();
            self.set_part(x, size, result);
            self.act(Act::Idle(if bcd {
                2
            } else if size == 4 {
                4
            } else {
                0
            }));
            return;
        }
        self.act(Act::Idle(2));
        self.act(Act::Mark);
        let mut values = [0; 2];
        let mut at = 0;
        for (value, n) in values.iter_mut().zip([8 + y, 8 + x]) {
            at = self.file.r[n].wrapping_sub(Self::step_of(n, size));
            if size == 4 {
                // the low word first, and An moves after it
                *value = self.read(at.wrapping_add(2), 2, false);
                self.read(at, 2, false);
                self.set(n, at);
                *value = self.peek(at, 4);
            } else {
                self.set(n, at);
                *value = self.read(at, size, false);
            }
        }
        let result = combine(self, values[1], values[0]);
        if size == 4 {
            self.act(Act::Write(at.wrapping_add(2), 2, result & 0xFFFF));
            self.close();
            self.act(Act::Write(at, 2, result >> 16));
            self.sample_at(0, |act| matches!(act, Act::Write(..)));
        } else {
            self.close();
            self.write(at, size, result);
            self.sample_at(1, |act| matches!(act, Act::Read(..)));
        }
    }

    fn divide(&mut self, with_signs: bool) {
        let (_, value) = self.operand(self.word & 63, 2);
        let (n, mine) = (self.high(), self.file.r[self.high()]);
        if value == 0 {
            // undocumented-behavior.md, "Flags after DIVU overflow" and "DIVS": the referee's runs
            let flags = if with_signs {
                Z
            } else {
                nz(mine, 4) & N | if mine >> 16 == 0 { Z } else { 0 }
            };
            self.flags(flags, 15);
            self.exception(false, 5, self.next, 8, self.file.sr);
            return;
        }
        let (a, b, range) = if with_signs {
            (signed(mine, 4), signed(value, 2), -0x8000..0x8000)
        } else {
            (i64::from(mine), i64::from(value), 0..0x10000)
        };
        self.act(Act::Idle(division_clocks(a, b, with_signs) - 4));
        self.close();
        if range.contains(&(a / b)) {
            self.set(n, cut((a % b) as u32, 2) << 16 | cut((a / b) as u32, 2));
            self.flags(nz((a / b) as u32, 2), 15);
        } else {
            self.flags(N | V, 15);
        }
    }

    fn moving(&mut self) {
        let size = [0, 1, 4, 2][usize::from(self.word >> 12)];
        let (from, value) = self.operand(self.word & 63, size);
        let from_memory = matches!(from, Place::Memory(_));
        let field = self.word >> 3 & 0x38 | self.word >> 9 & 7;
        let (n, to) = (usize::from(field & 7) + 8, mode_of(field));
        let flags = nz(value, size);
        // The ALU is 16 bits wide: a long's flags come from its low word, then its high word, and
        // its first write can fall before, between or after the two.
        let early = match (size == 4, from_memory, to) {
            (true, false, AT | UP) => self.file.sr,
            (true, false, D16 | INDEX) => {
                let keep = if value >> 16 == 0 { !N } else { !(N | Z) };
                self.file.sr & keep | flags & N
            }
            (true, true, AT | UP | LONG) => nz(value, 2),
            _ => flags,
        };
        if to == DN {
            self.flags(flags, 15);
            self.close();
            self.set_part(n - 8, size, value);
            return;
        }
        let an = self.file.r[n];
        let writes = |plan: &mut Self, at: u32| {
            plan.flags(early, 15);
            plan.write(at, size, value);
            plan.flags(flags, 15);
        };
        match to {
            AT | UP => {
                self.act(Act::Mark);
                writes(self, an);
                if to == UP {
                    self.set(n, an.wrapping_add(Self::step_of(n, size)));
                }
                self.close();
            }
            DOWN => {
                // no clocks for the decrement, and the prefetch before the write
                let at = an.wrapping_sub(Self::step_of(n, size));
                self.flags(flags, 15);
                self.close();
                if size < 4 {
                    self.act(Act::Decode);
                    self.set(n, at);
                }
                self.write_back(at, size, value);
                self.set(n, at);
            }
            LONG if from_memory => {
                self.act(Act::Mark);
                self.act(Act::Word);
                let at = self.long_extension();
                writes(self, at);
                self.act(Act::Word);
                self.close();
            }
            _ => {
                if to != LONG {
                    self.act(Act::Mark);
                }
                let at = self.address(field);
                writes(self, at);
                self.close();
            }
        }
        if to == UP || (size == 4 && !from_memory && matches!(to, AT | D16 | INDEX)) {
            let last = if size == 4 { 1 } else { 0 };
            self.sample_at(last, |act| matches!(act, Act::Write(..)));
        }
    }

    fn moving_many(&mut self) {
        let (size, field) = (if self.word & 0x40 != 0 { 4 } else { 2 }, self.word & 63);
        let (n, mode) = (usize::from(field & 7) + 8, mode_of(field));
        let list = self.extension();
        self.act(Act::Word);
        let mut at = match mode {
            UP | DOWN => self.file.r[n],
            _ => self.address(field),
        };
        self.act(Act::Mark);
        let old = self.file.r;
        if mode == DOWN {
            for bit in (0..16).filter(|bit| list >> bit & 1 == 1) {
                at = at.wrapping_sub(size); // bit 0 is A7
                self.write_back(at, size, cut(old[15 - bit], size));
            }
            self.set(n, at);
            self.close();
            return;
        }
        let named = (0..16).filter(|bit| list >> bit & 1 == 1);
        if self.word & 0x400 == 0 {
            for bit in named {
                self.write(at, size, cut(old[bit], size));
                at = at.wrapping_add(size);
            }
            self.close();
            return;
        }
        for bit in named {
            let value = self.read(at, size, mode >= PC16);
            self.set(bit, extend(value, size));
            at = at.wrapping_add(size);
        }
        self.read(at, 2, mode >= PC16); // one word more than the list
        if mode == UP {
            self.set(n, at); // whatever the list loaded into it
        }
        self.close();
        if mode == UP {
            self.sample_at(0, |act| matches!(act, Act::Read(..)));
        }
    }
}

// --------------------------------------------------------------------------------------- the model

/// An access that did not come to its end.
#[derive(Clone, Copy, Debug)]
struct Cut {
    bus_error: bool,
    at: u32,
    write: bool,
    code: u8,
}

/// What the crate did in the step the model is about to make: only for what the pages leave open.
struct Hint {
    log: Vec<Seen>,
    state: CpuState,
}

/// What the last step was, for the tests to count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Did {
    Idle,
    Run(Op),
    Refuse,
    Trace,
    Interrupt,
    OddAddress,
    BusError,
    Halt,
}

struct Model {
    world: World,
    file: File,
    pc: u32,
    ir: u16,
    irc: u16,
    ipl: u8,
    edge: bool,
    trace: bool,
    stopped: bool,
    halted: bool,
    clock: u64,
    phase: u32,
    // of the step being made
    t: u32,
    sample: Option<u32>,
    fetch: u32,
    mark: u32,
    decoder: u16,
    ir_at_start: u16,
    did: Did,
    in_exception: Option<bool>,
    vector: u32,
}

impl Model {
    fn new(world: World) -> Model {
        Model {
            world,
            file: File {
                r: [0; 16],
                other: 0,
                sr: 0x2700,
            },
            pc: 0u32.wrapping_sub(4),
            ir: 0,
            irc: 0,
            ipl: 0,
            edge: false,
            trace: false,
            stopped: false,
            halted: false,
            clock: 0,
            phase: 0,
            t: 0,
            sample: None,
            fetch: 0,
            mark: 0,
            decoder: 0,
            ir_at_start: 0,
            did: Did::Idle,
            in_exception: None,
            vector: 0,
        }
    }
    fn state(&self) -> CpuState {
        let (usp, ssp) = self.file.stacks();
        CpuState {
            d: std::array::from_fn(|n| self.file.r[n]),
            a: std::array::from_fn(|n| self.file.r[8 + n]),
            usp,
            ssp,
            sr: self.file.sr,
            pc: self.pc,
            ir: self.ir,
            irc: self.irc,
            ipl: self.ipl,
            nmi_edge: self.edge,
            trace_pending: self.trace,
            stopped: self.stopped,
            halted: self.halted,
            clock: self.clock,
        }
    }
    fn restore(&mut self, state: &CpuState) {
        self.file.r[..8].copy_from_slice(&state.d);
        self.file.r[8..SP].copy_from_slice(&state.a);
        self.file.sr = state.sr;
        let stacks = (state.usp, state.ssp);
        let user = state.sr & S == 0;
        (self.file.r[SP], self.file.other) = if user { stacks } else { (stacks.1, stacks.0) };
        (self.pc, self.ir, self.irc) = (state.pc, state.ir, state.irc);
        (self.ipl, self.edge, self.trace) = (state.ipl, state.nmi_edge, state.trace_pending);
        (self.stopped, self.halted, self.clock) = (state.stopped, state.halted, state.clock);
    }
    fn set_ipl(&mut self, level: u8) {
        self.edge |= level == 7 && self.ipl < 7;
        self.ipl = level;
    }

    // ----- the bus

    fn cycle(&self, program: bool) -> Cycle {
        Cycle {
            fc: self.file.code(program),
            step_clocks: self.t,
            irc: self.irc,
        }
    }
    fn cut(&self, bus_error: bool, at: u32, write: bool, program: bool) -> Cut {
        let code = self.file.code(program);
        Cut {
            bus_error,
            at,
            write,
            code,
        }
    }
    fn read(&mut self, at: u32, size: u32, program: bool) -> Result<u16, Cut> {
        if size == 2 && at % 2 == 1 {
            return Err(self.cut(false, at, false, program));
        }
        self.t += 4;
        let (cycle, on_the_bus) = (self.cycle(program), at & 0xFF_FFFF);
        let value = if size == 2 {
            self.world.read_word(on_the_bus, cycle)
        } else {
            self.world.read_byte(on_the_bus, cycle).map(u16::from)
        };
        value.map_err(|BusError| self.cut(true, at, false, program))
    }
    fn write(&mut self, at: u32, size: u32, value: u32) -> Result<(), Cut> {
        if size == 2 && at % 2 == 1 {
            return Err(self.cut(false, at, true, false));
        }
        self.t += 4;
        let (cycle, on_the_bus) = (self.cycle(false), at & 0xFF_FFFF);
        let done = if size == 2 {
            self.world.write_word(on_the_bus, value as u16, cycle)
        } else {
            self.world.write_byte(on_the_bus, value as u8, cycle)
        };
        done.map_err(|BusError| self.cut(true, at, true, false))
    }

    // ----- playing a plan

    fn play(&mut self, acts: &[Act]) -> Result<(), Cut> {
        let own_sample = acts.contains(&Act::Sample);
        for act in acts {
            match *act {
                Act::Idle(clocks) => self.t += clocks,
                Act::Word => {
                    if !own_sample {
                        self.sample = Some(self.t); // the last one of them is the closing prefetch
                    }
                    let value = self.read(self.fetch, 2, true)?;
                    (self.ir, self.irc) = (self.irc, value);
                    self.fetch = self.fetch.wrapping_add(2);
                }
                Act::Go(target) => self.fetch = target,
                Act::Read(at, size, program) => {
                    self.read(at, size, program)?;
                }
                Act::Write(at, size, value) => self.write(at, size, value)?,
                Act::TasWrite(at, value) => {
                    self.t += 4;
                    let done = self
                        .world
                        .tas_write(at & 0xFF_FFFF, value as u8, self.cycle(false));
                    done.map_err(|BusError| self.cut(true, at, true, false))?;
                }
                Act::Reg(n, value) => self.file.r[n] = value,
                Act::Sr(value) => self.file.set_sr(value),
                Act::Mark => self.mark = self.fetch,
                Act::MarkAt(target) => self.mark = target,
                Act::Decode => self.decoder = self.ir,
                Act::Exception(group_1) => self.in_exception = Some(group_1),
                Act::Acknowledge(level) => self.acknowledge(level),
                Act::Vector(number) => {
                    let at = 4 * number.unwrap_or(self.vector);
                    let high = self.read(at, 2, false)?;
                    let low = self.read(at + 2, 2, false)?;
                    self.fetch = u32::from(high) << 16 | u32::from(low);
                }
                Act::Pulse => self.world.reset_devices(),
                Act::Stop => self.stopped = true,
                Act::Sample => self.sample = Some(self.t),
            }
        }
        Ok(())
    }

    /// Eight clocks after a vector number or BERR; after VPA, the wait for the E clock besides:
    /// to its next period of ten, one more period when that is 3 clocks away or less, and one
    /// clock (interrupt-lifecycle.md and timing.md: 5 to 14 clocks more).
    fn acknowledge(&mut self, level: u8) {
        let cycle = Cycle {
            fc: 7,
            ..self.cycle(false)
        };
        let answer = self.world.acknowledge(level, cycle);
        self.clock += self.world.acknowledge_clock_credit();
        self.vector = match answer {
            AUTOVECTOR => 24 + u32::from(level),
            SPURIOUS => 24,
            number => u8::try_from(number).map_or(15, u32::from),
        };
        if answer == AUTOVECTOR {
            let now = self.clock + u64::from(self.t);
            self.phase = (now % 10) as u32;
            self.t += (4..).find(|wait| (now + wait) % 10 == 0).unwrap() as u32 + 1;
        }
        self.t += 8;
    }

    fn plan(&self) -> Plan<'_> {
        Plan {
            world: &self.world,
            word: self.ir,
            irc: self.irc,
            pc: self.pc,
            next: self.pc.wrapping_add(2),
            file: self.file,
            acts: Vec::new(),
        }
    }

    /// One boundary to the next: interrupt-lifecycle.md; a trace first, then an interrupt.
    fn step(&mut self, hint: &Hint) -> u32 {
        (self.t, self.sample) = (0, None);
        self.did = Did::Idle;
        if self.halted {
            self.t = 4;
            self.clock += 4;
            return 4;
        }
        self.fetch = self.pc.wrapping_add(4);
        self.mark = self.pc.wrapping_add(2);
        (self.decoder, self.ir_at_start) = (self.ir, self.ir);
        self.in_exception = None;
        let resume = if self.stopped { self.fetch } else { self.pc };
        let mask = (self.file.sr >> 8 & 7) as u8;
        let sr = self.file.sr;
        let mut traced = false;
        let mut plan = self.plan();
        let did;
        if self.trace {
            did = Did::Trace;
            plan.exception(true, 9, resume, 4, sr);
        } else if self.ipl > mask || (self.ipl == 7 && self.edge) {
            did = Did::Interrupt;
            plan.act(Act::Exception(true));
            plan.set_sr((sr | S) & !T & !0x700 | u16::from(self.ipl) << 8);
            plan.act(Act::Idle(6));
            plan.frame(resume, sr, Some(self.ipl));
            plan.act(Act::Vector(None));
            plan.enter();
        } else if self.stopped {
            self.t = 4;
            self.clock += 4;
            return 4;
        } else {
            let op = decode(self.ir);
            plan.instruction(op);
            let refused = matches!(op, Op::Illegal | Op::LineA | Op::LineF)
                || (sr & S == 0 && PRIVILEGED.contains(&op));
            traced = sr & T != 0 && !refused;
            did = if refused { Did::Refuse } else { Did::Run(op) };
        }
        let acts = plan.acts;
        self.did = did;
        self.stopped = false; // before the entry, so that one that faults does not sleep on
        self.edge &= self.trace || self.ipl != 7;
        self.trace = false;
        let before = self.file;
        match self.play(&acts) {
            Ok(()) => self.trace = traced,
            Err(cut) => self.fault(cut, before, &acts, hint),
        }
        self.pc = self.fetch.wrapping_sub(4); // after STOP still its own address
        self.clock += u64::from(self.t);
        self.t
    }

    /// The group 0 entry (Figure 6-7). What the pages leave open is taken from the crate:
    /// after a bus error the frame's PC, IR and I/N, and how far the registers and flags had come
    /// (claims.md, "Outside the contract"; but a register holds what it held, or something the
    /// instruction gives it); of a fault inside another exception the frame's PC and IR; of a
    /// double bus fault everything but the halt itself.
    fn fault(&mut self, cut: Cut, before: File, acts: &[Act], hint: &Hint) {
        if !cut.bus_error {
            self.world
                .address_error(cut.at & 0xFF_FFFF, cut.write, cut.code);
            self.t += 4; // the aborted cycle, as long as any
        }
        self.did = if cut.bus_error {
            Did::BusError
        } else {
            Did::OddAddress
        };
        self.t += 8;
        if let (true, Some(Seen::Write(_, _, _, cycle))) =
            (cut.bus_error, hint.log.get(self.world.log.len()))
        {
            // Table 8-14 has one number, 50, for both; of the 8 more an address error takes the
            // pages speak, of a bus error's they do not. The crate's are 4 more still.
            let clocks = cycle.step_clocks - 4;
            assert!(
                clocks == self.t || clocks == self.t + 4,
                "{clocks} for {}",
                self.t
            );
            self.t = clocks;
        }
        let exception = self.in_exception;
        let open = cut.bus_error || exception.is_some();
        let on_the_way =
            cut.bus_error || (decode(self.ir_at_start) == Op::Link && exception.is_none());
        if on_the_way {
            self.adopt(before, acts, hint);
        }
        let taken = |n: usize| match hint.log.get(n) {
            Some(Seen::Write(_, _, value, _)) => *value,
            _ => 0,
        };
        let first = self.world.log.len();
        let mut words = [
            (12, self.mark as u16),
            (8, self.file.sr),
            (10, (self.mark >> 16) as u16),
            (6, self.decoder),
            (4, cut.at as u16),
            (
                0,
                self.decoder & 0xFFE0 | u16::from(cut.code) | if cut.write { 0 } else { 16 },
            ),
            (2, (cut.at >> 16) as u16),
        ];
        if exception == Some(true) {
            words[5].1 |= 8;
        }
        if open {
            for n in [0, 2, 3] {
                words[n].1 = taken(first + n);
            }
            let not_said = if cut.bus_error { 0xFFE8 } else { 0xFFE0 };
            words[5].1 = words[5].1 & !not_said | taken(first + 5) & not_said;
        }
        let mut entry = vec![Act::Sr((self.file.sr | S) & !T)];
        let mut then = self.file;
        then.set_sr((self.file.sr | S) & !T);
        let sp = then.r[SP].wrapping_sub(14);
        entry.push(Act::Reg(SP, sp));
        for (offset, value) in words {
            entry.push(Act::Write(sp.wrapping_add(offset), 2, u32::from(value)));
        }
        let number = if cut.bus_error { 2 } else { 3 };
        entry.extend([
            Act::Vector(Some(number)),
            Act::Word,
            Act::Idle(2),
            Act::Word,
        ]);
        if let Err(again) = self.play(&entry) {
            // whether the host is told of the second address error is not said either
            let told = Seen::Odd(again.at & 0xFF_FFFF, again.write, again.code);
            if !again.bus_error
                && hint.log.last() == Some(&told)
                && hint.log.len() > self.world.log.len()
            {
                self.world.log.push(told);
            }
            self.halt(hint);
        }
    }

    /// UM 5.4.4. Where the registers and the clock stand then, no page says.
    fn halt(&mut self, hint: &Hint) {
        let clock = self.clock;
        self.restore(&hint.state);
        self.halted = true;
        self.did = Did::Halt;
        self.sample = None;
        self.t = (self.clock - clock) as u32;
        self.clock = clock;
        self.fetch = self.pc.wrapping_add(4);
    }

    /// The registers and flags as far as the crate had come with them.
    fn adopt(&mut self, before: File, acts: &[Act], hint: &Hint) {
        let after = &hint.state;
        let mut can_be: Vec<Vec<u32>> = before.r.iter().map(|value| vec![*value]).collect();
        let (user, supervisor) = before.stacks();
        can_be[SP] = vec![user, supervisor];
        for act in acts {
            if let Act::Reg(n, value) = act {
                can_be[*n].push(*value);
            }
        }
        for values in &mut can_be[8..] {
            // an address register can also have come a word on its way
            for value in values.clone() {
                values.extend([value.wrapping_add(2), value.wrapping_sub(2)]);
            }
        }
        if after.halted {
            // only the frame it began to write tells, or that it could not
            let sp = match hint.log.get(self.world.log.len()) {
                Some(Seen::Write(at, ..)) => {
                    let first = |sp: &&u32| sp.wrapping_sub(2) & 0xFF_FFFF == *at;
                    Some(can_be[SP].iter().find(first).expect("a frame from nowhere"))
                }
                _ => can_be[SP].iter().find(|sp| *sp & 1 == 1),
            };
            let sr = self.file.sr;
            self.file.set_sr(sr | S);
            self.file.r[SP] = *sp.expect("a halt without a cause");
            self.file.set_sr(sr);
            if let Some(Seen::Write(_, _, sr, _)) = hint.log.get(self.world.log.len() + 1) {
                self.file.sr = self.file.sr & 0xFF00 | sr & 31;
            }
            return;
        }
        let supervisor = self.file.supervisor();
        let ssp = after.ssp.wrapping_add(14);
        let stacks = if supervisor {
            (ssp, after.usp)
        } else {
            (after.usp, ssp)
        };
        for (n, value) in after
            .d
            .iter()
            .chain(&after.a)
            .chain([&stacks.0])
            .enumerate()
        {
            assert!(
                can_be[n].contains(value),
                "register {n} is {value:08X}: from where?"
            );
            self.file.r[n] = *value;
        }
        assert!(
            can_be[SP].contains(&stacks.1),
            "the other A7 is {:08X}",
            stacks.1
        );
        self.file.other = stacks.1;
        self.file.sr = self.file.sr & 0xFF00 | after.sr & 31;
    }

    /// UM 6.3.1; 14 clocks before the first vector is read.
    fn reset(&mut self, hint: &Hint) -> u32 {
        (self.trace, self.stopped, self.halted, self.edge) = (false, false, false, false);
        self.file.set_sr((self.file.sr | 0x2700) & !T);
        (self.t, self.sample) = (14, None);
        let sequence = (|| {
            let mut words = [0; 4];
            for (word, at) in words.iter_mut().zip([0, 2, 4, 6]) {
                *word = u32::from(self.read(at, 2, true)?);
            }
            self.file.r[SP] = words[0] << 16 | words[1];
            self.fetch = words[2] << 16 | words[3];
            self.play(&[Act::Word, Act::Idle(2), Act::Word])
        })();
        if let Err(cut) = sequence {
            if !cut.bus_error {
                self.world
                    .address_error(cut.at & 0xFF_FFFF, false, cut.code);
            }
            self.halt(hint);
        }
        self.pc = self.fetch.wrapping_sub(4);
        self.clock += u64::from(self.t);
        self.t
    }
}
