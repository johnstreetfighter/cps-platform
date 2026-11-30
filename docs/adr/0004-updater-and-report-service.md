# 0004: The updater, the failure reporter and the report service are shared

Status: accepted (2026-11-30). Pointer to sf2-definitive's ADR 0029, where the full reasoning is.

## Decision

The host's updater installs only builds listed in an update manifest signed with the game owner's key, after checking the package's SHA-256 against it, and uses Velopack to install. The host's failure reporter sends a report of a stop or crash only under the player's standing permission, and with nothing beyond what the game defines for a report. The report service is one service for every game, tagged by game. It groups reports into one issue per problem and opens issues only through a GitHub App scoped to that game's repository. Each game supplies its own report contents, manifest key and release script.
