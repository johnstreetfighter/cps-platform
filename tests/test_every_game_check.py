"""Tests for tools/every_game_check.py, on throwaway fixtures.

No crate lives in cps-platform yet, so the check is exercised on a temporary
platform repository with one tiny crate and a tiny fixture game that depends on
it. A good candidate passes; a candidate that breaks the crate's API fails.
Nothing here needs a game dump or the network.

Run:  python -m unittest -q tests.test_every_game_check
"""

from __future__ import annotations

import contextlib
import io
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import every_game_check as egc  # noqa: E402

HAVE_CARGO = shutil.which("cargo") is not None

CRATE_MANIFEST = '[package]\nname = "fixture-hw"\nversion = "0.1.0"\nedition = "2021"\n'
ADD = "pub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n"


def run(*argv: str, cwd: Path) -> str:
    out = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, check=True)
    return out.stdout.strip()


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def commit(repo: Path, message: str) -> str:
    run("git", "add", "-A", cwd=repo)
    run("git", "-c", "user.name=fixture", "-c", "user.email=fixture-user", "commit", "-q", "-m", message, cwd=repo)
    return run("git", "rev-parse", "HEAD", cwd=repo)


def export(repo: Path, rev: str, dest: Path) -> Path:
    """A checkout of one commit, the way a candidate arrives."""
    if dest.exists():
        return dest
    dest.mkdir(parents=True)
    archive = subprocess.run(["git", "archive", "--format=tar", rev], cwd=repo, capture_output=True, check=True).stdout
    subprocess.run(["tar", "-x", "-C", str(dest)], input=archive, check=True)
    return dest


@unittest.skipUnless(HAVE_CARGO, "cargo is not installed")
class EveryGameCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = Path(tempfile.mkdtemp(prefix="egc-test-")).resolve()
        cls.addClassCleanup(shutil.rmtree, cls.tmp, True)
        cls.old_target = os.environ.get("CARGO_TARGET_DIR")
        os.environ["CARGO_TARGET_DIR"] = str(cls.tmp / "target")
        cls.addClassCleanup(cls.restore_env)

        # A platform repository, named like the real one, with one crate.
        cls.platform = cls.tmp / "cps-platform"
        cls.platform.mkdir()
        run("git", "init", "-q", cwd=cls.platform)
        write(cls.platform / "crates/fixture-hw/Cargo.toml", CRATE_MANIFEST)
        write(cls.platform / "crates/fixture-hw/src/lib.rs", ADD)
        cls.pinned = commit(cls.platform, "the crate")

        # A good change: something added, add() untouched.
        write(cls.platform / "crates/fixture-hw/src/lib.rs", ADD + "pub fn twice(a: u32) -> u32 {\n    a * 2\n}\n")
        cls.good = commit(cls.platform, "add twice")

        # A broken change: add() renamed, which the game calls.
        write(cls.platform / "crates/fixture-hw/src/lib.rs", ADD.replace("add", "sum"))
        cls.broken = commit(cls.platform, "rename add to sum")

        cls.url = cls.platform.as_uri()
        cls.game_dir = cls.tmp / "fixture-game"
        cls.bare_dir = cls.tmp / "bare-game"
        cls.make_game(cls.game_dir, with_platform=True)
        cls.make_game(cls.bare_dir, with_platform=False)

    @classmethod
    def restore_env(cls) -> None:
        if cls.old_target is None:
            os.environ.pop("CARGO_TARGET_DIR", None)
        else:
            os.environ["CARGO_TARGET_DIR"] = cls.old_target

    @classmethod
    def make_game(cls, root: Path, with_platform: bool) -> None:
        dep = f'fixture-hw = {{ git = "{cls.url}", rev = "{cls.pinned}" }}\n' if with_platform else ""
        write(root / "Cargo.toml", f'[package]\nname = "{root.name}"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\n{dep}')
        body = "assert_eq!(fixture_hw::add(1, 2), 3);" if with_platform else "assert_eq!(1 + 2, 3);"
        write(root / "src/lib.rs", "")
        write(root / "tests/own.rs", f"#[test]\nfn the_games_own_test() {{\n    {body}\n}}\n")
        run("cargo", "generate-lockfile", cwd=root)

    def game(self, name: str = "fixture-game") -> egc.Game:
        return egc.Game(
            name,
            (
                egc.Stage("build", ("cargo", "check", "--all-targets")),
                egc.Stage("tests", ("cargo", "test", "--quiet")),
            ),
        )

    def check(self, game_dir: Path, rev: str, **kw):
        candidate = export(self.platform, rev, self.tmp / f"cand-{rev[:8]}-{game_dir.name}")
        logs = self.tmp / f"logs-{rev[:8]}-{game_dir.name}"
        logs.mkdir(exist_ok=True)
        return egc.check_game(
            self.game(game_dir.name), game_dir, candidate, egc.crate_names(candidate), logs,
            kw.get("require_dumps", False), None, egc.PLATFORM_URL,
        )

    def test_discovers_the_crates_of_a_candidate(self) -> None:
        names = egc.crate_names(export(self.platform, self.good, self.tmp / "cand-names"))
        self.assertEqual(set(names), {"fixture-hw"})

    def test_finds_the_platform_url_the_game_writes(self) -> None:
        self.assertEqual(egc.platform_urls(self.game_dir), [self.url])
        self.assertEqual(egc.platform_urls(self.bare_dir), [])

    def test_the_pinned_commit_passes(self) -> None:
        result = self.check(self.game_dir, self.pinned)
        self.assertEqual(result.status, egc.PASSED, [(s.name, s.status, s.note) for s in result.stages])
        self.assertTrue(result.uses_platform)

    def test_a_good_candidate_passes(self) -> None:
        result = self.check(self.game_dir, self.good)
        self.assertEqual(result.status, egc.PASSED, [(s.name, s.status, s.note) for s in result.stages])

    def test_a_candidate_that_breaks_the_api_fails(self) -> None:
        """The negative control: the check must refuse a commit that breaks a game."""
        result = self.check(self.game_dir, self.broken)
        self.assertEqual(result.status, egc.FAILED)
        failed = [s for s in result.stages if s.status == egc.FAILED]
        self.assertTrue(failed)
        self.assertIn("add", failed[0].log.read_text(encoding="utf-8", errors="replace"))

    def test_the_candidate_really_replaces_the_pin(self) -> None:
        """If the override were ignored the broken commit would pass on the pinned code."""
        self.assertEqual(self.check(self.game_dir, self.broken).status, egc.FAILED)
        self.assertEqual(self.check(self.game_dir, self.good).status, egc.PASSED)

    def test_a_game_without_the_platform_still_runs_its_tests(self) -> None:
        for rev in (self.good, self.broken):
            result = self.check(self.bare_dir, rev)
            self.assertEqual(result.status, egc.PASSED)
            self.assertFalse(result.uses_platform)
            self.assertTrue(all(s.status == egc.PASSED for s in result.stages))

    def test_the_games_own_failing_test_fails_the_check(self) -> None:
        broken_game = self.tmp / "failing-game"
        self.make_game(broken_game, with_platform=False)
        write(broken_game / "tests/own.rs", "#[test]\nfn fails() {\n    assert_eq!(1, 2);\n}\n")
        self.assertEqual(self.check(broken_game, self.good).status, egc.FAILED)

    def test_the_games_lockfile_is_put_back(self) -> None:
        lock = self.game_dir / "Cargo.lock"
        before = lock.read_bytes()
        self.check(self.game_dir, self.good)
        self.assertEqual(lock.read_bytes(), before)

    def test_a_missing_checkout_fails(self) -> None:
        candidate = export(self.platform, self.good, self.tmp / "cand-missing")
        result = egc.check_game(self.game(), self.tmp / "nowhere", candidate, {}, self.tmp, False, None, egc.PLATFORM_URL)
        self.assertEqual(result.status, egc.FAILED)

    def test_a_missing_dump_is_reported_and_can_be_required(self) -> None:
        result = self.check(self.bare_dir, self.good)
        self.assertEqual(result.dump, "absent")
        self.assertEqual(result.status, egc.PASSED)
        self.assertIn("no dump found", result.note)
        self.assertEqual(self.check(self.bare_dir, self.good, require_dumps=True).status, egc.FAILED)

    def test_a_dump_stage_is_skipped_without_the_dump(self) -> None:
        game = egc.Game("bare-game", (egc.Stage("needs dump", ("cargo", "test", "--quiet"), needs_dump=True),))
        candidate = export(self.platform, self.good, self.tmp / "cand-skip")
        result = egc.check_game(game, self.bare_dir, candidate, {}, self.tmp, False, None, egc.PLATFORM_URL)
        self.assertEqual([s.status for s in result.stages], [egc.SKIPPED])
        self.assertEqual(result.status, egc.SKIPPED)

    def test_the_command_line_exits_non_zero_on_a_failure(self) -> None:
        good = export(self.platform, self.good, self.tmp / "cli-good")
        broken = export(self.platform, self.broken, self.tmp / "cli-broken")
        games = {"fixture-game": self.game("fixture-game")}
        old, egc.GAMES = egc.GAMES, games
        self.addCleanup(setattr, egc, "GAMES", old)
        for candidate, expected in ((good, 0), (broken, 1)):
            argv = [str(candidate), "--game", f"fixture-game={self.game_dir}", "--log-dir", str(self.tmp / "cli-logs")]
            with contextlib.redirect_stdout(io.StringIO()) as out:
                code = egc.main(argv)
            self.assertEqual(code, expected, out.getvalue())
            self.assertIn("Result: " + ("PASSED" if expected == 0 else "FAILED"), out.getvalue())

    def test_a_game_with_a_fast_subset_goes_full_when_the_candidate_changes_what_it_pins(self) -> None:
        game = egc.Game("g", (egc.Stage("fast", ("cargo", "check")),), full_stages=(egc.Stage("all", ("cargo", "test")),))
        pins = egc.pinned_platform_crates(self.game_dir)
        self.assertEqual(pins, {"fixture-hw": self.pinned})
        mode = lambda full, pinned, sha: egc.choose_mode(game, full, pinned, sha, self.platform)[0]  # noqa: E731
        self.assertEqual(mode(False, {}, self.good), "fast")  # no pinned platform crate
        self.assertEqual(mode(False, pins, self.pinned), "fast")  # candidate is the pinned code
        self.assertEqual(mode(False, pins, self.good), "full")  # candidate changes the crate
        self.assertEqual(mode(False, pins, None), "full")  # can't tell, so be thorough
        self.assertEqual(mode(True, {}, self.pinned), "full")  # --full
        self.assertIn("fixture-hw", egc.choose_mode(game, False, pins, self.good, self.platform)[1])

    def test_a_game_with_one_suite_is_always_full(self) -> None:
        self.assertEqual(egc.choose_mode(self.game(), False, {}, self.good, self.platform), ("full", ""))

    def test_a_commit_of_this_repository_is_exported(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path, label, sha = egc.resolve_candidate("HEAD", Path(tmp))
            self.assertTrue((path / "README.md").is_file())
            self.assertEqual(len(label), 12)
            self.assertTrue(sha.startswith(label))

    def test_deliberate_changes_are_rendered_for_sfa_definitive(self) -> None:
        changes = egc.GAMES["sfa-definitive"].deliberate_changes
        self.assertTrue(any("59.637405" in c and "0.6%" in c for c in changes), changes)
        result = egc.GameResult(
            "sfa-definitive",
            egc.PASSED,
            Path("."),
            uses_platform=True,
            dump="SFA_ROMPATH",
            deliberate_changes=changes,
        )
        text = egc.render("cand", [result])
        self.assertIn("deliberate change: Runs at CPS-2 board rate", text)


if __name__ == "__main__":
    unittest.main()
