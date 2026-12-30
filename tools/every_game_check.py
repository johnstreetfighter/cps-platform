"""The every-game check: does a candidate platform commit work in every game?

ADR 0001, decision 4: before any game moves its `cps-platform` pin, each game
builds and passes its own tests against the candidate commit.

Usage:
    python tools/every_game_check.py [CANDIDATE] [options]

CANDIDATE is a checkout folder or a commit in this repository (default: this
working tree). For each game the script

1. finds the game's `cps-platform` git dependency and points it at the
   candidate with cargo's `patch` config, one entry per crate in the candidate.
   A game with no such dependency is built unchanged: the override is a no-op
   and its tests still run;
2. runs the game's own stages (a build check, then its tests);
3. reports passed, failed or skipped per game, and exits 1 on any failure.

Each game runs its default stages. sf1-port's whole suite takes about 45
minutes, so by default it runs only what a platform change can reach (its host,
relay and comparison harness). `--full` runs every game's whole suite, and the
script chooses full for a game on its own when the candidate changes a platform
crate that game pins; the report says so.

Where the games are: sibling folders of this repository by default. Override
with `--game NAME=PATH`, the environment variable CPS_GAME_<NAME> (NAME in
capitals, '-' as '_', e.g. CPS_GAME_SF1_PORT), or a gitignored
`every-game.local.json` next to this repository's README:
    {"games": {"sf1-port": "relative-or-absolute/path"}}

A game's dump and recordings are local and never in this repository. When a
game's dump is not found its dump-dependent tests skip themselves; the report
says so, and `--require-dumps` turns that into a failure.

Cargo rewrites a game's Cargo.lock when a patch applies. The script puts the
file back as it found it, and never edits anything else in a game.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
PLATFORM_URL = re.compile(r"(^|[/:\\])cps-platform(\.git)?/?$")
LOCAL_FILE = "every-game.local.json"

PASSED, FAILED, SKIPPED = "passed", "failed", "skipped"


@dataclass(frozen=True)
class Stage:
    name: str
    argv: tuple[str, ...]  # a leading "cargo" gets the patch config inserted
    needs_dump: bool = False  # skipped when the game's dump is absent


@dataclass(frozen=True)
class Game:
    name: str
    stages: tuple[Stage, ...]  # the default run
    full_stages: tuple[Stage, ...] | None = None  # the whole suite, when stages is a subset
    dump_env: tuple[str, ...] = ()  # environment variables naming the dump folder
    dump_paths: tuple[str, ...] = ()  # paths inside the game checkout
    deliberate_changes: tuple[str, ...] = ()  # intentional behavior changes noted in reports
    python_stage_env: dict = field(default_factory=dict, hash=False)


# How each game runs its own tests, taken from the game's own documentation:
#   sf2-definitive: .githooks/pre-commit (the fast subset of the parity gate).
#   sfa-definitive: README, "Building and verifying the Rust board".
#   sf1-port: AGENTS.md, "Tests" (the full suite, two passes).
GAMES: dict[str, Game] = {
    "sf1-port": Game(
        "sf1-port",
        # Fast: only what a platform change can reach. sf1-port uses the platform
        # through its host, relay and comparison harness (sf-host, sf-relay,
        # sf-compare). Its engine tests take about 45 minutes and don't touch them.
        (
            Stage("build", ("cargo", "check", "--workspace", "--all-targets")),
            Stage(
                "tests (serial pass: sf-host, sf-relay)",
                ("cargo", "nextest", "run", "--cargo-profile", "suite", "--workspace", "--no-fail-fast", "--build-jobs", "4", "--profile", "serial"),
            ),
            Stage(
                "tests (sf-audio, sf-compare, sf-game, sf-host, sf-relay)",
                ("cargo", "nextest", "run", "--cargo-profile", "suite", "-p", "sf-audio", "-p", "sf-compare", "-p", "sf-game", "-p", "sf-host", "-p", "sf-relay",
                 "--no-fail-fast", "--build-jobs", "4", "--test-threads", "4"),
            ),
        ),
        full_stages=(
            Stage("build", ("cargo", "check", "--workspace", "--all-targets")),
            Stage(
                "tests (parallel pass)",
                ("cargo", "nextest", "run", "--cargo-profile", "suite", "--workspace", "--no-fail-fast", "--build-jobs", "4"),
            ),
            Stage(
                "tests (serial pass)",
                ("cargo", "nextest", "run", "--cargo-profile", "suite", "--workspace", "--no-fail-fast", "--build-jobs", "4", "--profile", "serial"),
            ),
        ),
        dump_paths=("sf.7z", "tools/reference/local"),
    ),
    "sfa-definitive": Game(
        "sfa-definitive",
        (
            Stage("build", ("cargo", "check", "--workspace", "--all-targets", "--release")),
            Stage("tests", ("cargo", "test", "--workspace", "--release")),
        ),
        dump_env=("SFA_ROMPATH",),
        deliberate_changes=(
            "Runs at CPS-2 board rate (15625/262 = 59.637405 Hz) instead of 60 Hz (~0.6% slower; ADR 0002).",
        ),
    ),
    "sf2-definitive": Game(
        "sf2-definitive",
        (
            Stage("build", ("cargo", "check", "--workspace", "--all-targets")),
            Stage("tests", ("cargo", "test", "--quiet", "--workspace")),
            Stage("parity capture tooling", ("{python}", "-m", "unittest", "-q", "tests.test_parity_reference")),
        ),
        dump_env=("SF2_ROMPATH",),
        dump_paths=("dumps/sf2",),
    ),
}


def env_key(name: str) -> str:
    return "CPS_GAME_" + name.upper().replace("-", "_")


def game_locations(overrides: dict[str, str]) -> dict[str, Path]:
    local: dict = {}
    local_file = REPO / LOCAL_FILE
    if local_file.is_file():
        local = json.loads(local_file.read_text(encoding="utf-8")).get("games", {})
    found = {}
    for name in GAMES:
        raw = overrides.get(name) or os.environ.get(env_key(name)) or local.get(name)
        found[name] = (REPO / raw).resolve() if raw else (REPO.parent / name).resolve()
    return found


def crate_names(candidate: Path) -> dict[str, Path]:
    """Every package in the candidate: name -> folder. Looks at crates/*/ and the root."""
    out: dict[str, Path] = {}
    manifests = sorted(candidate.glob("crates/*/Cargo.toml")) + [candidate / "Cargo.toml"]
    for manifest in manifests:
        if not manifest.is_file():
            continue
        package = tomllib.loads(manifest.read_text(encoding="utf-8")).get("package")
        if package and "name" in package:
            out[package["name"]] = manifest.parent
    return out


def platform_urls(game_dir: Path, pattern: re.Pattern = PLATFORM_URL) -> list[str]:
    """The git URLs the game's manifests use for the platform, spelled as they are written."""
    urls: list[str] = []
    skip = {"target", ".git", "node_modules"}
    for root, dirs, files in os.walk(game_dir):
        dirs[:] = [d for d in dirs if d not in skip and not d.startswith("target")]
        if "Cargo.toml" in files:
            text = (Path(root) / "Cargo.toml").read_text(encoding="utf-8", errors="replace")
            for m in re.finditer(r'git\s*=\s*"([^"]+)"', text):
                if pattern.search(m.group(1)) and m.group(1) not in urls:
                    urls.append(m.group(1))
    return urls


def pinned_platform_crates(game_dir: Path, pattern: re.Pattern = PLATFORM_URL) -> dict[str, str | None]:
    """Platform crates the game's manifests depend on: package name -> pinned rev (or None)."""
    pinned: dict[str, str | None] = {}
    skip = {".git", "node_modules"}
    for root, dirs, files in os.walk(game_dir):
        dirs[:] = [d for d in dirs if d not in skip and not d.startswith("target")]
        if "Cargo.toml" not in files:
            continue
        try:
            doc = tomllib.loads((Path(root) / "Cargo.toml").read_text(encoding="utf-8"))
        except (tomllib.TOMLDecodeError, OSError):
            continue
        tables = [doc.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
        tables.append(doc.get("workspace", {}).get("dependencies", {}))
        for target in doc.get("target", {}).values():
            tables += [target.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
        for table in tables:
            for key, spec in table.items():
                if isinstance(spec, dict) and isinstance(spec.get("git"), str) and pattern.search(spec["git"]):
                    pinned[spec.get("package", key)] = spec.get("rev")
    return pinned


def candidate_changes_pin(rev: str | None, sha: str | None, repo: Path = REPO) -> bool:
    """True unless the candidate is known to leave the code under crates/ as it was at the pinned rev."""
    if not rev or not sha:
        return True
    out = subprocess.run(["git", "diff", "--quiet", rev, sha, "--", "crates", "Cargo.toml", "Cargo.lock"], cwd=repo)
    return out.returncode != 0


def choose_mode(game: Game, full: bool, pinned: dict[str, str | None], sha: str | None, repo: Path = REPO) -> tuple[str, str]:
    """('fast' | 'full', why). Games without a separate full suite are always 'full'."""
    if game.full_stages is None:
        return "full", ""
    if full:
        return "full", "--full"
    changed = [name for name, rev in sorted(pinned.items()) if candidate_changes_pin(rev, sha, repo)]
    if changed:
        return "full", "the candidate changes " + ", ".join(changed) + ", which the game pins"
    return "fast", ""


def patch_args(urls: list[str], crates: dict[str, Path]) -> list[str]:
    args: list[str] = []
    for url in urls:
        for name, folder in sorted(crates.items()):
            args += ["--config", f"patch.{json.dumps(url)}.{name}.path={json.dumps(folder.as_posix())}"]
    return args


def dump_present(game: Game, game_dir: Path) -> tuple[bool, str]:
    for var in game.dump_env:
        value = os.environ.get(var)
        if value and Path(value).exists():
            return True, f"{var}"
    for rel in game.dump_paths:
        if (game_dir / rel).exists():
            return True, rel
    return False, ""


@dataclass
class StageResult:
    name: str
    status: str
    seconds: float = 0.0
    note: str = ""
    log: Path | None = None


@dataclass
class GameResult:
    name: str
    status: str
    path: Path
    uses_platform: bool = False
    dump: str = ""
    stages: list[StageResult] = field(default_factory=list)
    note: str = ""
    mode: str = "full"
    mode_why: str = ""
    deliberate_changes: tuple[str, ...] = ()


def run_stage(stage: Stage, cwd: Path, patches: list[str], log_dir: Path, game: str, timeout: float | None) -> StageResult:
    argv = list(stage.argv)
    if argv[0] == "{python}":
        argv[0] = sys.executable
    elif argv[0] == "cargo":
        argv = ["cargo", *patches, *argv[1:]]
    log = log_dir / f"{game}-{re.sub(r'[^a-z0-9]+', '-', stage.name.lower()).strip('-')}.log"
    started = time.monotonic()
    try:
        with log.open("wb") as fh:
            proc = subprocess.run(argv, cwd=cwd, stdout=fh, stderr=subprocess.STDOUT, timeout=timeout)
        code = proc.returncode
        note = "" if code == 0 else f"exit code {code}"
    except subprocess.TimeoutExpired:
        code, note = 1, f"timed out after {timeout:.0f}s"
    except OSError as err:
        code, note = 1, f"could not start {argv[0]}: {err}"
    return StageResult(stage.name, PASSED if code == 0 else FAILED, time.monotonic() - started, note, log)


def check_game(game: Game, game_dir: Path, candidate: Path, crates: dict[str, Path], log_dir: Path,
               require_dumps: bool, timeout: float | None, url_pattern: re.Pattern,
               full: bool = False, sha: str | None = None) -> GameResult:
    result = GameResult(game.name, PASSED, game_dir, deliberate_changes=game.deliberate_changes)
    if not (game_dir / "Cargo.toml").is_file() and not (game_dir / "tests").is_dir():
        result.status, result.note = FAILED, f"no checkout at {game_dir.name}/ (give its place with --game, {env_key(game.name)} or {LOCAL_FILE})"
        return result
    urls = platform_urls(game_dir, url_pattern)
    result.uses_platform = bool(urls)
    patches = patch_args(urls, crates)
    result.mode, result.mode_why = choose_mode(game, full, pinned_platform_crates(game_dir, url_pattern), sha)
    stages = game.full_stages if result.mode == "full" and game.full_stages else game.stages
    present, where = dump_present(game, game_dir)
    result.dump = where if present else "absent"

    lock = game_dir / "Cargo.lock"
    lock_before = lock.read_bytes() if lock.is_file() else None
    try:
        for stage in stages:
            if stage.needs_dump and not present:
                result.stages.append(StageResult(stage.name, SKIPPED, note="no dump"))
                continue
            sr = run_stage(stage, game_dir, patches, log_dir, game.name, timeout)
            result.stages.append(sr)
            if sr.status == FAILED:
                break  # later stages would only repeat the failure
    finally:
        if lock_before is not None and lock.read_bytes() != lock_before:
            lock.write_bytes(lock_before)

    failed = [s for s in result.stages if s.status == FAILED]
    ran = [s for s in result.stages if s.status == PASSED]
    if failed:
        result.status = FAILED
    elif not ran:
        result.status, result.note = SKIPPED, "no dump, and every stage needs one"
    if not present:
        result.note = (result.note + "; " if result.note else "") + "no dump found: tests that read it skip themselves"
        if require_dumps:
            result.status = FAILED
            result.note += " (--require-dumps)"
    if not result.uses_platform:
        result.note = (result.note + "; " if result.note else "") + "does not use cps-platform yet, built unchanged"
    return result


def resolve_candidate(spec: str | None, scratch: Path) -> tuple[Path, str, str | None]:
    """A checkout folder as given, or a commit of this repository exported to scratch."""
    if spec is None:
        return REPO, "working tree", None
    path = Path(spec)
    if path.is_dir():
        return path.resolve(), str(path.resolve().name), None
    out = subprocess.run(["git", "rev-parse", "--verify", f"{spec}^{{commit}}"], cwd=REPO, capture_output=True, text=True)
    if out.returncode != 0:
        raise SystemExit(f"every-game check: '{spec}' is neither a folder nor a commit of {REPO.name}")
    sha = out.stdout.strip()
    target = scratch / "candidate"
    target.mkdir()
    archive = subprocess.run(["git", "archive", "--format=tar", sha], cwd=REPO, capture_output=True, check=True).stdout
    subprocess.run(["tar", "-x", "-C", str(target)], input=archive, check=True)
    return target, sha[:12], sha


def render(candidate_label: str, results: list[GameResult]) -> str:
    lines = [f"Every-game check for candidate {candidate_label}", ""]
    for r in results:
        lines.append(f"{r.name}: {r.status.upper()}")
        if r.mode_why or any(g.full_stages for g in [GAMES.get(r.name)] if g):
            lines.append(f"  run: {r.mode}" + (f" ({r.mode_why})" if r.mode_why else ""))
        lines.append(f"  platform dependency: {'yes' if r.uses_platform else 'none'}; dump: {r.dump or 'n/a'}")
        for s in r.stages:
            extra = f" ({s.note})" if s.note else ""
            lines.append(f"  - {s.name}: {s.status}{extra}, {s.seconds:.0f}s")
        if r.note:
            lines.append(f"  note: {r.note}")
        for change in r.deliberate_changes:
            lines.append(f"  deliberate change: {change}")
    verdict = "FAILED" if any(r.status == FAILED for r in results) else "PASSED"
    lines += ["", f"Result: {verdict}"]
    return "\n".join(lines)


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Build and test every game against a candidate cps-platform commit.")
    ap.add_argument("candidate", nargs="?", help="a checkout folder or a commit of this repository (default: this working tree)")
    ap.add_argument("--game", action="append", default=[], metavar="NAME=PATH", help="where a game's checkout is")
    ap.add_argument("--only", action="append", default=[], metavar="NAME", help="check only this game (repeatable)")
    ap.add_argument("--require-dumps", action="store_true", help="count a missing dump as a failure")
    ap.add_argument("--full", action="store_true", help="run every game's whole suite (sf1-port's takes about 45 minutes)")
    ap.add_argument("--stage-timeout", type=float, default=None, metavar="SECONDS")
    ap.add_argument("--log-dir", type=Path, default=None, help="where each stage's output goes (default: a temporary folder)")
    ap.add_argument("--json", type=Path, default=None, metavar="FILE", help="also write the report as JSON")
    ap.add_argument("--platform-url-pattern", default=None, help="regex for the platform's git URL in game manifests (default matches 'cps-platform')")
    args = ap.parse_args(argv)

    overrides = {}
    for item in args.game:
        name, _, path = item.partition("=")
        if name not in GAMES or not path:
            raise SystemExit(f"every-game check: --game wants NAME=PATH with NAME one of {', '.join(GAMES)}")
        overrides[name] = path
    names = args.only or list(GAMES)
    for name in names:
        if name not in GAMES:
            raise SystemExit(f"every-game check: unknown game '{name}'")
    url_pattern = re.compile(args.platform_url_pattern) if args.platform_url_pattern else PLATFORM_URL

    with tempfile.TemporaryDirectory(prefix="every-game-") as tmp:
        scratch = Path(tmp)
        candidate, label, sha = resolve_candidate(args.candidate, scratch)
        crates = crate_names(candidate)
        log_dir = args.log_dir or scratch / "logs"
        log_dir.mkdir(parents=True, exist_ok=True)
        places = game_locations(overrides)
        results = [check_game(GAMES[n], places[n], candidate, crates, log_dir, args.require_dumps, args.stage_timeout, url_pattern, args.full, sha)
                   for n in names]
        report = render(label, results)
        print(report)
        for r in results:
            for s in r.stages:
                if s.status == FAILED and s.log and s.log.is_file():
                    tail = s.log.read_text(encoding="utf-8", errors="replace").splitlines()[-30:]
                    print(f"\n--- {r.name}: {s.name}, last lines of its output ---\n" + "\n".join(tail))
        if args.json:
            args.json.write_text(json.dumps([{
                "game": r.name, "status": r.status, "mode": r.mode, "mode_why": r.mode_why, "uses_platform": r.uses_platform, "dump": r.dump, "note": r.note,
                "stages": [{"name": s.name, "status": s.status, "seconds": round(s.seconds, 1), "note": s.note} for s in r.stages],
                "deliberate_changes": list(r.deliberate_changes),
            } for r in results], indent=2), encoding="utf-8")
        if args.log_dir is None and any(r.status == FAILED for r in results):
            keep = Path(tempfile.gettempdir()) / "every-game-logs"
            shutil.rmtree(keep, ignore_errors=True)
            shutil.copytree(log_dir, keep)
            print(f"\nFull logs kept in {keep}")
    return 1 if any(r.status == FAILED for r in results) else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
