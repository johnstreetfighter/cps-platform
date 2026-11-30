"""The publication gate: what may enter this public repository.

Usage (the hooks in .githooks/ call it):
    python tools/publication_gate.py staged           # pre-commit: the index
    python tools/publication_gate.py message FILE     # commit-msg
    python tools/publication_gate.py push             # pre-push: reads the refs on stdin
    python tools/publication_gate.py commits A..B     # any range of commits
    python tools/publication_gate.py tree             # the whole working tree

It refuses:
- a commit whose author or committer is not the repository owner's GitHub
  noreply identity;
- an identifying name (from the denylist outside the repository), an email
  address other than the owner's noreply, or a personal folder path, in a
  file name, an added line or a commit message;
- a file under a dump or capture folder, a file with a game-data extension,
  or a binary file not listed in PROVENANCE.md's allowlist;
- a crate under crates/ with no provenance section, no `Checked:` line, or
  a licence other than MIT OR Apache-2.0 without a recorded exception.

Every failure prints what and where, and exits 1. Any unexpected error also
exits non-zero: the gate never passes because it could not look.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

LICENCE = "MIT OR Apache-2.0"
DATA_DIRS = {"dumps", "roms", "captures", "extracted"}
DATA_EXTENSIONS = {
    ".zip", ".7z", ".rar", ".rom", ".bin", ".nsp", ".xci", ".iso", ".chd",
    ".cue", ".gdi", ".wav", ".ogg", ".mp3", ".flac", ".pcm", ".bgra", ".raw",
}
EMAIL = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
USER_PATH = re.compile(r"(?i)(\b[a-z]:[\\/]+users[\\/]+[^\\/\s\"'`]+|/(?:home|Users)/[^/\s\"'`]+)")


@dataclass
class Report:
    problems: list[str] = field(default_factory=list)

    def add(self, where: str, what: str) -> None:
        self.problems.append(f"{where}: {what}")


def git(*args: str, cwd: Path | None = None, text: bool = True):
    out = subprocess.run(["git", *args], cwd=cwd, capture_output=True, check=True)
    return out.stdout.decode("utf-8", "replace") if text else out.stdout


def repo_owner(cwd: Path | None = None) -> str:
    owner = os.environ.get("CPS_PLATFORM_OWNER")
    if owner:
        return owner
    url = git("remote", "get-url", "origin", cwd=cwd).strip()
    m = re.search(r"github\.com[:/]([^/]+)/", url)
    if not m:
        raise SystemExit(f"publication gate: cannot tell the repository owner from origin '{url}'")
    return m.group(1)


def deny_terms(owner: str) -> list[str]:
    path = Path(os.environ.get("IDENTITY_DENYLIST", Path.home() / ".config/git/identity-denylist.txt"))
    if not path.is_file():
        raise SystemExit(f"publication gate: denylist not found at {path}; create it before committing")
    terms = []
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        term = line.strip()
        if term and not term.startswith("#") and term.lower() != owner.lower():
            terms.append(term)
    if not terms:
        raise SystemExit(f"publication gate: denylist at {path} is empty")
    return terms


def noreply(owner: str) -> re.Pattern:
    return re.compile(r"^(\d+\+)?" + re.escape(owner) + r"@users\.noreply\.github\.com$", re.I)


def scan_text(report: Report, where: str, text: str, terms: list[str], owner: str) -> None:
    """Identity check over text: denied names, emails other than the owner's noreply, personal paths."""
    allowed = noreply(owner)
    for n, line in enumerate(text.splitlines(), 1):
        low = line.lower()
        for term in terms:
            if term.lower() in low:
                report.add(f"{where}:{n}", "identifying name from the denylist")
                break
        for email in EMAIL.findall(line):
            if not allowed.match(email):
                report.add(f"{where}:{n}", f"email address '{email}'")
        if USER_PATH.search(line):
            report.add(f"{where}:{n}", "personal folder path")


def check_ident(report: Report, who: str, name: str, email: str, owner: str) -> None:
    if name != owner or not noreply(owner).match(email):
        report.add(who, f"is '{name} <{email}>', expected '{owner}' with its GitHub noreply address")


def binary_allowlist(provenance: str) -> set[str]:
    m = re.search(r"<!-- binary-allowlist-start -->(.*?)<!-- binary-allowlist-end -->", provenance, re.S)
    if not m:
        return set()
    return {line.split()[0] for line in m.group(1).splitlines() if line.strip()}


def check_file(report: Report, path: str, data: bytes | None, allow: set[str]) -> None:
    """Game-data rules for one added or changed file (data is None for a deletion)."""
    if data is None:
        return
    parts = path.replace("\\", "/").split("/")
    if parts[0] in DATA_DIRS:
        report.add(path, f"file under the '{parts[0]}/' folder, which holds game data")
    if Path(path).suffix.lower() in DATA_EXTENSIONS:
        report.add(path, f"'{Path(path).suffix}' is a game-data extension")
    if b"\0" in data[:8000] and path not in allow:
        report.add(path, "binary file not listed in PROVENANCE.md's allowlist")


def provenance_sections(provenance: str) -> dict[str, str]:
    sections, name, body = {}, None, []
    for line in provenance.splitlines():
        m = re.match(r"^## (\S+)\s*$", line)
        if m:
            if name:
                sections[name] = "\n".join(body)
            name, body = m.group(1), []
        elif name:
            body.append(line)
    if name:
        sections[name] = "\n".join(body)
    return sections


def check_crates(report: Report, files: dict[str, bytes]) -> None:
    """Crate rules over a whole tree: provenance section with Checked:, and the licence."""
    provenance = files.get("PROVENANCE.md", b"").decode("utf-8", "replace")
    sections = provenance_sections(provenance)
    root = files.get("Cargo.toml", b"").decode("utf-8", "replace")
    workspace_licence = re.search(r'(?ms)^\[workspace\.package\].*?^license\s*=\s*"([^"]+)"', root)
    crates = sorted({p.split("/")[1] for p in files if p.startswith("crates/") and p.count("/") >= 2})
    for crate in crates:
        section = sections.get(crate)
        if section is None:
            report.add(f"crates/{crate}", "no provenance section in PROVENANCE.md")
            continue
        if not re.search(r"(?m)^- Checked:\s*\S", section):
            report.add(f"crates/{crate}", "provenance section has no 'Checked:' line")
        manifest = files.get(f"crates/{crate}/Cargo.toml", b"").decode("utf-8", "replace")
        m = re.search(r'(?m)^license\s*=\s*"([^"]+)"', manifest)
        if m:
            licence = m.group(1)
        elif re.search(r"(?m)^license\.workspace\s*=\s*true", manifest) and workspace_licence:
            licence = workspace_licence.group(1)
        else:
            licence = None
        if licence != LICENCE and not re.search(r"(?m)^- Licence exception:\s*\S", section):
            report.add(f"crates/{crate}", f"licence is {licence!r}, not {LICENCE!r}, and no exception is recorded")


def tree_files(rev: str | None, cwd: Path | None = None) -> dict[str, bytes]:
    """Every file in a commit (rev) or in the index (None)."""
    if rev is None:
        names = git("ls-files", "-z", cwd=cwd).split("\0")
        return {n: git("show", f":{n}", cwd=cwd, text=False) for n in names if n}
    names = git("ls-tree", "-r", "-z", "--name-only", rev, cwd=cwd).split("\0")
    return {n: git("show", f"{rev}:{n}", cwd=cwd, text=False) for n in names if n}


def check_change(report: Report, label: str, names: list[str], diff: str, files: dict[str, bytes],
                 terms: list[str], owner: str) -> None:
    allow = binary_allowlist(files.get("PROVENANCE.md", b"").decode("utf-8", "replace"))
    scan_text(report, f"{label} file names", "\n".join(names), terms, owner)
    added = "\n".join(l[1:] for l in diff.splitlines() if l.startswith("+") and not l.startswith("+++"))
    scan_text(report, f"{label} added lines", added, terms, owner)
    for name in names:
        check_file(report, name, files.get(name), allow)
    check_crates(report, files)


def gate_staged(cwd: Path | None = None) -> Report:
    report, owner = Report(), repo_owner(cwd)
    terms = deny_terms(owner)
    for who, var in (("author", "GIT_AUTHOR_IDENT"), ("committer", "GIT_COMMITTER_IDENT")):
        ident = git("var", var, cwd=cwd).strip()
        m = re.match(r"^(.*) <([^>]*)>", ident)
        check_ident(report, who, m.group(1), m.group(2), owner)
    names = [n for n in git("diff", "--cached", "--name-only", "-z", cwd=cwd).split("\0") if n]
    diff = git("diff", "--cached", "-U0", "--no-color", cwd=cwd)
    check_change(report, "staged", names, diff, tree_files(None, cwd), terms, owner)
    return report


def gate_message(path: Path, cwd: Path | None = None) -> Report:
    report, owner = Report(), repo_owner(cwd)
    text = "\n".join(l for l in path.read_text(encoding="utf-8").splitlines() if not l.startswith("#"))
    scan_text(report, "commit message", text, deny_terms(owner), owner)
    return report


def gate_commits(shas: list[str], cwd: Path | None = None) -> Report:
    report, owner = Report(), repo_owner(cwd)
    terms = deny_terms(owner)
    for sha in shas:
        short = sha[:9]
        an, ae, cn, ce = git("show", "-s", "--format=%an%x00%ae%x00%cn%x00%ce", sha, cwd=cwd).strip().split("\0")
        check_ident(report, f"author of {short}", an, ae, owner)
        check_ident(report, f"committer of {short}", cn, ce, owner)
        scan_text(report, f"message of {short}", git("show", "-s", "--format=%B", sha, cwd=cwd), terms, owner)
        names = [n for n in git("show", "--format=", "--name-only", "-z", sha, cwd=cwd).split("\0") if n]
        diff = git("show", "--format=", "-U0", "--no-color", sha, cwd=cwd)
        check_change(report, short, names, diff, tree_files(sha, cwd), terms, owner)
    return report


def gate_tree(cwd: Path | None = None) -> Report:
    report, owner = Report(), repo_owner(cwd)
    terms = deny_terms(owner)
    files = tree_files(None, cwd)
    allow = binary_allowlist(files.get("PROVENANCE.md", b"").decode("utf-8", "replace"))
    scan_text(report, "file names", "\n".join(files), terms, owner)
    for name, data in files.items():
        if b"\0" not in data[:8000]:
            scan_text(report, name, data.decode("utf-8", "replace"), terms, owner)
        check_file(report, name, data, allow)
    check_crates(report, files)
    return report


def push_shas(stdin: str, cwd: Path | None = None) -> list[str]:
    zero = "0" * 40
    shas = []
    for line in stdin.splitlines():
        parts = line.split()
        if len(parts) != 4 or parts[1] == zero:
            continue
        _, local, _, remote = parts
        if remote == zero:
            out = git("rev-list", "--reverse", local, "--not", "--remotes=origin", cwd=cwd)
        else:
            out = git("rev-list", "--reverse", f"{remote}..{local}", cwd=cwd)
        shas += out.split()
    return shas


def main(argv: list[str]) -> int:
    if not argv:
        print(__doc__)
        return 2
    mode = argv[0]
    if mode == "staged":
        report = gate_staged()
    elif mode == "message" and len(argv) == 2:
        report = gate_message(Path(argv[1]))
    elif mode == "push":
        report = gate_commits(push_shas(sys.stdin.read()))
    elif mode == "commits" and len(argv) == 2:
        report = gate_commits(git("rev-list", "--reverse", argv[1]).split())
    elif mode == "tree":
        report = gate_tree()
    else:
        print(__doc__)
        return 2
    if report.problems:
        print("publication gate: refused", file=sys.stderr)
        for p in report.problems:
            print(f"  {p}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
