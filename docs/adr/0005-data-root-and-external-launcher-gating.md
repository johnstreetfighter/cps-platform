# 0005: Shared Data root resolution and external-launcher environment gating

Status: accepted (2026-12-19). Amends [ADR 0004](0004-updater-and-report-service.md). Pointer to `sf2-definitive`'s ADR 0038, where the full reasoning is.

## Decision

1. The shared host resolves one writable `Data root` at startup in fixed precedence order: `--data` CLI option, `RECOMPLAUNCHER_DATA` environment variable, `portable.txt` next to the executable (ignored on Linux when `APPDIR` is set), and finally the OS per-user data directory (honoring `XDG_DATA_HOME` on Linux so Flatpak sandboxes persist data). Each game declares its own relative file paths inside that `Data root` so existing standalone installations keep their layout without migration. Read-only shipped assets resolve relative to `APPDIR` (when set on unpacked Linux AppImages) or the executable bundle, never `$APPIMAGE`.
2. When `RECOMPLAUNCHER=1` (or `--no-update-check`) is set, the shared host's updater and failure reporter ([ADR 0004](0004-updater-and-report-service.md)) make zero network requests, suppress update and reporting prompts, and show that updates are managed externally.
3. The shared host honors `RECOMPLAUNCHER_MODE=bigpicture` (starting fullscreen for that session without overwriting a saved desktop windowed setting), `RECOMPLAUNCHER_PAD` (`xbox` or `playstation` initial button-prompt glyphs), `FLATPAK_ID` (listing `~/Games` and mounted removable media under `/run/media`, `/media`, and `/mnt` as top-level ROM browser roots), and `.zip`, `.7z`, and directory ROM set readers, while keeping background gamepad polling off by default.
