// SPDX-License-Identifier: MIT
//! The crate and the model of `main.rs` side by side: every first word, long random programs, host
//! calls and bus errors at any place.

use super::*;
use m68000_rust::StartError;

/// splitmix64
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    fn pick<U: Copy>(&mut self, from: &[U]) -> U {
        from[self.below(from.len())]
    }
    /// A number, every other one at an edge.
    fn number(&mut self) -> u32 {
        const EDGES: [u32; 32] = [
            0,
            1,
            2,
            7,
            8,
            9,
            0x1F,
            0x3F,
            0x40,
            0x7F,
            0x80,
            0x99,
            0xFF,
            0x100,
            0x7FFE,
            0x7FFF,
            0x8000,
            0x8001,
            0xFFFE,
            0xFFFF,
            0x1_0000,
            0x7FFF_0000,
            0x7FFF_FFFF,
            0x8000_0000,
            0x8000_0001,
            0xFFFF_0000,
            0xFFFF_7FFF,
            0xFFFF_8000,
            0xFFFF_FF00,
            0xFFFF_FF80,
            0xFFFF_FFFE,
            0xFFFF_FFFF,
        ];
        let value = self.next() as u32;
        if self.one_in(2) {
            self.pick(&EDGES)
        } else {
            value
        }
    }
    /// An address, one in twelve odd.
    fn place(&mut self) -> u32 {
        const ENDS: [u32; 10] = [
            0,
            2,
            0x3FE,
            0x7FFE,
            0xFFFE,
            0xFF_FFFE,
            0x100_0000,
            0x7FFF_FFFE,
            0x8000_0000,
            0xFFFF_FFFE,
        ];
        let value = if self.one_in(4) {
            self.pick(&ENDS)
        } else {
            self.next() as u32 & !1
        };
        value | u32::from(self.one_in(12))
    }
    fn status(&mut self) -> u16 {
        self.next() as u16 & 0x271F | if self.one_in(4) { T } else { 0 }
    }
}

struct Pair {
    cpu: M68000<World>,
    model: Model,
}

impl Pair {
    fn new(world: World) -> Pair {
        Pair {
            cpu: M68000::new(world.clone()),
            model: Model::new(world),
        }
    }
    fn begin(&mut self, fail: &[usize]) {
        self.cpu.bus.begin(fail);
        self.model.world.begin(fail);
    }
    fn hint(&self) -> Hint {
        Hint {
            log: self.cpu.bus.log.clone(),
            state: self.cpu.capture_state(),
        }
    }
    /// One step of both; the accesses of these numbers end in a bus error.
    fn step(&mut self, fail: &[usize]) {
        let before = self.model.state();
        self.begin(fail);
        let clocks = self.cpu.step();
        let hint = self.hint();
        let expected = self.model.step(&hint);
        self.compare(&before, clocks, expected);
    }
    fn reset(&mut self, fail: &[usize]) {
        let before = self.model.state();
        self.begin(fail);
        let clocks = self.cpu.reset();
        let hint = self.hint();
        let expected = self.model.reset(&hint);
        self.compare(&before, clocks, expected);
    }
    fn compare(&self, before: &CpuState, clocks: u32, expected: u32) {
        let (model, cpu) = (&self.model, &self.cpu);
        let what = || {
            let op = decode(before.ir);
            format!(
                "{op:?} {:04X} {:04X} from {before:X?}",
                before.ir, before.irc
            )
        };
        assert_eq!(cpu.bus.log, model.world.log, "accesses: {}", what());
        assert_eq!(cpu.capture_state(), model.state(), "state: {}", what());
        assert_eq!(clocks, expected, "clocks: {}", what());
        assert_eq!(cpu.step_clocks(), expected);
        assert_eq!(cpu.ipl_sample_clock(), model.sample, "sample: {}", what());
        assert_eq!(cpu.last_acknowledge_phase, model.phase);
        assert_eq!(cpu.program_counter(), model.pc);
        assert_eq!((cpu.usp(), cpu.ssp()), model.file.stacks());
    }
    fn restore(&mut self, state: &CpuState) {
        self.cpu.restore_state(state);
        self.model.restore(state);
    }
    fn set_ipl(&mut self, level: u8) {
        self.cpu.set_ipl(level);
        self.model.set_ipl(level);
        assert_eq!(self.cpu.ipl(), level);
    }
    /// The host starts a program itself: two program reads, no clocks (cpu-state.md, layout.md).
    fn set_pc(&mut self, at: u32) {
        self.begin(&[]);
        let state = self.model.state();
        if at & 1 == 1 {
            assert_eq!(self.cpu.set_pc(at), Err(StartError::OddAddress));
            assert_eq!(self.cpu.bus.log, []);
            assert_eq!(self.cpu.capture_state(), state);
            return;
        }
        assert_eq!(self.cpu.set_pc(at), Ok(()));
        let reads = [at, at.wrapping_add(2)].map(|at| at & 0xFF_FFFF);
        let code = self.model.file.code(true);
        assert!(
            matches!(self.cpu.bus.log[..], [Seen::Read(a, 2, x), Seen::Read(b, 2, y)]
            if [a, b] == reads && [x.fc, y.fc] == [code; 2])
        );
        let model = &mut self.model;
        (model.ir, model.irc) = (
            model.world.peek_word(at),
            model.world.peek_word(at.wrapping_add(2)),
        );
        (model.pc, model.stopped) = (at, false);
        assert_eq!(self.cpu.capture_state(), self.model.state());
    }
    /// The same machine with another processor in it, which has the captured state and no past.
    fn move_to_a_new_cpu(&mut self) {
        let mut cpu = M68000::new(self.cpu.bus.clone());
        cpu.restore_state(&self.cpu.capture_state());
        assert_eq!(cpu.capture_state(), self.model.state());
        assert_eq!((cpu.ipl_sample_clock(), cpu.step_clocks()), (None, 0));
        self.cpu = cpu;
        self.model.phase = 0;
    }
    fn poke_word(&mut self, at: u32, value: u16) {
        self.cpu.bus.poke_word(at, value);
        self.model.world.poke_word(at, value);
    }
}

/// Vectors at even addresses but for a few, RAM of noise.
fn world(random: &mut Random) -> World {
    let mut vectors: Vec<u8> = (0..0x400).map(|_| random.next() as u8).collect();
    for n in 0..256 {
        vectors[4 * n + 3] &= 0xFE;
    }
    World {
        vectors,
        ram: (0..0x1_0000).map(|_| random.next() as u8).collect(),
        log: Vec::new(),
        fail: Vec::new(),
        accesses: 0,
        answer: AUTOVECTOR,
        credit: 0,
        drops_tas: false,
    }
}

/// Every first word, by the instruction it is.
fn words_by_op() -> Vec<(Op, Vec<u16>)> {
    let mut map = std::collections::BTreeMap::<Op, Vec<u16>>::new();
    for word in 0..=0xFFFF {
        map.entry(decode(word)).or_default().push(word);
    }
    map.into_iter().collect()
}

fn random_state(random: &mut Random, word: u16) -> CpuState {
    let pc = random.pick(&[0x1000, 0xFF_FFF8, 0xFFFF_FFF6, 0xFFFF_FFFC, 0x7FFF_FFFC, 0]);
    CpuState {
        d: std::array::from_fn(|_| random.number()),
        a: std::array::from_fn(|_| random.place()),
        usp: random.place(),
        ssp: random.place() & !1,
        sr: random.status(),
        pc: if random.one_in(2) {
            random.next() as u32 & !1
        } else {
            pc
        },
        ir: word,
        irc: random.number() as u16 & if random.one_in(4) { !0 } else { !1 },
        clock: random.next() >> 20,
        ..CpuState::default()
    }
}

#[test]
fn every_first_word_with_many_operands() {
    let mut random = Random(68_000);
    let good = world(&mut random);
    // and a world in which every exception but the address error leads to an odd address
    let mut odd = good.clone();
    for n in (0..256).filter(|n| *n != 3) {
        odd.vectors[4 * n + 3] |= 1;
    }
    let mut pairs = [Pair::new(good), Pair::new(odd)];
    for word in 0..=0xFFFF {
        for round in 0..5 {
            let pair = &mut pairs[round / 4];
            let state = random_state(&mut random, word);
            pair.restore(&state);
            for n in 2..5 {
                let value = random.number() as u16 & if random.one_in(4) { !0 } else { !1 };
                pair.poke_word(state.pc.wrapping_add(2 * n), value);
            }
            pair.step(&[]);
        }
    }
}

/// Whatever the host may do between two steps, one thing at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Call {
    Level,
    Register,
    Usp,
    Ssp,
    SetSr,
    SrBits,
    SetPc,
    OddPc,
    Clock,
    NewCpu,
    Reset,
    ResetFails,
    Devices,
}

const CALLS: [Call; 13] = [
    Call::Level,
    Call::Register,
    Call::Usp,
    Call::Ssp,
    Call::SetSr,
    Call::SrBits,
    Call::SetPc,
    Call::OddPc,
    Call::Clock,
    Call::NewCpu,
    Call::Reset,
    Call::ResetFails,
    Call::Devices,
];

fn call(pair: &mut Pair, call: Call, random: &mut Random) {
    let (cpu, model) = (&mut pair.cpu, &mut pair.model);
    match call {
        Call::Level => {
            let level = random.pick(&[0, 0, 1, 2, 3, 4, 5, 6, 7, 7]);
            pair.set_ipl(level);
        }
        Call::Register => {
            let n = random.below(16);
            let value = if n < 8 {
                random.number()
            } else {
                random.place()
            };
            (cpu.r[n], model.file.r[n]) = (value, value);
        }
        Call::Usp | Call::Ssp => {
            let value = random.place();
            let of_user = call == Call::Usp;
            if of_user {
                cpu.set_usp(value);
            } else {
                cpu.set_ssp(value);
            }
            if of_user == model.file.supervisor() {
                model.file.other = value;
            } else {
                model.file.r[SP] = value;
            }
        }
        Call::SetSr => {
            let value = random.next() as u16; // the five bits that are not there too
            cpu.set_sr(value);
            model.file.set_sr(value);
        }
        Call::SrBits => {
            let value = random.status(); // "changes the bits and nothing else"
            (cpu.sr, model.file.sr) = (value, value);
        }
        Call::SetPc => pair.set_pc(random.place() & !1),
        Call::OddPc => pair.set_pc(random.place() | 1),
        Call::Clock => {
            let value = random.next() >> 8;
            (cpu.clock, model.clock) = (value, value);
        }
        Call::NewCpu => pair.move_to_a_new_cpu(),
        Call::Reset => pair.reset(&[]),
        Call::ResetFails => {
            let which = random.below(6);
            pair.reset(&[which]);
            assert!(pair.cpu.halted);
        }
        Call::Devices => {
            let vector = random.below(256) as i32;
            let answer = [
                AUTOVECTOR,
                AUTOVECTOR,
                SPURIOUS,
                vector,
                256,
                -3,
                i32::MAX,
                i32::MIN,
            ];
            let answer = random.pick(&answer);
            let (credit, drops) = (random.pick(&[0, 0, 1, 7, 1000]), random.one_in(2));
            for world in [&mut pair.cpu.bus, &mut pair.model.world] {
                (world.answer, world.credit, world.drops_tas) = (answer, credit, drops);
            }
        }
    }
    assert_eq!(pair.cpu.capture_state(), pair.model.state(), "{call:?}");
}

/// RAM in which every instruction is as frequent as any other, and a few vectors are odd.
fn world_of_programs(random: &mut Random, words: &[(Op, Vec<u16>)]) -> World {
    let mut world = world(random);
    let mut at = 0;
    while at < 0x1_0000 {
        let word = random_word(random, words);
        world.ram[at..at + 2].copy_from_slice(&word.to_be_bytes());
        at += 2 + 2 * random.below(3); // noise between them: extension words, half of them even
    }
    for n in [5, 7, 9, 24 + random.below(8), 64 + random.below(192)] {
        if random.one_in(3) {
            world.vectors[4 * n + 3] |= 1;
        }
    }
    if random.one_in(8) {
        world.vectors[4 * 3 + 3] |= 1; // no address error has a handler: each is a double fault
    }
    world.vectors[3] &= 0xFE;
    world
}

#[test]
fn long_random_programs_with_every_host_call() {
    let words = words_by_op();
    let mut random = Random(20_270_115);
    let mut seen = std::collections::HashMap::<Did, u32>::new();
    let mut in_user_mode = 0;
    let mut taken_from_stop = 0;
    for _ in 0..250 {
        let mut pair = Pair::new(world_of_programs(&mut random, &words));
        pair.reset(&[]);
        for _ in 0..2000 {
            let mut calls = 0;
            while random.one_in(5) && calls < 4 {
                // the rare ones, and those that end what was going on, not so often
                let what = random.pick(&CALLS);
                let rare = !matches!(what, Call::Level | Call::Register | Call::Devices);
                if !rare || random.one_in(3) {
                    call(&mut pair, what, &mut random);
                }
                calls += 1;
            }
            if pair.model.halted && random.one_in(4) {
                pair.reset(&[]);
            }
            if pair.model.stopped && random.one_in(3) {
                call(&mut pair, Call::Level, &mut random);
            }
            if pair.model.file.r[SP] & 1 == 1 && random.one_in(3) {
                call(&mut pair, Call::Ssp, &mut random);
            }
            if random.one_in(25) {
                call(&mut pair, Call::SetSr, &mut random); // into user mode as often as not
                call(&mut pair, Call::SetPc, &mut random);
            }
            let mut fail = Vec::new();
            if random.one_in(50) {
                fail.push(random.below(8));
                if random.one_in(4) {
                    fail.push(fail[0] + 1 + random.below(12));
                }
            }
            let stopped = pair.model.stopped;
            in_user_mode += u32::from(!pair.model.file.supervisor());
            pair.step(&fail);
            *seen.entry(pair.model.did).or_default() += 1;
            taken_from_stop += u32::from(stopped && !pair.model.stopped);
        }
    }
    let count = |did: Did| seen.get(&did).copied().unwrap_or(0);
    for (op, _) in &words {
        if !matches!(op, Op::Illegal | Op::LineA | Op::LineF) {
            assert!(
                count(Did::Run(*op)) >= 200,
                "{op:?} {}",
                count(Did::Run(*op))
            );
        }
    }
    let kinds = [
        Did::Idle,
        Did::Refuse,
        Did::Trace,
        Did::Interrupt,
        Did::OddAddress,
    ];
    for did in kinds.into_iter().chain([Did::BusError, Did::Halt]) {
        assert!(count(did) >= 500, "{did:?} {}", count(did));
    }
    assert!(in_user_mode >= 20_000, "{in_user_mode}");
    assert!(taken_from_stop >= 300, "{taken_from_stop}");
}

/// Every pair of calls, before a step of each sort: of a running, a stopped, a halted CPU, and
/// of one with a trace to take.
#[test]
fn every_host_call_after_every_other() {
    let words = words_by_op();
    let mut random = Random(13 * 13);
    let mut pair = Pair::new(world_of_programs(&mut random, &words));
    for round in 0..4 * 4 {
        for first in CALLS {
            for second in CALLS {
                let word = random_word(&mut random, &words);
                let mut state = random_state(&mut random, word);
                (state.stopped, state.halted) = (round % 4 == 1, round % 4 == 2);
                state.trace_pending = round % 4 == 3 || round == 5;
                state.ipl = random.below(8) as u8;
                state.nmi_edge = state.ipl == 7 && random.one_in(2);
                pair.restore(&state);
                call(&mut pair, first, &mut random);
                call(&mut pair, second, &mut random);
                pair.step(&[]);
                pair.step(&[]);
            }
        }
    }
}

fn random_word(random: &mut Random, words: &[(Op, Vec<u16>)]) -> u16 {
    let (_, words) = &words[random.below(words.len())];
    random.pick(words)
}

/// BERR on the first access, the second, and so on to the last (UM 6.3.9.1, Figure 6-7), of
/// every instruction, a trace, and an interrupt; and a second one inside the first's own entry.
#[test]
fn a_bus_error_on_any_access_of_anything() {
    let mut random = Random(6391);
    let mut pair = Pair::new(world(&mut random));
    let mut faults = 0;
    for (op, words) in words_by_op() {
        for round in 0..40 {
            let word = random.pick(&words);
            let mut state = random_state(&mut random, word);
            if round % 8 == 7 {
                (state.trace_pending, state.stopped) = (op < Op::Clr, round == 7);
                state.ipl = 1 + random.below(7) as u8;
            }
            let ram = pair.model.world.ram.clone();
            for access in 0.. {
                for second in [None, Some(access + 1 + random.below(12))] {
                    pair.cpu.bus.ram.copy_from_slice(&ram);
                    pair.model.world.ram.copy_from_slice(&ram);
                    pair.restore(&state);
                    pair.step(
                        &[Some(access), second]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>(),
                    );
                }
                if pair.cpu.bus.accesses <= access {
                    break;
                }
                faults += 1;
            }
        }
    }
    assert!(faults > 10_000, "{faults}");
}

/// Every pair of bytes, with X and Z both ways: the three decimal instructions, and the byte's
/// sum, difference and comparison.
#[test]
fn every_pair_of_bytes() {
    let mut pair = Pair::new(world(&mut Random(8)));
    for word in [0xC101, 0x8101, 0x4801, 0xD101, 0x9101, 0xB001, 0x4001] {
        for n in 0..0x2_0000u32 {
            let sr =
                0x2700 | if n & 0x1_0000 != 0 { X } else { 0 } | if n % 3 == 0 { Z } else { 0 };
            let mut state = CpuState {
                sr,
                pc: 0x1000,
                ir: word,
                ..CpuState::default()
            };
            state.d[0] = 0xA5A5_A500 | n & 0xFF;
            state.d[1] = 0x5A5A_5A00 | n >> 8 & 0xFF;
            pair.restore(&state);
            pair.step(&[]);
        }
    }
}

/// Every count of every shift, and the division whose clocks depend on every bit.
#[test]
fn every_count_and_many_divisions() {
    let mut random = Random(64);
    let mut pair = Pair::new(world(&mut random));
    for kind in 0..24u16 {
        // DR SS 1 TT: by D1, of D2
        let word = 0xE222 | (kind & 1) << 8 | (kind >> 1 & 3) << 3 | (kind / 8) << 6;
        for count in 0..64 * 8 {
            let mut state = random_state(&mut random, word);
            state.d[1] = (random.next() as u32 & !63) | (count % 64);
            pair.restore(&state);
            pair.step(&[]);
        }
    }
    for n in 0..60_000 {
        let mut state = random_state(&mut random, if n % 2 == 0 { 0x80C1 } else { 0x81C1 });
        let wide = random.below(32);
        state.d[0] = (random.next() as u32 >> wide) ^ if random.one_in(2) { 0 } else { !0 };
        pair.restore(&state);
        pair.step(&[]);
    }
}

/// UM 6.3.1: of all a CPU has been through, a reset leaves the registers, X N Z V C, the level on
/// the pins and the clock count; and a CPU that begins with those does the same from there.
#[test]
fn a_used_cpu_after_reset_and_a_new_one() {
    let words = words_by_op();
    let mut random = Random(631);
    for round in 0..200 {
        let mut used = Pair::new(world_of_programs(&mut random, &words));
        used.reset(&[]);
        for _ in 0..random.below(60) {
            let what = random.pick(&CALLS);
            call(&mut used, what, &mut random);
            used.step(&[]);
        }
        if round % 4 == 0 {
            let mut state = used.model.state();
            (state.halted, state.stopped, state.trace_pending) = (true, true, true);
            (state.ipl, state.nmi_edge) = (7, true);
            used.restore(&state);
        }
        let (now, bus) = (used.cpu.capture_state(), used.cpu.bus.clone());
        let mut new = M68000::new(bus);
        new.r[..8].copy_from_slice(&now.d);
        new.r[8..SP].copy_from_slice(&now.a);
        new.set_usp(now.usp);
        new.sr |= now.sr & 31;
        new.set_ipl(now.ipl);
        new.clock = now.clock;
        used.begin(&[]);
        new.bus.begin(&[]);
        assert_eq!(used.cpu.reset(), 40);
        assert_eq!(new.reset(), 40);
        for _ in 0..20 {
            assert_eq!(used.cpu.capture_state(), new.capture_state());
            assert_eq!(used.cpu.ipl_sample_clock(), new.ipl_sample_clock());
            assert_eq!(used.cpu.step(), new.step());
            // before its first access a new CPU's queue is empty, a used one's is not
            let of = |bus: &World| {
                bus.log
                    .iter()
                    .map(|seen| match *seen {
                        Seen::Read(at, size, cycle) => {
                            Seen::Read(at, size, Cycle { irc: 0, ..cycle })
                        }
                        seen => seen,
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(of(&used.cpu.bus), of(&new.bus));
        }
    }
}

/// A host with the four accesses and nothing else.
struct Plain(Vec<u8>, Vec<(u32, u8)>);

impl Bus for Plain {
    fn read_byte(&mut self, at: u32, _: Cycle) -> Result<u8, BusError> {
        Ok(self.0[at as usize])
    }
    fn read_word(&mut self, at: u32, _: Cycle) -> Result<u16, BusError> {
        Ok(u16::from_be_bytes([
            self.0[at as usize],
            self.0[at as usize + 1],
        ]))
    }
    fn write_byte(&mut self, at: u32, value: u8, _: Cycle) -> Result<(), BusError> {
        self.1.push((at, value));
        self.0[at as usize] = value;
        Ok(())
    }
    fn write_word(&mut self, at: u32, value: u16, _: Cycle) -> Result<(), BusError> {
        self.0[at as usize..][..2].copy_from_slice(&value.to_be_bytes());
        Ok(())
    }
}

/// docs/layout.md: autovectors, TAS as an ordinary write, no credit, two notices without effect.
#[test]
fn what_a_host_need_not_say() {
    let mut memory = vec![0; 0x3000];
    memory[4 * 26 + 2] = 0x20; // level 2's handler at $2000
    memory[4 * 3 + 2] = 0x28; // the address error's at $2800
    memory[0x1000..0x1006].copy_from_slice(&[0x4A, 0xD0, 0x4E, 0x70, 0x30, 0x11]);
    let mut cpu = M68000::new(Plain(memory, Vec::new()));
    let zero = CpuState {
        pc: 0u32.wrapping_sub(4),
        ..CpuState::default()
    };
    let CpuState {
        d,
        a,
        usp,
        ssp,
        sr,
        pc,
        ..
    } = zero;
    assert_eq!(
        (d, a, usp, ssp, sr, pc),
        ([0; 8], [0; 7], 0, 0, 0x2700, 0xFFFF_FFFC)
    );
    assert_eq!(cpu.capture_state(), zero);
    assert_eq!((cpu.ipl_sample_clock(), cpu.step_clocks()), (None, 0));
    assert_eq!(cpu.last_acknowledge_phase, 0);
    assert_eq!(cpu.set_pc(0x1000), Ok(()));
    (cpu.r[8], cpu.r[9]) = (0x1801, 0x1803);
    cpu.set_ssp(0x3000);
    assert_eq!(cpu.step(), 14); // TAS (A0)
    assert_eq!(cpu.bus.1, [(0x1801, 0x80)]);
    assert_eq!(cpu.step(), 132); // RESET
    assert_eq!(cpu.step(), 58); // MOVE.W (A1),D0
    assert_eq!((cpu.program_counter(), cpu.clock), (0x2800, 204));
    cpu.set_ipl(2);
    cpu.set_sr(0x2000);
    // the acknowledge starts at clock 214: 6 to the E clock's next period, and one
    assert_eq!(cpu.step(), 44 + 7);
    assert_eq!((cpu.program_counter(), cpu.clock), (0x2000, 255));
    assert_eq!((cpu.sr, cpu.last_acknowledge_phase), (0x2200, 4));
}

/// docs/cpu-state.md: which states there are, and which A7 is active.
#[test]
fn the_limits_of_a_state() {
    let with = |change: &dyn Fn(&mut CpuState)| {
        let mut state = CpuState {
            usp: 1,
            ssp: 2,
            ..CpuState::default()
        };
        change(&mut state);
        state
    };
    for bit in 0..16 {
        let state = with(&|state| state.sr = 1 << bit);
        assert_eq!(
            state.validate().is_ok(),
            0xA71F >> bit & 1 == 1,
            "SR bit {bit}"
        );
        assert_eq!(state.a7(), if bit == 13 { 2 } else { 1 });
    }
    for level in 0..=255 {
        assert_eq!(
            with(&|state| state.ipl = level).validate().is_ok(),
            level <= 7
        );
    }
    for pc in [0, 2, 0xFFFF_FFFE] {
        assert!(with(&|state| state.pc = pc).validate().is_ok());
        assert!(with(&|state| state.pc = pc + 1).validate().is_err());
    }
}

#[test]
#[should_panic(expected = "IPL level must be 0-7")]
fn there_is_no_level_eight() {
    M68000::new(world(&mut Random(8))).set_ipl(8);
}

/// interrupt-lifecycle.md, "Interrupts", 4: a vector number, VPA, BERR, or none of them.
#[test]
fn every_answer_to_an_acknowledge() {
    let mut pair = Pair::new(world(&mut Random(255)));
    let named = [(AUTOVECTOR, 29), (SPURIOUS, 24)];
    let numbers = (0..=255).map(|n| (n, n as u32));
    let others = [256, 1000, -3, i32::MAX, i32::MIN].map(|n| (n, 15));
    for (answer, vector) in named.into_iter().chain(numbers).chain(others) {
        for world in [&mut pair.cpu.bus, &mut pair.model.world] {
            world.answer = answer;
        }
        pair.restore(&CpuState {
            ssp: 0x8000,
            sr: 0x2000,
            ipl: 5,
            ..CpuState::default()
        });
        pair.step(&[]);
        let read = |seen: &&Seen| matches!(seen, Seen::Read(..));
        let first = pair.cpu.bus.log.iter().find(read);
        assert!(
            matches!(first, Some(Seen::Read(at, 2, _)) if *at == 4 * vector),
            "{answer}: {first:?}"
        );
    }
}

/// STOP with T set and an odd trace vector: the address error's handler runs, not the STOP on.
#[test]
fn a_stop_whose_trace_faults() {
    let mut pair = Pair::new(world(&mut Random(9)));
    for world in [&mut pair.cpu.bus, &mut pair.model.world] {
        world.vectors[36..40].copy_from_slice(&[0, 0, 0x30, 1]);
        world.vectors[12..16].copy_from_slice(&[0, 0, 0x20, 0]);
    }
    for (at, word) in [(0x1000, 0x4E72), (0x1002, 0x2000), (0x2000, 0x7001)] {
        pair.poke_word(at, word);
    }
    pair.restore(&CpuState {
        ssp: 0x8000,
        sr: 0xA000,
        ..CpuState::default()
    });
    pair.set_pc(0x1000);
    pair.step(&[]);
    assert!(pair.cpu.stopped);
    pair.step(&[]);
    assert_eq!(pair.cpu.program_counter(), 0x2000);
    assert!(!pair.cpu.stopped);
    pair.step(&[]);
    assert_eq!(pair.cpu.r[0], 1);
}

/// Of a bus error's frame the PC is judged only here: undocumented-behavior.md, "Settled while
/// building the core", has the referee's runs for the two forms with byte operands. The PC has
/// caught up with the fetch address, at ABCD and SBCD -(An) before their reads, at an immediate
/// bit operation before its number's place in the queue is filled.
#[test]
fn the_pc_of_a_byte_operands_bus_error() {
    let mut pair = Pair::new(world(&mut Random(2514)));
    let forms: [(u16, &[usize]); 4] = [
        (0xC109, &[0, 1]), // ABCD -(A1),-(A0)
        (0x8109, &[0, 1]), // SBCD -(A1),-(A0)
        (0x0810, &[1]),    // BTST #n,(A0)
        (0x08D0, &[1]),    // BSET #n,(A0)
    ];
    for (word, reads) in forms {
        for read in reads {
            pair.restore(&CpuState {
                a: [0x6000; 7],
                ssp: 0x8000,
                pc: 0x12_1000,
                ir: word,
                ..CpuState::default()
            });
            pair.step(&[*read]);
            assert_eq!(pair.model.did, Did::BusError);
            let frame = &pair.cpu.bus;
            assert_eq!(
                [0x7FFC, 0x7FFE].map(|at| frame.peek_word(at)),
                [0x12, 0x1004]
            );
        }
    }
}

/// The crate has the map of first words twice, as a function and as the table `step()` uses; and
/// the model reads the words that are no instruction out of their fields.
#[test]
fn both_maps_of_the_first_words() {
    use m68000_rust::dispatch::{decode as rule, names, Op as Name};
    for word in 0..=0xFFFF {
        let name = rule(word);
        assert_eq!(name, names()[usize::from(word)], "{word:04X}");
        let kind = match name {
            Name::illegal => Some(Op::Illegal),
            Name::line_a => Some(Op::LineA),
            Name::line_f => Some(Op::LineF),
            _ => None,
        };
        let none = [Op::Illegal, Op::LineA, Op::LineF];
        let read = Some(decode(word)).filter(|op| none.contains(op));
        assert_eq!(kind, read, "{word:04X}");
    }
}
