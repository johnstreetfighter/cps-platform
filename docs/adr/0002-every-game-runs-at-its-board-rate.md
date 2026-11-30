# 0002: Every game runs at its board's own rate

Status: accepted (2026-11-30). Pointer to sf2-definitive's ADR 0026, where the full reasoning is.

## Decision

The host runs each game at its board's own refresh, taken from the board and never hard-coded (59.637405 Hz for CPS-2, from MAME 0.289). 60 Hz is a player's choice; at 60 the host time-stretches its sound output to keep the pitch, while the tempo follows the board. The board's own audio stream is the same at either speed. sf1-port and sfa-definitive move to their boards' rates when the hosts merge here, and the every-game check records that as a deliberate change.
