# 0001: One shared platform for the games built on hand-translated CPS boards

Status: accepted (2026-11-30).

## Context

Three games are built on hand translations of Capcom's CPS boards into Rust, each checked frame by frame against MAME: one for the 1987 *Street Fighter*, one for the *Street Fighter Alpha* series and one for the *Street Fighter II* series. They run on the same kinds of hardware and need the same tools and play layers, but before this repository existed that code was copied between them or stranded on an unmerged branch.

## Decision

1. **Nothing is written twice.** Every piece two of the games need lives here once, and each game pins this repository by commit.
2. **This repository holds** the hardware models (68000 and Z80 instruction forms, the CPS-2 machine with its interrupt model, the CPS-1 hardware, the CPS-2 renderer and QSound), the tools (comparison harness and capture format, scenario, probe and state-check tooling), the host (window, picture, sound, pads, CRT Looks), the play layers (rollback, rooms and the relay, the replay format, training mode's machinery, the CPU player's machinery) and the Front end's machinery.
3. **Each game keeps** its translated boards, its fighters, the content of its menus and settings, and its Front end's look. The line runs along ROM addresses: hardware behaviour and the generic task framework belong here; anything keyed by one game's ROM addresses stays with that game.
4. **A change is checked on every game before any game moves its pin**: each game builds and passes its own tests against the candidate commit.
5. **The repository is public from the start, under MIT OR Apache-2.0.** Before a crate is first pushed, its history is checked for code ported from other projects and for data derived from a dump, and the result is recorded in `PROVENANCE.md`. Code adapted from BSD-licensed sources keeps its notices. A crate with code from a GPL source keeps a GPL-compatible licence of its own or is rewritten.
6. **The repository never holds game data or translated game code**, and every commit passes the publication gate.
7. **Released clients keep working.** When a game's existing format or protocol moves here, the shared version stays compatible with what that game's players already have.
8. **Code arrives in steps.** A game that hands a piece over keeps a re-export at the old path until none of its branches needs it.

## Consequences

- A change one game needs is a commit here, a run of every game's tests, and a pin update in each game.
- Each game's own repository records the move in an ADR of its own when its code arrives here.
