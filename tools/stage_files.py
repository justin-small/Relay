#!/usr/bin/env python3
"""Copy the files the server reads at run time into a package (#664): the pages' templates and static files (core's and
each module's), config.example.json, blocklist.txt and the third-party notices. No Python source goes in.

  python tools/stage_files.py --dest desktop/src-tauri/relay-files    the desktop app's resources
  python tools/stage_files.py --dest staged/relay                     a server archive
"""
from __future__ import annotations

import argparse
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PARTS = ("templates", "static")
BESIDE = ("config.example.json", "blocklist.txt")
NOTICES = ("native/relay-bus/THIRD-PARTY-NOTICES.md", "native/relay-ndi/THIRD-PARTY-NOTICES.md",
           "native/modules/audio_mixers/THIRD-PARTY-NOTICES.md")
SKIP = shutil.ignore_patterns("__pycache__", "*.py", "*.pyc", ".DS_Store")


def stage(dest: Path, root: Path = ROOT) -> None:
    app, out = root / "app", dest / "app"
    shutil.rmtree(out, ignore_errors=True)
    folders = [app / p for p in PARTS] + [m / p for m in sorted((app / "modules").iterdir()) for p in PARTS]
    for folder in folders:
        if folder.is_dir():
            shutil.copytree(folder, out / folder.relative_to(app), ignore=SKIP)
    for name in BESIDE:
        shutil.copyfile(root / name, dest / name)
    # The credits some licences ask a product to carry (IJG's, for one).
    notices = "\n".join((root / n).read_text(encoding="utf-8") for n in NOTICES)
    (dest / "THIRD-PARTY-NOTICES.md").write_text(notices, encoding="utf-8")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--dest", required=True, type=Path, help="folder to put app/ and the two files in")
    dest = ap.parse_args().dest
    dest.mkdir(parents=True, exist_ok=True)
    stage(dest)
    print(f"the server's files -> {dest}")


if __name__ == "__main__":
    main()
