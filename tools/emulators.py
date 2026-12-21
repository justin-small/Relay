#!/usr/bin/env python3
"""Fetch and start device emulators that other people wrote (#967), to check Relay and relay-mock against them.

    python3 tools/emulators.py list
    python3 tools/emulators.py fetch x32        # clone the pinned commit into .emulators/x32; runs none of it
    python3 tools/emulators.py start x32        # run it (asks first: it is other people's code)

Read an emulator before you start it. The commits are pinned here, so what you read is what runs; to move a pin, read the
new commit and change it in this file. What an emulator needs to build or run (Go, Node, Yarn) is not installed for you,
and its own package managers download its dependencies when you start it.
"""
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / ".emulators"


@dataclass(frozen=True)
class Emulator:
    repo: str
    commit: str
    licence: str
    relay: str  # what to enter in Relay, or what to try
    steps: tuple[tuple[str, ...], ...] = field(default=())  # run in the clone, in order; the last one is the emulator
    submodules: bool = False
    env: tuple[tuple[str, str], ...] = field(default=())  # added to the steps' environment


EMULATORS = {
    "x32": Emulator(
        "https://github.com/DavidAlmeida23/x32-mixer-emulator", "8823aa82c0fae9cb87cef9c5a335a7621a1609b2", "GPL-3.0",
        "Audio mixers: an X32 desk at 127.0.0.1 (UDP 10023). Nothing is saved between runs.",
        (("{python}", "-m", "x32emu", "--host", "127.0.0.1", "--state", "", "-v"),)),
    "tabula": Emulator(
        "https://github.com/yoda-jm/tabula", "83f1572c552a1ed2599709965d40a8f60d1ce702", "none stated",
        "Audio mixers: an X32 desk at 127.0.0.1. Its page on port 8032 lists what it did not understand.",
        (("go", "run", "./cmd/tabula-emu", "-listen", "127.0.0.1:10023", "-scene", "testdata/scenes/demo.scn",
          "-http", "127.0.0.1:8032"),)),
    "bmd": Emulator(
        "https://github.com/shaelr/bmd-emulator", "3d7118b5a19ac6e73fee9c5d7213616f3be356e8", "none stated",
        "Blackmagic: an ATEM or a Videohub (9990) at 127.0.0.1. Press Start on its page, port 9900.",
        (("node", "emulator.mjs", "--no-browser"),)),
    "videohub": Emulator(
        "https://github.com/LouiseLvt/bmd-videohub-emulator", "42692eda45824530ac5547236c765fb319865380", "none stated",
        "Blackmagic: a Videohub at 127.0.0.1:9990. Its page is on port 8080.",
        # Its config.json names other ports (1111 and 1011), which this user may not open.
        (("node", "server.js", "--host", "127.0.0.1", "--no-persist", "--api-port", "9990", "--web-port", "8080"),)),
    "hyperdeck": Emulator(
        "https://github.com/mint-dewit/hyperdeck-server-connection", "bed2ad142d1130753b1da75fb21870fcf9a9a3b3", "MIT",
        "Blackmagic: a HyperDeck at 127.0.0.1:9993.",
        (("yarn", "install", "--frozen-lockfile", "--ignore-scripts", "--ignore-engines"), ("yarn", "build:main"),
         ("node", "{tools}/emulator_hyperdeck.js"))),
    "onvif": Emulator(
        "https://github.com/GyeongHoKim/onvif-simulator", "0285e2ae69180c5e347d13372458713664a51f8b", "MIT",
        "Cameras: ONVIF without PTZ. See its README for the config file. It listens on every interface.",
        (("go", "run", "./cmd/cli", "serve"),)),
    "vircam": Emulator(
        "https://github.com/nie2100/vircam-nvr-sim", "d042b0658d7a05b1b399a54c4adc023cc17f3012", "MIT",
        "Cameras: ONVIF on port 8000, video at rtsp://127.0.0.1:8554/Streaming/Channels/101. It listens on every interface.",
        (("{python}", "examples/run_camera.py"),)),
    "mediamtx": Emulator(
        "https://github.com/bluenviron/mediamtx", "0127b6324b581efb6d3400dcd800b7c94b012a31", "MIT",  # v1.23.0
        "Cameras: publish to it with ffmpeg, then add rtsp://127.0.0.1:8554/<name> (or RTMP, SRT, WebRTC).",
        (("go", "generate", "./..."), ("go", "run", ".")),
        env=(*((f"MTX_{name}ADDRESS", f"127.0.0.1:{port}") for name, port in (
            ("RTSP", 8554), ("RTP", 8000), ("RTCP", 8001), ("RTMP", 1935), ("HLS", 8888), ("WEBRTC", 8889), ("SRT", 8890))),
            ("MTX_MOQ", "no"))),
    "inferno": Emulator(
        "https://github.com/teodly/inferno", "9767558e0905c9e9c960f5a60e050fbdc38300b7", "see its README",
        "Dante, Linux only, with a PTP daemon: fetched only; follow its README.", submodules=True),
}


class Failed(Exception):
    """A step that did not work, in words for the person at the keyboard."""


def program(name: str) -> str:
    if name == "{python}":
        return sys.executable
    found = shutil.which(name)
    if found is None:
        raise Failed(f"{name} is not installed.")
    return found


def run(args: list[str], cwd: Path) -> str:
    done = subprocess.run(args, cwd=cwd, capture_output=True, text=True)  # nosec B603: fixed commands, no shell
    if done.returncode != 0:
        raise Failed(f"{' '.join(args[1:])} failed:\n{done.stderr.strip()}")
    return done.stdout.strip()


def fetch(name: str, emulator: Emulator, folder: Path = FOLDER) -> Path:
    """The emulator's files at exactly the pinned commit. Nothing in them is run."""
    git, into = program("git"), folder / name
    if not (into / ".git").is_dir():
        into.mkdir(parents=True, exist_ok=True)
        run([git, "init", "--quiet"], into)
    run([git, "fetch", "--quiet", "--depth", "1", emulator.repo, emulator.commit], into)
    # Large files stay as pointers (onvif keeps PDFs in Git LFS, which need not be installed to run it).
    plain = ("core.hooksPath=/dev/null", "filter.lfs.process=", "filter.lfs.smudge=cat", "filter.lfs.required=false")
    settings = [part for setting in plain for part in ("-c", setting)]
    run([git, *settings, "checkout", "--quiet", "--force", "--detach", emulator.commit], into)
    if emulator.submodules:
        run([git, "submodule", "update", "--quiet", "--init", "--recursive", "--depth", "1"], into)
    return into


def commands(emulator: Emulator) -> list[list[str]]:
    tools = str(ROOT / "tools")
    return [[program(step[0]), *(part.replace("{tools}", tools) for part in step[1:])] for step in emulator.steps]


def start(name: str, emulator: Emulator, yes: bool) -> int:
    if not emulator.steps:
        raise Failed(f"{name} has no start command here. {emulator.relay}")
    into = fetch(name, emulator)
    steps = commands(emulator)
    print(f"{name}: {emulator.repo} at {emulator.commit[:12]}, in {into}")
    for step in steps:
        print("  " + " ".join(step))
    print(emulator.relay)
    if not yes and input("This runs code Relay's authors did not write. Have you read it? [y/N] ").strip().lower() != "y":
        return 1
    for step in steps:
        code = subprocess.run(step, cwd=into, env={**os.environ, **dict(emulator.env)}).returncode  # nosec B603: fixed commands, no shell
        if code != 0:
            return code
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("action", choices=("list", "fetch", "start"))
    parser.add_argument("name", nargs="?", choices=sorted(EMULATORS))
    parser.add_argument("--yes", action="store_true", help="start without asking")
    args = parser.parse_args(argv)
    if args.action == "list":
        for name, emulator in EMULATORS.items():
            print(f"{name:10} {emulator.licence:14} {emulator.relay}")
        return 0
    if args.name is None:
        parser.error(f"{args.action} needs a name")
    try:
        if args.action == "fetch":
            print(fetch(args.name, EMULATORS[args.name]))
            return 0
        return start(args.name, EMULATORS[args.name], args.yes)
    except Failed as why:
        print(why, file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    sys.exit(main())
