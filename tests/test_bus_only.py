"""Nothing outside the audio bus opens a sound device (#599). Sound goes in and out through relay-bus; Relay's own
sounds go to the bus's destinations. So no crate but the bus's may depend on a library that opens a sound device.
A dependency that is right is marked on its line with a reason: `cpal = "0.15" # allow-device: why`.
Run: .venv/bin/python tests/test_bus_only.py
"""
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
# A dependency line for an audio device library, or one renamed from it with `package = "..."`.
LIBS = r"(?:cpal|rodio|portaudio[\w-]*|alsa(?:-sys)?|coreaudio[\w-]*|wasapi|jack(?:-sys)?|cubeb[\w-]*|asio-sys)"
OPENS = re.compile(rf"""^\s*{LIBS}\s*(?:=|\.)|\bpackage\s*=\s*"{LIBS}"|^\s*\[.*dependencies\.{LIBS}\]""")
ALLOW = re.compile(r"#\s*allow-device:\s*\S")
BUS = "native/relay-bus/"


def offences(text: str) -> list[int]:
    """Line numbers of a Cargo.toml that depend on an audio device library without saying why."""
    return [n for n, line in enumerate(text.splitlines(), 1)
            if not line.lstrip().startswith("#") and OPENS.search(line) and not ALLOW.search(line)]


def manifests() -> list[Path]:
    return sorted(p for top in ("native", "desktop/src-tauri") for p in (ROOT / top).rglob("Cargo.toml")
                  if "target" not in p.relative_to(ROOT).parts)


with section("the scanner finds what it should"):
    planted = "\n".join([
        "[dependencies]",
        'cpal = "0.15"',
        "rodio.workspace = true",
        'sound = { package = "cpal", version = "0.15" }',
        "[dependencies.coreaudio-rs]",
        'cpal = "0.15" # allow-device: a test seam',
        '# cpal = "0.15" is only a comment',
        'relay-bus = { path = "../relay-bus" }',
    ])
    eq("four uses are found", offences(planted), [2, 3, 4, 5])

with section("only the audio bus depends on a sound device library"):
    read = manifests()
    named = {p.relative_to(ROOT).as_posix(): offences(p.read_text(encoding="utf-8")) for p in read}
    check("the manifests were read", len(read) > 30, len(read))
    check("the bus's own dependency is seen, so the pattern still matches",
          any(lines for rel, lines in named.items() if rel.startswith(BUS)))
    eq("play to a destination, or patch a lane; or mark '# allow-device: why'",
       [f"{rel}:{n}" for rel, lines in named.items() if not rel.startswith(BUS) for n in lines], [])

done()
