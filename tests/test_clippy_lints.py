"""One Clippy lint set for all the Rust: native/Cargo.toml [workspace.lints], taken by every crate there.

Fails when:

* a crate under native/ (other than the fuzz crates, which are workspaces of their own) does not say
  `[lints] workspace = true`, so it would be linted by a different set;
* desktop/src-tauri, a workspace of its own, has a lint table that differs from native's, or a clippy.toml that differs.

Run: .venv/bin/python tests/test_clippy_lints.py
"""
import os
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NATIVE = ROOT / "native"
DESKTOP = ROOT / "desktop" / "src-tauri"

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from _harness import eq, done, section  # noqa: E402


def manifest(path: Path) -> dict:
    return tomllib.loads(path.read_text())


def crates() -> list[Path]:
    found = []
    for path in sorted(NATIVE.rglob("Cargo.toml")):
        parts = path.relative_to(NATIVE).parts
        if "target" in parts or "fuzz" in parts or parts == ("Cargo.toml",):
            continue
        found.append(path)
    return found


with section("every crate in native/ takes the workspace's lints"):
    found = crates()
    eq("the crates were found", len(found) > 30, True)
    for path in found:
        eq(f"{path.relative_to(ROOT)} has [lints] workspace = true", manifest(path).get("lints"), {"workspace": True})

with section("the desktop app's lints are the workspace's"):
    want = manifest(NATIVE / "Cargo.toml")["workspace"]["lints"]
    eq("desktop/src-tauri/Cargo.toml [lints]", manifest(DESKTOP / "Cargo.toml").get("lints"), want)
    eq("desktop/src-tauri/clippy.toml", (DESKTOP / "clippy.toml").read_text(), (NATIVE / "clippy.toml").read_text())

with section("shipped code may not call expect()"):
    command = "cargo clippy --locked --lib --bins --workspace -- -D warnings -D clippy::expect_used"
    eq("CI runs the pass", command in (ROOT / ".github" / "workflows" / "tests.yml").read_text(), True)
    eq("run_all.py runs the pass", '"-D", "clippy::expect_used"' in (ROOT / "tests" / "run_all.py").read_text(), True)
    attribute = "#![cfg_attr(not(test), warn(clippy::expect_used))]"
    eq("the desktop app denies it", attribute in (DESKTOP / "src" / "main.rs").read_text(), True)

done()
