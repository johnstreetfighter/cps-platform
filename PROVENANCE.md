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

There are no crates yet.

## Binary files

Binary files are refused unless listed here, one path per line between the markers, with a reason after the path.

<!-- binary-allowlist-start -->
<!-- binary-allowlist-end -->
