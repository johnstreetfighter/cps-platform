# cps-platform

Shared Rust code for hand-translated Capcom arcade boards: hardware models, parity tools, a host, and the machinery that the games built on it share.

This repository holds no game data and no translated game code. It contains no ROM bytes, graphics, sound, text, tables, decryption keys or captures, and nothing derived from a game dump. Each game that uses it lives in its own repository, reads its data from the player's own dump at run time, and pins this repository by commit.

## What belongs here

- **Hardware models**: the 68000 and Z80 instruction forms, the CPS-2 machine and its interrupt model, the CPS-1 hardware, the CPS-2 renderer and QSound.
- **Tools**: the comparison harness and capture format, and the scenario, probe and state-check tooling for checking a translation against MAME.
- **The host**: the window, the picture, sound output, pads and CRT Looks.
- **Shared machinery**: rollback, rooms and the relay, the replay format, training mode, the CPU player, and the Front end's menus and settings. Each game supplies its own content and look.

The line between this repository and a game runs along ROM addresses. Code that describes how the hardware behaves belongs here; anything keyed by one game's ROM addresses stays with that game. The founding decision is [ADR 0001](docs/adr/0001-one-shared-platform.md).

Crates arrive one at a time, each after its provenance check ([PROVENANCE.md](PROVENANCE.md)).

## Crates

- `cps2-machine`: the CPS-2 board as a translated 68000 program sees it. It has the memory map and bus timing, the frame cut, the level 2 interrupt, the cost of each 68000 instruction form in bus order, and the 93C46 EEPROM. A game attaches its own state, such as its sound program and capture regions, through the `Board` trait. Its `tasks` module holds what a translated task kernel shares: the `Yield` a task returns, the table of parked continuations, and the `Scheduler` trait that runs a game's own loop until a frame is cut. Its licence is `(MIT OR Apache-2.0) AND BSD-3-Clause`, because `bcd.rs` is adapted from MAME and keeps MAME's BSD-3-Clause notice. A game built with it must copy [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) into each of its releases, as clause 2 of that licence requires. The design is [docs/design/2026-11-30-cps2-machine-split-design.md](docs/design/2026-11-30-cps2-machine-split-design.md).
- `cps2-video`: the CPS-2 video renderer (graphics decoding, palette DMA, tilemaps, sprite latches, priority masks, and BGRA frame rendering). Its licence is `BSD-3-Clause`, adapted from MAME 0.289 (`cps1.cpp`, `cps1_v.cpp`, `cps2.cpp`).
- `cps2-qsound`: the QSound stereo DSP model (PCM, ADPCM, echo, FIR, delay, and ready-flag state machine). Its licence is `BSD-3-Clause`, adapted from MAME 0.289 (`qsoundhle.cpp`, `qsoundhle.h`).
- `cps-audio`: the MSM5205 ADPCM decoder, YM2151 (OPM) model via `ymfm-sys`, `LatchTimeline`, delayed MSM5205 step queues, threaded FM lookahead stream, and stereo gain mixing. Its licence is `(MIT OR Apache-2.0) AND BSD-3-Clause`.
- `cps-host`: the shared host layer (board-rate frame pacing, `winit` and `wgpu` window, picture and panel placement, `librashader` CRT Look loader and catalogue helpers, `gilrs` pad reading, keyboard tracking, TOML input bindings, `cpal` audio output, logging, and Win32 clipboard helpers). Its licence is `MIT OR Apache-2.0`; `librashader` is used unmodified under `MPL-2.0`, and vendored shader files stay in each game repository.

Build and test them with `cargo test` and `cargo clippy --all-targets -- -D warnings` at the repository root.

## Checking a candidate against every game

Before any game moves its pin, run the every-game check on the candidate commit ([ADR 0001](docs/adr/0001-one-shared-platform.md), decision 4):

```sh
python tools/every_game_check.py <commit-or-checkout>
```

For each game it points the game's `cps-platform` dependency at the candidate, builds the game, runs the game's own tests, and reports passed, failed or skipped. It exits 1 if any game fails. A game that doesn't use the platform yet is built unchanged and its tests still run.

sf1-port's whole suite takes about 45 minutes and doesn't split into fast and long tests, so by default it runs only what a platform change can reach: a build check, its serial pass (`sf-host` and `sf-relay`), and the remaining `sf-compare`, `sf-host` and `sf-relay` tests. `--full` runs its whole suite (the parallel and serial passes), and so does every other game's. The script picks the full suite for a game on its own when the candidate changes a platform crate that game pins (the host or the relay, once they move here), and the report says why. sf2-definitive and sfa-definitive have one suite each, so they always run it in full. The games are looked for in folders beside this one; `--game NAME=PATH`, `CPS_GAME_<NAME>` or a gitignored `every-game.local.json` say otherwise. A game's dump is local: without it the tests that read it skip themselves, the report says so, and `--require-dumps` makes that a failure. The script's own tests (`python -m unittest -q tests.test_every_game_check`) use throwaway fixtures, including a candidate that breaks a crate's API and must fail.

## Keeping the history clean

Every commit and every push runs `tools/publication_gate.py` through the hooks in `.githooks/`. It refuses:

- a commit not made as the repository owner's GitHub noreply identity;
- an identifying name, an email address or a personal folder path in a file, a file name or a commit message;
- a binary file or a file under a dump or capture folder, unless it is listed as allowed;
- a crate with no provenance record, or with a licence other than `MIT OR Apache-2.0` and no recorded exception.

Enable the hooks once per clone:

```sh
git config core.hooksPath .githooks
```

The list of identifying names lives outside the repository (`~/.config/git/identity-denylist.txt`, or the file `IDENTITY_DENYLIST` names), so the list itself is never committed.

## Licence

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the [MIT licence](LICENSE-MIT), at your option. Code adapted from other projects keeps its original notices, [PROVENANCE.md](PROVENANCE.md) lists it, and [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) holds the notices a game copies into its releases.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined in the Apache-2.0 licence, shall be dual licensed as above, without any additional terms or conditions.
