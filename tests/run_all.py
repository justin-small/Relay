"""Run every test script at once and report every failure, not just the first.

    python tests/run_all.py                 # the whole suite, one process per file, several at a time
    python tests/run_all.py -k crew prefs   # only files whose name contains one of these
    python tests/run_all.py --junit out.xml # a JUnit report, one test case per file

It first lints the native/ workspace with `cargo clippy -D warnings`, as CI does (`--no-clippy` skips it where another
job already lints), and builds `relay-server`, which the live tests drive. Both need Rust.

Each file runs in its own process with its own temp folder (TMPDIR), removed afterwards, so nothing a test
leaves behind piles up. A file passes when it exits 0; one that prints the _harness skip line is skipped.
Exit status is 1 if any file failed.
"""
from __future__ import annotations

import argparse
import concurrent.futures as cf
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from xml.sax.saxutils import escape

TESTS = Path(__file__).resolve().parent
ROOT = TESTS.parent
SKIP_MARK = "SKIPPED:"


def scripts() -> list[Path]:
    return sorted(TESTS.glob("test_*.py"))


def run(path: Path, timeout: float) -> dict:
    tmp = tempfile.mkdtemp(prefix=f"relay-{path.stem}-")
    env = dict(os.environ, TMPDIR=tmp, TEMP=tmp, TMP=tmp, PYTHONUNBUFFERED="1")
    env.setdefault("RELAY_KEY_STORE", "file")      # never the developer's Keychain
    start = time.monotonic()
    try:
        proc = subprocess.run([sys.executable, str(path)], cwd=ROOT, env=env, capture_output=True, text=True,
                              timeout=timeout, encoding="utf-8", errors="replace")
        code, out = proc.returncode, proc.stdout + proc.stderr
    except subprocess.TimeoutExpired as e:
        code = -1
        out = (e.stdout or "") if isinstance(e.stdout, str) else (e.stdout or b"").decode(errors="replace")
        out += f"\n(timed out after {timeout:.0f}s)"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    skipped = code == 0 and any(line.startswith(SKIP_MARK) for line in out.splitlines())
    return {"path": path, "code": code, "out": out, "secs": time.monotonic() - start, "skipped": skipped}


def junit(results: list[dict], dest: str) -> None:
    cases = []
    for r in results:
        name = escape(r["path"].name, {'"': "&quot;"})
        body = f'<skipped message="{escape(r["out"].strip().splitlines()[-1] if r["out"].strip() else "")}"/>' \
            if r["skipped"] else (f'<failure message="exit {r["code"]}">{escape(r["out"])}</failure>' if r["code"] else "")
        cases.append(f'  <testcase classname="tests" name="{name}" time="{r["secs"]:.2f}">{body}</testcase>')
    failed = sum(1 for r in results if r["code"])
    Path(dest).write_text(f'<?xml version="1.0" encoding="utf-8"?>\n<testsuite name="relay" tests="{len(results)}" '
                          f'failures="{failed}">\n' + "\n".join(cases) + "\n</testsuite>\n", encoding="utf-8")


def cargo(*args: str) -> bool:
    return subprocess.run(["cargo", *args], cwd=ROOT / "native").returncode == 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("-k", nargs="*", default=[], help="only files whose name contains one of these")
    ap.add_argument("-j", type=int, default=min(8, os.cpu_count() or 2), help="files at a time (default: up to 8)")
    ap.add_argument("--no-clippy", action="store_true", help="do not lint native/ first")
    ap.add_argument("--junit", metavar="FILE", help="write a JUnit XML report")
    ap.add_argument("--timeout", type=float, default=300, help="seconds per file (default 300)")
    ap.add_argument("-v", action="store_true", help="print every file's output, not only failures")
    args = ap.parse_args(argv)

    todo = [p for p in scripts() if not args.k or any(k in p.name for k in args.k)]
    if not todo:
        print("no test files match")
        return 1
    # CI runs clippy on the Rust workspace under native/ (#652) with warnings as errors, and the tests alone do not: run it here so a push does not fail on it.
    # The second pass is shipped code only (test helpers may `expect`).
    if not args.no_clippy and not (
            cargo("clippy", "--locked", "--all-targets", "--workspace", "--", "-D", "warnings")
            and cargo("clippy", "--locked", "--lib", "--bins", "--workspace", "--", "-D", "warnings", "-D", "clippy::expect_used")):
        print("cargo clippy found problems in native/; see above.")
        return 1
    # Built once here: a cold build inside a test file takes most of its time limit and starves the files beside it.
    # The relay-mock example and the server are built apart, as the test files build them: in one command the example's
    # dev-dependencies switch extra features on, so each file's own `cargo build -p relay-server` compiled it all again,
    # behind cargo's lock, past the 300 s limit.
    if shutil.which("cargo") and not (
            cargo("build", "--locked", "-p", "relay-server", "--example", "relay-mock")
            and cargo("build", "--locked", "-p", "relay-server")):
        print("relay-server does not build; see above.")
        return 1
    results = []

    def report(r):
        results.append(r)
        state = "skip" if r["skipped"] else ("ok  " if r["code"] == 0 else "FAIL")
        print(f"{state} {r['secs']:6.1f}s  {r['path'].relative_to(ROOT)}", flush=True)
        if args.v or r["code"]:
            print("\n".join("    " + line for line in r["out"].rstrip().splitlines()), flush=True)

    with cf.ThreadPoolExecutor(max_workers=max(1, args.j)) as pool:
        for fut in cf.as_completed([pool.submit(run, p, args.timeout) for p in todo]):
            report(fut.result())

    results.sort(key=lambda r: r["path"].name)
    if args.junit:
        junit(results, args.junit)
    failed = [r for r in results if r["code"]]
    skipped = [r for r in results if r["skipped"]]
    print(f"\n{len(results)} files: {len(results) - len(failed) - len(skipped)} passed, "
          f"{len(skipped)} skipped, {len(failed)} failed")
    for r in skipped:
        reason = next((ln for ln in r["out"].splitlines() if ln.startswith(SKIP_MARK)), "")
        print(f"  skipped {r['path'].relative_to(ROOT)}  {reason[len(SKIP_MARK):].strip()}")
    for r in failed:
        print(f"  FAILED  {r['path'].relative_to(ROOT)}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
