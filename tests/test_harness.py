"""The harness cannot be talked into passing: no checks is a failure, and a skip does not hide an earlier failure.

Run: .venv/bin/python tests/test_harness.py
"""
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from _harness import done, eq, raised, section  # noqa: E402


def exit_of(body: str) -> int:
    script = f"import sys; sys.path.insert(0, {str(HERE)!r})\nfrom _harness import check, done, skip\n{body}"
    return subprocess.run([sys.executable, "-c", script], capture_output=True, timeout=30, check=False).returncode


with section("done()"):
    eq("a script that checked nothing fails", exit_of("done()"), 1)
    eq("a passing check passes", exit_of("check('x', True)\ndone()"), 0)
    eq("a failing check fails", exit_of("check('x', False)\ndone()"), 1)

with section("skip()"):
    eq("a plain skip passes", exit_of("skip('no tool')"), 0)
    eq("a skip after a failure fails", exit_of("check('x', False)\nskip('no tool')"), 1)

with section("raised(), which every ratchet's --rebaseline asks"):
    eq("a higher count is refused", raised({"a": 2}, {"a": 1}), ["a: 1 -> 2"])
    eq("a new file is refused", raised({"b": 1}, {"a": 1}), ["b: 0 -> 1"])
    eq("lower or equal is allowed", raised({"a": 1}, {"a": 2, "b": 1}), [])
    eq("counts of several kinds", raised({"a": {"font": 2, "colour": 0}}, {"a": {"font": 1, "colour": 5}}),
       ["a font: 1 -> 2"])

done()
