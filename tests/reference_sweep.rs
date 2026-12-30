// SPDX-License-Identifier: MIT
//! Every first word in six settings, three steps each, against the reference's own record.
//!
//! `scripts/reference_sweep.py` runs m68000-python (never this crate) and says what the
//! settings are and what is written down; `tests/data/sweep.tsv` holds the CRC-32 of its text
//! for each 256 first words and setting. This is the same text made with this crate. The
//! settings go where rungs 2 and 6 do not: bus errors, odd exception vectors, boundary
//! operands, interrupts and STOP in any state.
//!
//! A sum says that something differs, not what. To see it, for block 4E in setting 3:
//!
//! ```text
//! SWEEP_LINES=4E,3 cargo test --release --test reference_sweep -- --nocapture > ours
//! python3 scripts/reference_sweep.py --lines 4E 3 > theirs
//! ```

use std::collections::HashMap;
use std::fmt::Write as _;

use m68000_rust::{Bus, BusError, CpuState, Cycle, M68000};

const SETTINGS: u32 = 6;
const LONGS: [u32; 16] = [
    0,
    1,
    0x7F,
    0x80,
    0xFF,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x10000,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
    0xFFFF_0000,
    0x1234_0000,
    0xFFFF_8000,
    0xFFFF_FF80,
];
const WORDS: [u16; 8] = [0, 1, 0x7FFF, 0x8000, 0xFFFF, 0xFF, 0x80, 0x7F80];
const ANSWERS: [i32; 8] = [-1, -1, -1, -2, 0x40, 0xFF, 300, -1];

fn mix(value: u32) -> u32 {
    let value = value.wrapping_mul(0x9E37_79B1);
    let value = (value ^ (value >> 15)).wrapping_mul(0x85EB_CA6B);
    value ^ (value >> 13)
}

struct Numbers(u32);

impl Numbers {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        mix(self.0)
    }
}

/// Memory made up from the address, with what was written on top; it logs everything.
struct Host {
    setting: u32,
    written: HashMap<u32, u16>,
    log: String,
    answer: i32,
    credit: u64,
}

impl Host {
    fn word(&self, address: u32) -> u16 {
        if let Some(value) = self.written.get(&address) {
            return *value;
        }
        let value = mix(address ^ 0x5A_5A5A);
        if address < 0x400 {
            let odd = self.setting == 5 && value & 0x3_0000 == 0;
            return value as u16 & if odd { 0xFFFF } else { 0xFFFE };
        }
        match self.setting {
            1 => value as u16,
            2 => WORDS[(value >> 16) as usize & 7],
            _ => value as u16 & 0xFFFE,
        }
    }

    fn check(&mut self, kind: &str, address: u32, c: Cycle) -> Result<(), BusError> {
        if matches!(self.setting, 3 | 5) && mix((address >> 1) ^ 0x3C_3C3C) & 0x1F == 0 {
            let (fc, clocks, irc) = (c.fc, c.step_clocks, c.irc);
            writeln!(self.log, "{kind}! {address:x} {fc} {clocks} {irc:x}").unwrap();
            return Err(BusError);
        }
        Ok(())
    }

    fn note(&mut self, kind: &str, address: u32, value: u16, c: Cycle) {
        let (fc, clocks, irc) = (c.fc, c.step_clocks, c.irc);
        writeln!(
            self.log,
            "{kind} {address:x} {value:x} {fc} {clocks} {irc:x}"
        )
        .unwrap();
    }
}

impl Bus for Host {
    fn read_byte(&mut self, address: u32, cycle: Cycle) -> Result<u8, BusError> {
        self.check("rb", address, cycle)?;
        let value = self.word(address & !1).to_be_bytes()[address as usize & 1];
        self.note("rb", address, value.into(), cycle);
        Ok(value)
    }
    fn read_word(&mut self, address: u32, cycle: Cycle) -> Result<u16, BusError> {
        self.check("rw", address, cycle)?;
        let value = self.word(address);
        self.note("rw", address, value, cycle);
        Ok(value)
    }
    fn write_byte(&mut self, address: u32, value: u8, cycle: Cycle) -> Result<(), BusError> {
        self.check("wb", address, cycle)?;
        self.note("wb", address, value.into(), cycle);
        let mut bytes = self.word(address & !1).to_be_bytes();
        bytes[address as usize & 1] = value;
        self.written.insert(address & !1, u16::from_be_bytes(bytes));
        Ok(())
    }
    fn write_word(&mut self, address: u32, value: u16, cycle: Cycle) -> Result<(), BusError> {
        self.check("ww", address, cycle)?;
        self.note("ww", address, value, cycle);
        self.written.insert(address, value);
        Ok(())
    }
    fn tas_write(&mut self, address: u32, value: u8, cycle: Cycle) -> Result<(), BusError> {
        if self.setting != 4 {
            return self.write_byte(address, value, cycle);
        }
        self.note("tas", address, value.into(), cycle);
        Ok(())
    }
    fn address_error(&mut self, address: u32, write: bool, fc: u8) {
        writeln!(self.log, "ae {address:x} {} {fc}", u8::from(write)).unwrap();
    }
    fn reset_devices(&mut self) {
        self.log.push_str("reset\n");
    }
    fn acknowledge(&mut self, level: u8, cycle: Cycle) -> i32 {
        let (fc, clocks, irc) = (cycle.fc, cycle.step_clocks, cycle.irc);
        assert_eq!(fc, 7, "an acknowledge is a CPU space cycle (UM Table 3-2)");
        writeln!(self.log, "ack {level} {clocks} {irc:x}").unwrap();
        self.answer
    }
    fn acknowledge_clock_credit(&mut self) -> u64 {
        self.credit
    }
}

/// The state (opcode, setting) names; the host's answers are set on the way.
fn state(opcode: u16, setting: u32, host: &mut Host) -> CpuState {
    let mut numbers = Numbers(mix(u32::from(opcode) * 8 + setting + 1));
    let mut long = |even: bool| {
        let value = numbers.next();
        let value = if setting == 2 {
            LONGS[(value >> 8) as usize & 15]
        } else {
            value
        };
        value & if even && setting != 1 { !1 } else { !0 }
    };
    let d = std::array::from_fn(|_| long(false));
    let a = std::array::from_fn(|_| long(true));
    let (usp, ssp) = (numbers.next() & !1, numbers.next() & !1);
    let sr = numbers.next() as u16 & 0xA71F;
    let sr = match setting {
        0 | 2 => sr & 0x071F | 0x2000,
        1 => sr & 0x871F,
        3 => sr & 0x271F,
        _ => sr,
    };
    let irc = numbers.next();
    let irc = match setting {
        1 => irc as u16,
        2 => WORDS[(irc >> 16) as usize & 7],
        _ => irc as u16 & 0xFFFE,
    };
    let flags = numbers.next();
    let lifecycle = setting == 4;
    host.written.clear();
    host.answer = ANSWERS[(flags >> 16) as usize & 7];
    host.credit = u64::from(flags >> 20 & 7);
    CpuState {
        d,
        a,
        usp,
        ssp,
        sr,
        pc: numbers.next() & !1,
        ir: opcode,
        irc,
        ipl: if lifecycle { flags as u8 & 7 } else { 0 },
        nmi_edge: lifecycle && flags >> 3 & 1 == 1,
        trace_pending: lifecycle && flags >> 4 & 7 == 0,
        stopped: lifecycle && flags >> 7 & 7 == 0,
        halted: false,
        clock: u64::from(numbers.next() >> 4),
    }
}

/// The text of 256 first words in one setting, on a CPU of its own.
fn cell(block: u16, setting: u32) -> String {
    let mut cpu = M68000::new(Host {
        setting,
        written: HashMap::new(),
        log: String::new(),
        answer: -1,
        credit: 0,
    });
    for opcode in (block << 8)..=(block << 8 | 0xFF) {
        writeln!(cpu.bus.log, "{opcode:04x} {setting}").unwrap();
        let start = state(opcode, setting, &mut cpu.bus);
        cpu.restore_state(&start);
        for _ in 0..3 {
            let clocks = cpu.step();
            let sample = cpu.ipl_sample_clock().map_or("-".into(), |s| s.to_string());
            let (total, pc) = (cpu.step_clocks(), cpu.program_counter());
            writeln!(cpu.bus.log, "= {clocks} {total} {sample} {pc:x}").unwrap();
        }
        let s = cpu.capture_state();
        for value in s.d.iter().chain(&s.a) {
            write!(cpu.bus.log, "{value:x} ").unwrap();
        }
        let bits: String = [s.nmi_edge, s.trace_pending, s.stopped, s.halted]
            .map(|bit| if bit { '1' } else { '0' })
            .iter()
            .collect();
        writeln!(
            cpu.bus.log,
            "{:x} {:x} {:x} {:x} {:x} {:x} {} {bits} {} {}",
            s.usp, s.ssp, s.sr, s.pc, s.ir, s.irc, s.ipl, s.clock, cpu.last_acknowledge_phase
        )
        .unwrap();
    }
    cpu.bus.log
}

fn crc32(text: &str) -> u32 {
    let mut sum = flate2::Crc::new();
    sum.update(text.as_bytes());
    sum.sum()
}

#[test]
fn every_first_word_does_what_the_reference_does() {
    if let Ok(asked) = std::env::var("SWEEP_LINES") {
        let (block, setting) = asked.split_once(',').expect("SWEEP_LINES=BLOCK,SETTING");
        let block = u16::from_str_radix(block, 16).unwrap();
        print!("{}", cell(block, setting.parse().unwrap()));
        return;
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sweep.tsv");
    let text = std::fs::read_to_string(path).unwrap();
    let rows: Vec<&str> = text.lines().skip(2).collect();
    assert_eq!(rows.len(), 256);
    let mut different = Vec::new();
    for (block, row) in (0u16..).zip(rows) {
        let fields: Vec<&str> = row.split('\t').collect();
        assert_eq!(fields.len(), 1 + SETTINGS as usize, "{row}");
        assert_eq!(fields[0], format!("{block:02x}"));
        for (setting, expected) in (0..SETTINGS).zip(&fields[1..]) {
            if format!("{:08x}", crc32(&cell(block, setting))) != *expected {
                different.push(format!("{block:02X},{setting}"));
            }
        }
    }
    assert!(
        different.is_empty(),
        "{} of {} (block, setting) cells differ from the reference; the first: {}. \
         The head of this file says how to see the lines.",
        different.len(),
        256 * SETTINGS,
        different[..different.len().min(8)].join(" ")
    );
}
