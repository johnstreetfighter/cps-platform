# Provenance

One section per crate, written before the crate's first push. The publication gate refuses a crate under `crates/` that has no section here, or whose section has no `Checked:` line.

Each section records:

- **Checked:** the date the crate's history was checked.
- **Origin:** where the code came from (which game's repository and path, or written here).
- **Ported code:** code adapted from other projects, with the source, its licence and where its notices are kept; or "none".
- **Dump data:** confirmation that the crate contains nothing derived from a game dump.
- **Licence exception:** only when the crate is not `MIT OR Apache-2.0`, with the licence and the reason.

```markdown
## crate-name

- Checked: 2026-12-01
- Origin: moved from <game repository>, <path>
- Ported code: none
- Dump data: none
```

## cps2-machine

- Checked: 2026-11-30
- Origin: moved from sfa-definitive, at commit `ae2f8a9`, the head of sfa-definitive#131.
  - `machine.rs` is the generic part of `crates/sfa-engine/src/machine.rs`: the `Board` trait, the machine and its impl, and `BusEvent`. `SfaBoard`, `SfaMachine`, `REGIONS` and the masks stay in sfa-definitive.
  - `ops.rs`, `bcd.rs` and `eeprom.rs` come from `crates/sfa-engine/src/ops.rs` and `crates/sfa-engine/src/eeprom.rs`.
  - Two more forms come from `crates/cps2-machine/src/ops.rs` at sfa-definitive's tag `archive/cps-platform-cps2-machine` (`9e3daf6`): `guard_btst`, first found in `ssf2xj`'s power-on code, and `set_sr`. The tag's other five `ssf2xj` power-on forms cost the same as forms already in sfa-definitive's `ops.rs`, so they were not taken, and `ops.rs` names the form each of those instructions uses.
  - The projects' own account made every commit to these files.
- Source compared: MAME at tag `mame0289` (github.com/mamedev/mame), fetched and read on 2026-11-30. Paths read:
  - `src/devices/machine/eepromser.cpp`, `eepromser.h`, `eeprom.cpp`, `eeprom.h`.
  - `src/devices/cpu/m68000/m68000.cpp`, `m68000.h`, `m68000.lst`, `m68000-head.h`. `m68000-sdf.cpp` and `m68kcpu.cpp` were searched, not read through. CPS-2's 68000 is `m68000_device` in `m68000.cpp`.
  - `src/mame/capcom/cps2.cpp`, `cps1.cpp`, `cps1.h`, `cps1_v.cpp`.
- `eeprom.rs`: behaviour matched against MAME 0.289's bus log; source compared with `eepromser.cpp` and `eeprom.cpp`; no code, identifiers or comments taken. Its behaviour follows MAME's model:
  - its six states map one to one onto the 93C46 protocol steps that MAME's model also uses;
  - its busy times (1 ms erase, 1.75 ms write) are MAME's defaults in `eeprom.cpp`;
  - the comment on DO says it follows what MAME's model does.

  The state machine, its decoding and its names are written differently.
- `machine.rs`: behaviour matched against MAME 0.289's bus log; source compared with `cps2.cpp`, `cps1.cpp`, `cps1_v.cpp` and `m68000.cpp`; no structure, identifiers or comments taken. The five CPS-A values at power-on are the defaults MAME sets in `cps1_v.cpp`, as its frame 0 dump shows them. They are the baseline's choice, not ROM data.
- `ops.rs`: behaviour matched against MAME 0.289's bus log; source compared with `m68000.h`, `m68000.cpp` and `m68000.lst`; no structure, identifiers or comments taken.
- Ported code: `bcd.rs`. It holds `abcd_mem_predec` and `sbcd_mem_predec`. The decimal addition in `abcd_mem_predec` follows `alu_abcd8` in MAME's `src/devices/cpu/m68000/m68000.h` at `mame0289` step for step (BSD-3-Clause, copyright holder Olivier Galibert). The notice is in the file's header.
- Licence exception: `bcd.rs` is BSD-3-Clause, for the reason above. The rest of the crate is `MIT OR Apache-2.0`, so the crate's licence expression is `(MIT OR Apache-2.0) AND BSD-3-Clause`.
- Dump data: none. No ROM bytes, tables, keys, graphics, sound or text. Comments and tests cite evidence from bus logs: ROM addresses, frame and cycle numbers, instruction forms, small operand fields that decide a form's cost (shift counts), register numbers, and status register values seen on the bus. They quote no larger immediates.

## Binary files

Binary files are refused unless listed here, one path per line between the markers, with a reason after the path.

<!-- binary-allowlist-start -->
<!-- binary-allowlist-end -->
