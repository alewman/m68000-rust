<!-- SPDX-License-Identifier: MIT -->
# Layout: the modules, the host contract, the programs

> **Moved from the README on 2026-12-22.** The text below (the opening paragraphs, "Using the
> core" and "Binaries") is the README's as it stood at commit `fd45f83` (2026-12-02), whole and
> unchanged, so that the README could become a short top-down page. "Proven equivalent" in it
> means: the seven rungs of [validation.md](validation.md) pass, on the inputs they run.

A Rust Motorola MC68000 instruction core transcribed from
[m68000-python](https://github.com/alewman/m68000-python) and proven
equivalent to it at every processor boundary: the boundary kind, the clocks,
the instruction's address and bytes, all fourteen fields of `CPUState` before
and after, and every bus access in order. Not merely "passes the corpus".

The module layout mirrors the reference so the two can be read side by
side. Each `src/*.rs` file is the transcription of one `m68000_python`
module (`core`, `ea`, `flags`, `alu`, `bcd`, `bits`, `control`, `loads`,
`shifts`, `system`, `dispatch`, `state`, `cpu`), with the same handler
names, the same opcode map built from the same `RULES`, and the hardware
comments and their sources carried over. Nothing is redesigned; where the
language forced a difference, the module header says what it is.

## Using the core

```rust
use m68000_rust::{Bus, BusError, Cycle, M68000};

struct Flat(Vec<u8>);

impl Bus for Flat {
    fn read_byte(&mut self, a: u32, _: Cycle) -> Result<u8, BusError> { Ok(self.0[a as usize]) }
    fn read_word(&mut self, a: u32, _: Cycle) -> Result<u16, BusError> {
        Ok(u16::from_be_bytes([self.0[a as usize], self.0[a as usize + 1]]))
    }
    fn write_byte(&mut self, a: u32, v: u8, _: Cycle) -> Result<(), BusError> {
        self.0[a as usize] = v;
        Ok(())
    }
    fn write_word(&mut self, a: u32, v: u16, _: Cycle) -> Result<(), BusError> {
        self.0[a as usize..a as usize + 2].copy_from_slice(&v.to_be_bytes());
        Ok(())
    }
}

let mut memory = vec![0u8; 1 << 24];
memory[0x1000..0x1002].copy_from_slice(&[0x70, 0x2A]); // moveq #42, D0
let mut cpu = M68000::new(Flat(memory));
cpu.set_pc(0x1000).unwrap();
assert_eq!(cpu.step(), 4);
assert_eq!(cpu.r[0], 42);
```

The embedding contract is the reference's (its README, "The embedding
contract"), in Rust form:

- The host implements `Bus`: four accessors over a 24-bit address space,
  each told the access's function code and `step_clocks` (where in the step
  the access ends) in a `Cycle`. Returning `Err(BusError)` asserts BERR.
- Its provided methods are the reference's optional hooks, with the same
  defaults: `acknowledge(level)` (autovector), `tas_write` (an ordinary
  byte write; the Genesis drops it), `address_error` and `reset_devices`.
- `step()` runs one instruction or exception entry and returns its clocks;
  `reset()`, `set_ipl()`, `set_pc()`, `capture_state()` and `restore_state()`
  are the reference's.

## Binaries

- `m68k-trace <manifest>`: run a conformance manifest and stream its trace
  for `python -m m68000_python.conformance diff manifest -`.
- `m68k-vectors <dir>`: the SingleStepTests/m68000 runner (rung 2).
- `m68k-bcd [table]`: the BCD table check (rung 4).
- `m68k-680x0 <dir>`: the 680x0 corpus classified as the reference classifies it (rung 6).
- `m68k-bench`: the reference's four benchmark workloads.


## Notes of 2026-12-22

- **Two additions for whole machines** that the text above does not list, both in `src/core.rs`:
  `Cycle::irc`, the second word of the prefetch queue as an access begins (a board that models
  an undriven data bus needs it), and the provided method `Bus::acknowledge_clock_credit`, whose
  default returns 0. Both stand for something a Python host does directly: reading the
  reference's `irc` attribute inside a bus callable, and adding to its `clock` inside the
  acknowledge callable. The doc comments there say what each is for.
- **Which file is which.** `src/core.rs`, `ea.rs`, `flags.rs`, `alu.rs`, `bcd.rs`, `bits.rs`,
  `control.rs`, `loads.rs`, `shifts.rs`, `system.rs`, `dispatch.rs`, `state.rs` and `cpu.rs` are
  the reference's `_core.py`, `_ea.py`, `_flags.py`, `_alu.py`, `_bcd.py`, `_bits.py`,
  `_control.py`, `_loads.py`, `_shifts.py`, `_system.py`, `_dispatch.py`, `state.py` and `cpu.py`.
  `src/trace.rs` and `src/conformance.rs` are this crate's side of the reference's trace format
  and conformance host; `src/bin/` holds the programs listed above.
- **One more program** (2026-12-25): `m68k-ipl` prints every opcode's `ipl_sample_clock` (rung 7).
- **The reference's rules in `cargo test`** (2026-12-30): `tests/manual_rules.rs`, `conformance_kit.rs`
  and `json_text.rs` carry rules of m68000-python's tests; `tests/reference_sweep.rs` runs every first
  word in six settings against `tests/data/sweep.tsv`, check sums which `scripts/reference_sweep.py`
  writes from the reference: change the two together, and write the sums again after a repin.
