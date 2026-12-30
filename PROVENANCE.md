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

- Checked: 2026-11-30, 2026-12-01 for `tasks.rs` and 2026-12-18 for `timing.rs`
- Origin: moved from sfa-definitive, at commit `ae2f8a9`, the head of sfa-definitive#131.
  - `machine.rs` is the generic part of `crates/sfa-engine/src/machine.rs`: the `Board` trait, the machine and its impl, and `BusEvent`. `SfaBoard`, `SfaMachine`, `REGIONS` and the masks stay in sfa-definitive.
  - `ops.rs`, `bcd.rs` and `eeprom.rs` come from `crates/sfa-engine/src/ops.rs` and `crates/sfa-engine/src/eeprom.rs`.
  - Two more forms come from `crates/cps2-machine/src/ops.rs` at sfa-definitive's tag `archive/cps-platform-cps2-machine` (`9e3daf6`): `guard_btst`, first found in `ssf2xj`'s power-on code, and `set_sr`. The tag's other five `ssf2xj` power-on forms cost the same as forms already in sfa-definitive's `ops.rs`, so they were not taken, and `ops.rs` names the form each of those instructions uses.
  - `timing.rs` adapts the independent interrupt sampling helpers from the Super Turbo engine in sf2-definitive, file `crates/sf2-engine/src/timing.rs`. The tests here use a bare board and synthetic words. No game routines or dump data moved with the helpers.
  - The projects' own account made every commit to these files.
- Source compared: MAME at tag `mame0289` (github.com/mamedev/mame), fetched and read on 2026-11-30. Paths read:
  - `src/devices/machine/eepromser.cpp`, `eepromser.h`, `eeprom.cpp`, `eeprom.h`.
  - `src/devices/cpu/m68000/m68000.cpp`, `m68000.h`, `m68000.lst`, `m68000-head.h`. `m68000-sdf.cpp` and `m68kcpu.cpp` were searched, not read through. CPS-2's 68000 is `m68000_device` in `m68000.cpp`.
  - `src/mame/capcom/cps2.cpp`, `cps1.cpp`, `cps1.h`, `cps1_v.cpp`.
- `eeprom.rs`: Independent. Behaviour matched against MAME 0.289's bus log; source compared with `eepromser.cpp`, `eepromser.h`, `eeprom.cpp` and `eeprom.h` at `mame0289` on 2026-11-30; no structure, identifiers or comments taken. The file stays MIT OR Apache-2.0, as the owner decided. The reasoning:
  - its six states pair one to one with MAME's serial EEPROM model because both are the 93C46 protocol itself; the code layout, the decoding and the names differ;
  - `ERASE_CYCLES` and `WRITE_CYCLES` equal MAME's 1000 µs and 1750 µs defaults at 11.8 MHz, behaviour the bus log is consistent with.
- `machine.rs`: behaviour matched against MAME 0.289's bus log; source compared with `cps2.cpp`, `cps1.cpp`, `cps1_v.cpp` and `m68000.cpp`; no structure, identifiers or comments taken. The five CPS-A values at power-on are the defaults MAME sets in `cps1_v.cpp`, as its frame 0 dump shows them. They are the baseline's choice, not ROM data.
- `ops.rs`: behaviour matched against MAME 0.289's bus log; source compared with `m68000.h`, `m68000.cpp` and `m68000.lst`; no structure, identifiers or comments taken.
- Ported code: `bcd.rs`. It holds `abcd_mem_predec` and `sbcd_mem_predec`, whose decimal arithmetic follows `alu_abcd8` and `alu_sbcd8` in MAME's `src/devices/cpu/m68000/m68000.h` at `mame0289` step for step (BSD-3-Clause, copyright holder Olivier Galibert). Tests compare both with MAME's functions on every byte pair and both values of X. The notice is in the file's header and in `THIRD-PARTY-NOTICES.md`, which games copy into their releases.
- Licence exception: `bcd.rs` is BSD-3-Clause, for the reason above. The rest of the crate is `MIT OR Apache-2.0`, so the crate's licence expression is `(MIT OR Apache-2.0) AND BSD-3-Clause`.
- `tasks.rs`: written here on 2026-12-01 for sf2-definitive#144, and checked that day. Its shape comes from two translated kernels: `Yield` and `Parked` in sfa-definitive's `crates/sfa-engine/src/kernel.rs` (`Trap3` and `Trap4` there are `Registers` and `Frame` here), and sf2-definitive's `crates/sf2-engine/src/kernel.rs` at commit `69c1858`. It holds no ROM addresses and no slot layout; both stay in the games. No code ported from other projects.
- Dump data: none. No ROM bytes, tables, keys, graphics, sound or text. Comments and tests cite evidence from bus logs: ROM addresses, frame and cycle numbers, instruction forms, small operand fields that decide a form's cost (shift counts), register numbers, and status register values seen on the bus. They quote no larger immediates.

## cps2-video

- Checked: 2026-12-23
- Origin: moved from sfa-definitive, `crates/sfa-engine/src/video.rs` at commit `94309828b43c043c5cdc5b60528e16efa3d0fcae` (verified on `johnstreetfighter/sfa-definitive` `main`). Game-specific ROM tables and ZIP loading stayed out of this crate; callers pass raw `ROM_LOAD64_WORD` slices to `Graphics::decode_load64_word` or already-decoded bytes to `Graphics::from_decoded` (validated as a non-zero multiple of 512 bytes). Includes `MAX_MARGIN`, `SpriteSource`, `NearPlane`, `object_priority`, `latch_sources`, `sprite_sources`, `render_wide`, and `render_wide_near` so `sfa-definitive` can adopt the crate without losing wide rendering.
- Ported code: adapted from MAME 0.289 (`src/mame/capcom/cps1.cpp`, `cps1_v.cpp`, and `cps2.cpp`, BSD-3-Clause, copyright holders Paul Leaman, Andreas Naive, and Nicola Salmoria). The notice is in the file's header and in `THIRD-PARTY-NOTICES.md`.
- Dump data: none. No ROM bytes, palettes, graphics, or hashes.
- Licence exception: BSD-3-Clause, for the reason above.

## cps2-qsound

- Checked: 2026-12-23
- Origin: moved from sfa-definitive, `crates/sfa-engine/src/qsound.rs` at commit `94309828b43c043c5cdc5b60528e16efa3d0fcae` (verified on `johnstreetfighter/sfa-definitive` `main`). Game-specific ROM tables and ZIP loading stayed out of this crate; callers pass raw sample bytes and DSP firmware to `SampleRom::from_bytes`. `ReadyState` is extracted from the `QSound` ready-flag state machine in `sfa-definitive` `crates/sfa-engine/src/sound.rs` at `94309828b43c043c5cdc5b60528e16efa3d0fcae` (also copied into `sf2-definitive` `crates/sf2-engine/src/sound.rs` under `#349`), exposing the `d007` ready-flag timing for callers without a loaded `SampleRom`.
- Ported code: adapted from MAME 0.289 (`src/devices/sound/qsoundhle.cpp` and `qsoundhle.h`, BSD-3-Clause, copyright holders superctr and Valley Bell). The notice is in the file's header and in `THIRD-PARTY-NOTICES.md`.
- Dump data: none. No ROM bytes, samples, DSP firmware, or hashes.
- Licence exception: BSD-3-Clause, for the reason above.

## cps-audio

- Checked: 2026-12-29
- Origin: moved from `johnstreetfighter/sf1-port` `main` at commit `8c97616fa5da4c768afca7cf4b0271b4ba43e057`:
  - `msm5205.rs` from `crates/sf-audio/src/msm5205.rs`.
  - `opm.rs` from `crates/sf-audio/src/opm.rs`.
  - `latch.rs` from `LatchTimeline` in `crates/sf-audio/src/lib.rs` (SF1-specific cycle constants stay in `sf1-port`).
  - `mix.rs` extracts the generic delayed MSM5205 step queue, threaded YM2151 lookahead stream, and stereo gain mixing from `crates/sf-audio/src/mix.rs`. Translated sound-CPU programs, score formats, and voice packs stay in `sf1-port`.
- Ported code:
  - `msm5205.rs` follows the MSM5205 4-bit ADPCM model in MAME 0.289 (`src/devices/sound/msm5205.cpp`, BSD-3-Clause, copyright Aaron Giles). Notice is in the file header and `THIRD-PARTY-NOTICES.md`.
  - `opm.rs` wraps `ymfm-sys` `0.2.0` (`h1romas4/ymfm-sys`, BSD-3-Clause), which vendors `ymfm` (copyright Aaron Giles, BSD-3-Clause). Notice is in the file header and `THIRD-PARTY-NOTICES.md`.
  - `latch.rs` and `mix.rs` are project-written (`MIT OR Apache-2.0`).
- Dump data: none. No ROM bytes, samples, or hashes.
- Licence exception: `(MIT OR Apache-2.0) AND BSD-3-Clause`, for `msm5205.rs` and `ymfm-sys`/`ymfm`.

## cps-host

- Checked: 2026-12-29
- Origin: merged from `johnstreetfighter/sf1-port` `main` at commit `8c97616fa5da4c768afca7cf4b0271b4ba43e057` (`crates/sf-host/src/{bindings,clipboard,gpu_window,input,keys,log,look,pacing,pads,panel,picture,shaders,audio}.rs`) and `johnstreetfighter/sfa-definitive` `main` at commit `5f9e7b8a2c05544843289589f64abbe1e77db044` (`crates/sfa-host/src/{keys,look,pacing,pads,sound,window}.rs`). Game-specific ROM lookup, art, stages, themes, netplay, replays, jukebox, and translated sound stay in the game repositories.
- Ported code: none. Uses `librashader` `0.12.1` as an unmodified Cargo dependency under `MPL-2.0` (its dual-licence option `MPL-2.0 OR GPL-3.0-only`). Vendored RetroArch shader files (`.slang`, `.slangp`, `.png` lookup tables) and per-game presets remain in each game repository under their upstream licences.
- Dump data: none. Unit tests create synthetic temporary shaders and test patterns at run time.

## Binary files

Binary files are refused unless listed here, one path per line between the markers, with a reason after the path.

<!-- binary-allowlist-start -->
<!-- binary-allowlist-end -->
