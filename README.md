# cps-platform

Shared Rust code for hand-translated Capcom arcade boards: hardware models, parity tools, a host, and the machinery that the games built on it share.

This repository holds no game data and no translated game code. It contains no ROM bytes, graphics, sound, text, tables, decryption keys or captures, and nothing derived from a game dump. Each game that uses it lives in its own repository, reads its data from the player's own dump at run time, and pins this repository by commit.

## What belongs here

- **Hardware models**: the 68000 and Z80 instruction forms, the CPS-2 machine and its interrupt model, the CPS-1 hardware, the CPS-2 renderer and QSound.
- **Tools**: the comparison harness and capture format, and the scenario, probe and state-check tooling for checking a translation against MAME.
- **The host**: the window, the picture, sound output, pads and CRT Looks.
- **Shared machinery**: rollback, rooms and the relay, the replay format, training mode, the CPU player, and the Front end's menus and settings. Each game supplies its own content and look.

The line between this repository and a game runs along ROM addresses. Code that describes how the hardware behaves belongs here; anything keyed by one game's ROM addresses stays with that game. The founding decision is [ADR 0001](docs/adr/0001-one-shared-platform.md).

There are no crates yet. They arrive one at a time, each after its provenance check ([PROVENANCE.md](PROVENANCE.md)).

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

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the [MIT licence](LICENSE-MIT), at your option. Code adapted from other projects keeps its original notices, and [PROVENANCE.md](PROVENANCE.md) lists it.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined in the Apache-2.0 licence, shall be dual licensed as above, without any additional terms or conditions.
