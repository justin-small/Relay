"""What an install carries over from the Python server to the Rust one (#664): a backup the app made restores with
`relay-server --restore-backup`, and `--reset-owner` makes an Owner in the database the app built.

The prompts read the terminal, not stdin, so the two commands that ask for something are driven through a pty (not on
Windows). It goes with the app (#665), once no install has a backup the app wrote.
"""
from __future__ import annotations

import os
import select
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from _harness import check, done, eq, section, tmpdir  # noqa: E402
from _live import build_server, skip_without_server  # noqa: E402

skip_without_server()

HOME = tmpdir("relay-cutover-")
os.environ.update(RELAY_HOME=HOME, RELAY_CONFIG=str(Path(HOME, "config.json")), RELAY_KEY_STORE="file")
os.environ.pop("RELAY_DB_BACKUPS", None)

from app import backup, db, users  # noqa: E402

BINARY = build_server()
PASSWORD = f"pw-{os.getpid()}-" * 2          # made at run time, so no password is written in the source
PASSPHRASE = f"phrase-{os.getpid()}-" * 2
Path(HOME, "config.json").write_text("{}", encoding="utf-8")


def env_for(home: str) -> dict:
    return {**os.environ, "RELAY_HOME": home, "RELAY_CONFIG": str(Path(home, "config.json"))}


def run(home: str, *args: str):
    return subprocess.run([str(BINARY), *args], env=env_for(home), capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, timeout=5)


def at_a_terminal(home: str, args: list[str], answers: list[tuple[str, str]]) -> tuple[int, str]:
    """Run the server with a terminal of its own, answering each prompt as it appears. Returns its exit code and output."""
    import pty
    import termios
    pid, fd = pty.fork()
    if pid == 0:
        os.execve(str(BINARY), [str(BINARY), *args], env_for(home))
    said, seen, left = b"", 0, list(answers)
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        # The prompt is written just before echo goes off: an answer typed in between would show on the screen.
        if left and left[0][0].encode() in said[seen:] and not termios.tcgetattr(fd)[3] & termios.ECHO:
            seen = len(said)
            os.write(fd, (left.pop(0)[1] + "\n").encode())
        if not select.select([fd], [], [], 0.01)[0]:
            continue
        try:
            got = os.read(fd, 4096)
        except OSError:          # Linux says the program has gone this way
            break
        if not got:
            break
        said += got
    else:
        os.kill(pid, 9)
    os.close(fd)
    return os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]), said.decode("utf-8", "replace")


def usernames(path: Path) -> list[str]:
    con = sqlite3.connect(path)
    try:
        return [r[0] for r in con.execute("select username from users order by id")]
    finally:
        con.close()


made = None
with section("a backup the app made"):
    db.init()
    users.create("kept", "Kept", "owner", PASSWORD, temporary=False)
    made = db.backup(passphrase_key=backup.passphrase_setting(PASSPHRASE))
    check("the app wrote an encrypted backup", made is not None and made.read_bytes().startswith(b"RELAYBK1\n"))

with section("restores on the computer that made it"):
    to = Path(HOME, "restored.db")
    got = run(HOME, "--restore-backup", str(made), "--to", str(to))
    eq("exit", got.returncode, 0)
    check("it says where", "Restored" in got.stdout and "restored.db" in got.stdout, got.stdout + got.stderr)
    eq("the account is there", usernames(to), ["kept"])

other = tmpdir("relay-cutover-other-")
Path(other, "config.json").write_text("{}", encoding="utf-8")

with section("and elsewhere only with the passphrase"):
    to = Path(other, "restored.db")
    got = run(other, "--restore-backup", str(made), "--to", str(to))
    eq("exit without it", got.returncode, 1)
    check("it asks for the passphrase", "Give the backup passphrase" in got.stderr, got.stderr)
    check("nothing was written", not to.exists())
    if os.name != "nt":
        code, said = at_a_terminal(other, ["--restore-backup", str(made), "--passphrase", "--to", str(to)],
                                   [("Backup passphrase:", PASSPHRASE)])
        eq("exit with it", code, 0)
        check("the passphrase is not echoed", PASSPHRASE not in said)
        eq("the account is there", usernames(to), ["kept"])

if os.name != "nt":
    # The app cannot read the Argon2id hash, so signing in with it is checked in native/relay-server/tests/cutover.rs.
    with section("--reset-owner makes an Owner in the app's database"):
        db.close()
        code, said = at_a_terminal(HOME, ["--reset-owner", "rescue"],
                                   [("New password", PASSWORD), ("Again:", PASSWORD)])
        eq("exit", code, 0)
        check("it says so", "Owner 'rescue' is ready" in said, said)
        check("the password is not echoed", PASSWORD not in said)
        db.init()
        rescued = users.get_by_username("rescue")
        eq("an enabled owner", (rescued.role, rescued.disabled), ("owner", False))

    with section("two different passwords change nothing"):
        code, said = at_a_terminal(HOME, ["--reset-owner", "nobody"],
                                   [("New password", PASSWORD), ("Again:", PASSWORD + "x")])
        eq("exit", code, 1)
        check("it says why", "do not match" in said, said)
        eq("no account", users.get_by_username("nobody"), None)

with section("a command with nothing to act on says how to use it"):
    for args in (["--reset-owner"], ["--restore-backup"], ["--restore-backup", "--passphrase"]):
        got = run(HOME, *args)
        eq(" ".join(args), (got.returncode, got.stderr.startswith("usage: ")), (2, True))

with section("what a package carries beside the server"):
    from tools import stage_files
    staged = Path(tmpdir("relay-staged-"))
    stage_files.stage(staged)
    files = [p for p in staged.rglob("*") if p.is_file()]
    check("pages and example config", (staged / "app/templates").is_dir() and (staged / "config.example.json").is_file())
    check("a module's pages too", any("modules" in p.parts for p in files))
    eq("no Python", [str(p) for p in files if p.suffix in (".py", ".pyc")], [])
    check("the Independent JPEG Group is credited",
          "Independent JPEG Group" in (staged / "THIRD-PARTY-NOTICES.md").read_text(encoding="utf-8"))

db.close()
done()
