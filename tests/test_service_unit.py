"""The headless install (tools/install-service.sh, tools/relay.service): the unit keeps what the container gave.

Reads the files only; it does not start systemd. Offline. Run: .venv/bin/python tests/test_service_unit.py
"""
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from _harness import check, fails, tmpdir  # noqa: E402


unit = (ROOT / "tools" / "relay.service").read_text(encoding="utf-8")
keys: dict[str, list[str]] = {}
for line in unit.splitlines():
    m = re.match(r"^([A-Za-z]+)=(.*)$", line.strip())
    if m:
        keys.setdefault(m.group(1), []).append(m.group(2))


def one(name):
    return (keys.get(name) or [""])[0]


print("the unit")
check("runs as the unprivileged relay user in the sound and serial port groups",
      one("User") == "relay" and one("SupplementaryGroups") == "audio dialout")
check("no new privileges", one("NoNewPrivileges") == "true")
check("the system is read-only and home is hidden", one("ProtectSystem") == "strict" and one("ProtectHome") == "true")
check("only the state folder is writable", keys.get("ReadWritePaths") == ["/var/lib/relay"], keys.get("ReadWritePaths"))
check("state folder comes from RELAY_HOME", "RELAY_HOME=/var/lib/relay" in keys.get("Environment", []))
check("a private /tmp", one("PrivateTmp") == "true")
check("ports 80 and 443 and a spare's shared address without root: only those capabilities, bounded and ambient",
      one("CapabilityBoundingSet") == one("AmbientCapabilities") == "CAP_NET_BIND_SERVICE CAP_NET_ADMIN")
check("restarts on failure", one("Restart") == "on-failure")
check("starts at boot", "WantedBy=multi-user.target" in unit)
check("the setup code is on for a machine with no browser", "RELAY_SETUP_CODE=1" in keys.get("Environment", []))
check("starts the Rust server, with no Python", one("ExecStart") == "/opt/relay/relay-server" and "python" not in unit.lower())
check("the network cards can be listed", "AF_NETLINK" in one("RestrictAddressFamilies"))

print("the installer")
script = ROOT / "tools" / "install-service.sh"
text = script.read_text(encoding="utf-8")
if sys.platform != "win32":
    ok = subprocess.run(["bash", "-n", str(script)], capture_output=True).returncode == 0
    check("is valid bash", ok)
for word in ("install", "update", "uninstall", "reset-owner", "setup-code", "--purge"):
    check(f"offers {word}", word in text)
check("every file it ships exists", all((ROOT / p).exists() for p in re.findall(r"^SHIP=\((.*)\)", text, re.M)[0].split()))
check("uninstall keeps the state folder unless asked", 'if [ "$PURGE" = 1 ]' in text)
check("adds the user to the serial port group", "usermod -aG \"$group\"" in text and "audio dialout" in text)
check("reports success only for a service that answers", "wait_until_up" in text and "/healthz" in text)
check("reads the package lists before installing", "apt-get update" in text)
check("an update keeps the program it replaces", "relay-server.previous" in text)
check("installs no Python for itself", "venv/bin" not in text and "pip install" not in text and "python3-venv" not in text)

print("the packaged files")
sys.path.insert(0, str(ROOT / "tools"))
from stage_files import stage  # noqa: E402

out = Path(tmpdir("relay-stage-"))
stage(out)
check("core's pages and static files", (out / "app" / "templates").is_dir() and (out / "app" / "static" / "relay-ui.js").is_file())
check("each module's", (out / "app" / "modules" / "signage" / "static" / "player.js").is_file())
check("the two files beside them", (out / "config.example.json").is_file() and (out / "blocklist.txt").is_file())
check("no Python source", not list(out.rglob("*.py")), list(out.rglob("*.py"))[:3])

if fails:
    print(f"\n{len(fails)} failed")
    sys.exit(1)
print("\nall passed")
