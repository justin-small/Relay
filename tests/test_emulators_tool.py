"""tools/emulators.py (#967): every emulator is pinned to a commit, and fetching takes that commit and runs nothing."""
from __future__ import annotations

import re
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
from _harness import check, done, eq, section, skip, tmpdir  # noqa: E402
import emulators  # noqa: E402

if shutil.which("git") is None:
    skip("git is not installed")

with section("the list"):
    for name, emulator in emulators.EMULATORS.items():
        check(f"{name} is pinned to a whole commit", bool(re.fullmatch(r"[0-9a-f]{40}", emulator.commit)))
        check(f"{name} is fetched over https", emulator.repo.startswith("https://github.com/"))
    ignored = (emulators.ROOT / ".gitignore").read_text(encoding="utf-8")
    check("what is fetched is never committed", "/.emulators/" in ignored.splitlines())

with section("fetching"):
    root = Path(tmpdir())
    theirs = root / "theirs"
    theirs.mkdir()

    def git(*args: str) -> str:
        who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"]
        return subprocess.run(["git", *who, *args], cwd=theirs, check=True, capture_output=True, text=True, timeout=5).stdout.strip()

    git("init", "--quiet")
    (theirs / "a").write_text("pinned", encoding="utf-8")
    git("add", "a")
    git("commit", "--quiet", "-m", "one")
    pinned = git("rev-parse", "HEAD")
    (theirs / "a").write_text("newer", encoding="utf-8")
    git("commit", "--quiet", "-am", "two")
    spec = emulators.Emulator(str(theirs), pinned, "MIT", "")
    into = emulators.fetch("toy", spec, root / "mine")
    eq("the pinned commit is what arrives, not the newest", (into / "a").read_text(encoding="utf-8"), "pinned")
    (into / "a").write_text("edited", encoding="utf-8")
    emulators.fetch("toy", spec, root / "mine")
    eq("fetching again puts the files back", (into / "a").read_text(encoding="utf-8"), "pinned")

done()
