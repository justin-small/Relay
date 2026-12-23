"""A module's guide link opens a README heading that exists (BLD-23).

Reads the files only. Offline. Run: .venv/bin/python tests/test_guide_links.py
"""
import os
import re
import sys
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from _harness import check, done, eq  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
README = "https://github.com/justin-small/relay#"


def anchors(text: str) -> set[str]:
    """The anchors GitHub gives a Markdown file's headings; a `#` line inside a code block is not one."""
    found: set[str] = set()
    fenced = False
    for line in text.splitlines():
        if line.startswith("```"):
            fenced = not fenced
        elif not fenced and (heading := re.match(r"#{1,6} +(.+?)\s*$", line)):
            found.add(re.sub(r"[^\w\- ]", "", heading.group(1).lower()).replace(" ", "-"))
    return found


have = anchors((ROOT / "README.md").read_text(encoding="utf-8"))
links: dict[str, str] = {}
for lib in sorted((ROOT / "native" / "modules").glob("*/src/lib.rs")):
    for url in re.findall(r'\bguide: "([^"]*)"', lib.read_text(encoding="utf-8")):
        if url.startswith(README):
            links[lib.parts[-3]] = url.removeprefix(README)

check("the manifests' README links were found", len(links) > 20, len(links))
eq("every module's guide link names a README heading", {m: a for m, a in links.items() if a not in have}, {})
done()
