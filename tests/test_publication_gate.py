"""Tests for tools/publication_gate.py. Run from the repository root:

    python -m unittest discover -s tests

Every check has a negative control: a planted violation must be refused.
The tests use throwaway git repositories, a made-up owner and a made-up
denylist, never the real ones.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))

import publication_gate as gate  # noqa: E402

OWNER = "exampleowner"
NOREPLY = f"12345+{OWNER}@users.noreply.github.com"
DENIED = "Zorblax Quentworth"
DENIED_ACCOUNT = "zq-alt-account"

PROVENANCE_EMPTY = "# Provenance\n\n<!-- binary-allowlist-start -->\n<!-- binary-allowlist-end -->\n"


class GateRepo:
    """A throwaway repository whose origin names OWNER."""

    def __init__(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.path = Path(self.tmp.name)
        deny = self.path.parent / f"deny-{self.path.name}.txt"
        deny.write_text(f"# test denylist\n{DENIED}\n{DENIED_ACCOUNT}\n{OWNER}\n", encoding="utf-8")
        self.env = {**os.environ, "IDENTITY_DENYLIST": str(deny),
                    "GIT_AUTHOR_NAME": OWNER, "GIT_AUTHOR_EMAIL": NOREPLY,
                    "GIT_COMMITTER_NAME": OWNER, "GIT_COMMITTER_EMAIL": NOREPLY}
        self.deny = deny
        self.git("init", "-q")
        self.git("remote", "add", "origin", f"https://github.com/{OWNER}/cps-platform.git")
        self.write("PROVENANCE.md", PROVENANCE_EMPTY)

    def close(self) -> None:
        self.tmp.cleanup()
        self.deny.unlink(missing_ok=True)

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.path, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def write(self, rel: str, content: str | bytes) -> None:
        p = self.path / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(content if isinstance(content, bytes) else content.encode("utf-8"))
        self.git("add", rel)

    def staged(self) -> list[str]:
        old = {k: os.environ.get(k) for k in self.env}
        os.environ.update(self.env)
        try:
            return gate.gate_staged(self.path).problems
        finally:
            for k, v in old.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v

    def commit(self, message: str = "test") -> str:
        self.git("commit", "-q", "--no-verify", "-m", message)
        return self.git("rev-parse", "HEAD").strip()

    def commits(self, shas: list[str]) -> list[str]:
        old = os.environ.get("IDENTITY_DENYLIST")
        os.environ["IDENTITY_DENYLIST"] = self.env["IDENTITY_DENYLIST"]
        try:
            return gate.gate_commits(shas, self.path).problems
        finally:
            if old is None:
                os.environ.pop("IDENTITY_DENYLIST", None)
            else:
                os.environ["IDENTITY_DENYLIST"] = old


class Base(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = GateRepo()

    def tearDown(self) -> None:
        self.repo.close()

    def assertRefused(self, problems: list[str], fragment: str) -> None:
        self.assertTrue(any(fragment in p for p in problems), f"expected '{fragment}' in {problems}")


class CleanTests(Base):
    def test_a_clean_commit_passes(self):
        self.repo.write("README.md", "# cps-platform\n\nNothing identifying here.\n")
        self.assertEqual(self.repo.staged(), [])

    def test_the_owners_own_name_and_noreply_are_allowed(self):
        self.repo.write("NOTES.md", f"Owned by {OWNER}, mail {NOREPLY}.\n")
        self.assertEqual(self.repo.staged(), [])


class IdentityTests(Base):
    def test_a_denied_name_in_a_file_is_refused(self):
        self.repo.write("README.md", f"Written by {DENIED.upper()}.\n")
        self.assertRefused(self.repo.staged(), "identifying name")

    def test_a_denied_name_in_a_file_name_is_refused(self):
        self.repo.write(f"docs/notes-{DENIED_ACCOUNT}.md", "text\n")
        self.assertRefused(self.repo.staged(), "file names")

    # The planted values are assembled at run time, so this file itself
    # passes the gate that it tests.
    def test_an_email_address_is_refused(self):
        self.repo.write("README.md", "Contact " + "someone" + "@" + "example.com\n")
        self.assertRefused(self.repo.staged(), "email address")

    def test_a_personal_path_is_refused(self):
        sep = "\\"
        planted = (
            "C:" + sep + "Users" + sep + "someone" + sep + "x",
            "/" + "home" + "/someone/x",
            "/" + "Users" + "/someone/x",
            "c:" + "/users" + "/someone/x",
        )
        for text in planted:
            self.repo.write("README.md", f"see {text}\n")
            self.assertRefused(self.repo.staged(), "personal folder path")

    def test_a_wrong_author_is_refused(self):
        self.repo.env["GIT_AUTHOR_NAME"] = "someone-else"
        self.repo.write("README.md", "text\n")
        self.assertRefused(self.repo.staged(), "author")

    def test_a_non_noreply_committer_is_refused(self):
        self.repo.env["GIT_COMMITTER_EMAIL"] = f"{OWNER}@example.com"
        self.repo.write("README.md", "text\n")
        self.assertRefused(self.repo.staged(), "committer")

    def test_a_denied_name_in_a_commit_message_is_refused(self):
        msg = self.repo.path / "MSG"
        msg.write_text(f"Fix by {DENIED}\n# comment lines are ignored\n", encoding="utf-8")
        old = os.environ.get("IDENTITY_DENYLIST")
        os.environ["IDENTITY_DENYLIST"] = self.repo.env["IDENTITY_DENYLIST"]
        try:
            problems = gate.gate_message(msg, self.repo.path).problems
        finally:
            os.environ.pop("IDENTITY_DENYLIST") if old is None else os.environ.__setitem__("IDENTITY_DENYLIST", old)
        self.assertRefused(problems, "commit message")

    def test_pushed_commits_are_checked_one_by_one(self):
        self.repo.write("README.md", "clean\n")
        good = self.repo.commit("clean")
        self.repo.write("README.md", f"clean\n{DENIED}\n")
        bad = self.repo.commit("adds a name")
        self.assertEqual(self.repo.commits([good]), [])
        self.assertRefused(self.repo.commits([good, bad]), bad[:9])


class GameDataTests(Base):
    def test_a_dump_folder_is_refused(self):
        for folder in ("dumps", "roms", "captures", "extracted"):
            self.repo.write(f"{folder}/x.txt", "text\n")
            self.assertRefused(self.repo.staged(), f"'{folder}/' folder")

    def test_a_game_data_extension_is_refused(self):
        self.repo.write("data/game.zip", "not really a zip\n")
        self.assertRefused(self.repo.staged(), "game-data extension")

    def test_a_binary_file_is_refused_unless_allowed(self):
        self.repo.write("assets/icon.dat", b"\x00\x01\x02binary")
        self.assertRefused(self.repo.staged(), "binary file")
        self.repo.write("PROVENANCE.md", PROVENANCE_EMPTY.replace(
            "<!-- binary-allowlist-end -->", "assets/icon.dat project-drawn icon\n<!-- binary-allowlist-end -->"))
        self.assertEqual(self.repo.staged(), [])


class CrateTests(Base):
    def crate(self, licence_line: str = 'license = "MIT OR Apache-2.0"') -> None:
        self.repo.write("crates/demo/Cargo.toml", f'[package]\nname = "demo"\n{licence_line}\n')
        self.repo.write("crates/demo/src/lib.rs", "pub fn f() {}\n")

    def provenance(self, body: str) -> None:
        self.repo.write("PROVENANCE.md", "# Provenance\n\n## demo\n\n" + body + "\n" + PROVENANCE_EMPTY)

    def test_a_crate_without_provenance_is_refused(self):
        self.crate()
        self.assertRefused(self.repo.staged(), "no provenance section")

    def test_a_crate_without_a_checked_line_is_refused(self):
        self.crate()
        self.provenance("- Origin: written here\n")
        self.assertRefused(self.repo.staged(), "no 'Checked:' line")

    def test_a_crate_with_another_licence_is_refused(self):
        self.crate('license = "GPL-2.0-or-later"')
        self.provenance("- Checked: 2026-12-01\n")
        self.assertRefused(self.repo.staged(), "licence is 'GPL-2.0-or-later'")

    def test_a_recorded_licence_exception_passes(self):
        self.crate('license = "MPL-2.0"')
        self.provenance("- Checked: 2026-12-01\n- Licence exception: MPL-2.0, wraps librashader\n")
        self.assertEqual(self.repo.staged(), [])

    def test_a_checked_crate_passes(self):
        self.crate()
        self.provenance("- Checked: 2026-12-01\n- Origin: written here\n- Ported code: none\n- Dump data: none\n")
        self.assertEqual(self.repo.staged(), [])

    def test_a_workspace_licence_is_honoured(self):
        self.repo.write("Cargo.toml", '[workspace]\nmembers = ["crates/demo"]\n\n[workspace.package]\nlicense = "MIT OR Apache-2.0"\n')
        self.crate("license.workspace = true")
        self.provenance("- Checked: 2026-12-01\n")
        self.assertEqual(self.repo.staged(), [])


class FailsLoudlyTests(Base):
    def test_a_missing_denylist_stops_the_gate(self):
        self.repo.env["IDENTITY_DENYLIST"] = str(self.repo.path / "missing.txt")
        self.repo.write("README.md", "text\n")
        with self.assertRaises(SystemExit):
            self.repo.staged()


if __name__ == "__main__":
    unittest.main()
