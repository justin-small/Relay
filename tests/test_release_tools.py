"""tools/release_tools.py: the version comes from the tag, and latest.json lists only signed artifacts. Offline."""
import os
import json
import sys
import tempfile
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import release_tools as rt  # noqa: E402

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from _harness import check, fails as failures  # noqa: E402


def refuses(fn, *a, **k):
    try:
        fn(*a, **k)
    except SystemExit:
        return True
    return False


check("tag v1.2.0 is 1.2.0", rt.version_from_tag("v1.2.0") == "1.2.0")
check("pre-release tag keeps its suffix", rt.version_from_tag("v1.2.0-rc.1") == "1.2.0-rc.1")
check("a non-version tag is refused", refuses(rt.version_from_tag, "vNext"))

with tempfile.TemporaryDirectory() as d:
    d = Path(d)
    (d / "tauri.conf.json").write_text('{\n  "productName": "Relay",\n  "version": "0.1.0",\n  "identifier": "x"\n}\n')
    (d / "Cargo.toml").write_text('[package]\nname = "relay-desktop"\nversion = "0.1.0"\n\n[dependencies]\nserde = { version = "1" }\n')
    rt.set_version("2.3.4-beta.1", d)
    check("tauri.conf.json version set", json.loads((d / "tauri.conf.json").read_text())["version"] == "2.3.4-beta.1")
    cargo = (d / "Cargo.toml").read_text()
    check("Cargo.toml package version set", 'version = "2.3.4-beta.1"' in cargo)
    check("dependency versions untouched", 'serde = { version = "1" }' in cargo)

with tempfile.TemporaryDirectory() as d:
    d = Path(d)
    files = {
        "Relay_1.2.0_aarch64.app.tar.gz": "sig-mac-arm",
        "Relay_1.2.0_x64.app.tar.gz": "sig-mac-intel",
        "Relay_1.2.0_x64-setup.exe": "sig-win",
        "Relay_1.2.0_amd64.AppImage": "sig-linux",
    }
    for name, sig in files.items():
        (d / name).write_bytes(b"x")
        (d / (name + ".sig")).write_text(sig + "\n")
    (d / "Relay_1.2.0_amd64.deb").write_bytes(b"x")  # not an update artifact: no .sig needed
    (d / "Relay_1.2.0_aarch64.dmg").write_bytes(b"x")
    # The Relay Helper installers (#636) ride on the same release but are not updater artifacts: no .sig, no entry.
    for name in ("Relay-Helper-windows-x64.exe", "Relay-Helper-macos-arm64.pkg", "Relay-Helper-macos-x64.pkg"):
        (d / name).write_bytes(b"x")
        check(f"{name} is not an updater artifact", rt.platform_of(name) is None)
    out = rt.latest_json(d, "v1.2.0", "acme/Relay", "notes", "2026-01-01T00:00:00Z")
    p = out["platforms"]
    check("four platforms", sorted(p) == ["darwin-aarch64", "darwin-x86_64", "linux-x86_64", "windows-x86_64"])
    check("signature is the .sig text", p["darwin-aarch64"]["signature"] == "sig-mac-arm")
    check("url points at the tag's release asset",
          p["windows-x86_64"]["url"] == "https://github.com/acme/Relay/releases/download/v1.2.0/Relay_1.2.0_x64-setup.exe")
    check("version has no v", out["version"] == "1.2.0")
    (d / "Relay_1.2.0_x64-setup.exe.sig").unlink()
    check("an unsigned artifact fails loudly", refuses(rt.latest_json, d, "v1.2.0", "acme/Relay"))

    (d / "Relay_1.2.0_x64-setup.exe.sig").write_text("sig-win\n")
    for name, sig in files.items():  # each platform in turn missing altogether, artifact and signature
        (d / name).unlink()
        (d / (name + ".sig")).unlink()
        check(f"a release without {name} fails", refuses(rt.latest_json, d, "v1.2.0", "acme/Relay"))
        (d / name).write_bytes(b"x")
        (d / (name + ".sig")).write_text(sig + "\n")

with tempfile.TemporaryDirectory() as d:
    check("no artifacts fails loudly", refuses(rt.latest_json, Path(d), "v1.2.0", "acme/Relay"))

with tempfile.TemporaryDirectory() as d:
    out = rt.ableton_script(Path(d))
    check("the Ableton script zip keeps its release name", out.name == "Relay-Ableton-Script.zip")
    with zipfile.ZipFile(out) as z:
        check("the zip holds the folder Live lists", z.namelist() == ["RelaySpike/__init__.py"])
    check("the zip is not an updater artifact", rt.platform_of(out.name) is None)
    check("no script fails loudly", refuses(rt.ableton_script, Path(d), Path(d) / "missing"))

# GitHub cannot be run here, so these read the workflows for the ways around a skipped push.
workflows = Path(__file__).resolve().parent.parent / ".github" / "workflows"
release = (workflows / "release.yml").read_text()
tests = (workflows / "tests.yml").read_text()
# Every installer type the desktop job publishes reaches an installed copy: by its own latest.json key, or in one of
# the two named ways. A new type with neither fails here (a .deb was offered the AppImage, which it cannot install).
import re  # noqa: E402

published = set(re.findall(r'"\$bundle"/[\w/]*\*([\w.-]+)', release)) - {".AppImage.sig", "-setup.exe.sig"}
by_hand = {".deb"}  # the app opens the release page instead (updater.rs by_hand)
updated_as = {".dmg": ".app.tar.gz"}  # a Mac installed from the .dmg updates from the app archive
check("the desktop installer types were read from the workflow", published >= {"-setup.exe", ".dmg", ".AppImage", ".deb"})
for ext in sorted(published - by_hand):
    check(f"{ext} has a latest.json key", rt.platform_of(f"Relay_1.2.0_x64{updated_as.get(ext, ext)}") is not None)
for ext in sorted(by_hand):
    check(f"{ext} is not offered an update it cannot install", rt.platform_of(f"Relay_1.2.0_amd64{ext}") is None)
updater = (workflows.parent.parent / "desktop" / "src-tauri" / "src" / "updater.rs").read_text()
check("the app sends a .deb install to the release page", "BundleType::Deb" in updater)

check("a release can be started by hand", "\n  workflow_dispatch:\n" in release)
check("a hand-started run on a tag publishes", "github.event_name == 'workflow_dispatch')" in release)
check("main is tested on a schedule", "\n  schedule:\n    - cron:" in tests)
check("the release attaches the Ableton script", "release_tools.py ableton-script dist" in release)

if failures:
    print(f"\n{len(failures)} failed")
    sys.exit(1)
print("\nall passed")
