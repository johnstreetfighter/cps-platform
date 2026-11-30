# 0003: A game's sound CPU can be restarted at a quiet point

Status: accepted (2026-11-30). Pointer to sf2-definitive's ADR 0027, where the full reasoning is.

## Decision

Rollback saves a translated board once a frame. A translated sound program hands control back before any bus access, so at a save it can be stopped anywhere, and state on a call stack or a thread can't be copied. So a save holds the sound CPU as it was at its last quiet point (where its main loop waits for its tick with nothing live), plus the main CPU's writes to shared RAM since then, and a load restarts the sound program there and replays those writes.

The shared machine's sound hooks never assume the sound CPU runs on a thread, and they let a game restart it at its quiet point. Every game's online play depends on this, so a game converts its sound program before it goes online.
