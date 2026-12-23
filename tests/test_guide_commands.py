"""Every command and tools/ path the user guide names exists (#1099, REL-18).

Reads the files only. Offline. Run: .venv/bin/python tests/test_guide_commands.py
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, section  # noqa: E402

guide = {p.name: p.read_text(encoding="utf-8") for p in sorted((ROOT / "docs" / "guide" / "src").glob("*.md"))}
cli = (ROOT / "native" / "relay-server" / "src" / "cli.rs").read_text(encoding="utf-8")

section("tools/ paths")
for name, text in guide.items():
    for path in sorted(set(re.findall(r"\btools/[\w./-]*\w", text))):
        check(f"{name}: {path} exists", (ROOT / path).exists())

section("programs and their options")
for name, text in guide.items():
    # The program directly followed by an option, then the rest of that command up to the closing backtick.
    for program, arguments in sorted(set(re.findall(r"\brelay(-server|-desktop)?(?:\.exe\"?)? +(--[a-z][^`\n]*)", text))):
        check(f"{name}: relay{program} is a program that is shipped", program != "")
        for option in re.findall(r"(?<![\w-])--[a-z][a-z-]+", arguments):
            check(f"{name}: relay{program} takes {option}", f'"{option}"' in cli)

done()
