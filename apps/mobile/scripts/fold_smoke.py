"""Run on a fresh English Pixel Fold AVD with Relay Crew installed and signed out."""

import re
import subprocess
import sys
import time
import xml.etree.ElementTree as ET
from pathlib import Path

APP = "com.relay.crew"
DRAFT = "FoldCheck42"


def adb(*args):
    return subprocess.check_output(["adb", *args], timeout=15)


def shell(*args):
    return adb("shell", *args).decode().strip()


def screen():
    xml = adb("exec-out", "uiautomator", "dump", "/dev/tty")
    if b"</hierarchy>" not in xml:
        return []
    root = ET.fromstring(xml.split(b"</hierarchy>")[0] + b"</hierarchy>")
    return [n for n in root.iter("node") if n.get("package") == APP]


def bounds(node):
    return tuple(map(int, re.findall(r"-?\d+", node.get("bounds"))))


def label(node):
    return node.get("content-desc") or node.get("text") or ""


def find(description, matches):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        for node in screen():
            if matches(node):
                return node
    raise RuntimeError(f"Could not find {description}")


def tap(node):
    x, y, right, bottom = bounds(node)
    shell("input", "tap", str((x + right) // 2), str((y + bottom) // 2))


def capture():
    # screencap otherwise picks the first physical screen, even when it's off.
    active = re.search(r'mBaseDisplayInfo=.*?displayId 0,.*?uniqueId "local:(\d+)"',
                       shell("dumpsys", "display"))
    if not active:
        raise RuntimeError("Cannot identify the active panel")
    return adb("exec-out", "screencap", "-d", active[1], "-p")


def check(out, name, size):
    node = find(name, lambda n: n.get("class") == "android.widget.EditText"
                and n.get("text") == DRAFT and n.get("focused") == "true")
    image = capture()
    width, height = (int.from_bytes(image[i:i+4], "big") for i in (16, 20))
    x, y, right, bottom = bounds(node)
    if (width, height) != size or not (0 <= x < right <= width and 0 <= y < bottom <= height):
        raise RuntimeError(f"{name}: display {width}x{height}, composer {bounds(node)}")
    (out / f"{name}.png").write_bytes(image)
    print(name, width, height, "focused draft retained", flush=True)


def display(posture):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        state = shell("cmd", "device_state", "state").splitlines()[0]
        if f"name='{posture}'" in state:
            match = re.search(r"Physical size: (\d+)x(\d+)", shell("wm", "size"))
            if match:
                return tuple(map(int, match.groups()))
    raise RuntimeError(f"Emulator did not enter {posture}")


def run(out):
    if not adb("get-serialno").startswith(b"emulator-"):
        raise RuntimeError("Select a disposable Pixel Fold emulator with ANDROID_SERIAL")
    out.mkdir(parents=True, exist_ok=True)
    rotation = shell("wm", "user-rotation").split()
    setting = "fold_lock_behavior_setting"
    previous = shell("settings", "get", "system", setting)
    try:
        shell("settings", "put", "system", setting, "stay_awake_on_fold_key")
        shell("wm", "user-rotation", "lock", "0")
        adb("emu", "fold")
        display("CLOSED")
        shell("input", "keyevent", "KEYCODE_WAKEUP")
        shell("wm", "dismiss-keyguard")
        shell("am", "start", "-W", "-n", APP + "/.MainActivity")
        find("connection page", lambda n: "Scan the code" in label(n))
        cover = display("CLOSED")
        shell("input", "swipe", "510", "1570", "510", "410", "350")
        tap(find("demo", lambda n: "Try the demo" in label(n)))
        tap(find("demo notification", lambda n: label(n) == "Got it"))
        tap(find("Chat tab", lambda n: label(n).split(",")[0] == "Chat"))
        tap(find("composer", lambda n: n.get("class") == "android.widget.EditText"))
        shell("input", "text", DRAFT)
        check(out, "cover", cover)
        adb("emu", "unfold")
        opened = display("OPENED")
        if opened[0] <= cover[0]:
            raise RuntimeError("Unfolding did not expand the display")
        check(out, "open", opened)
        shell("wm", "user-rotation", "lock", "1")
        check(out, "rotated", opened[::-1])
        shell("cmd", "device_state", "state", "1")
        display("HALF_OPENED")
        check(out, "half", opened[::-1])
        shell("cmd", "device_state", "state", "reset")
        shell("wm", "user-rotation", "lock", "0")
        adb("emu", "fold")
        display("CLOSED")
        shell("input", "keyevent", "KEYCODE_WAKEUP")
        shell("wm", "dismiss-keyguard")
        check(out, "refolded", cover)
        if "mInputShown=true" in shell("dumpsys", "input_method"):
            shell("input", "keyevent", "KEYCODE_BACK")
        adb("emu", "unfold")
        display("OPENED")
        tap(find("Home tab", lambda n: label(n) == "Home"))
        # The plan used to start under the navigation rail after unfolding.
        plan = find("second column", lambda n: label(n) == "Full plan")
        day = find("first column", lambda n: label(n) == "Your day")
        rail = find("navigation rail", lambda n: label(n) == "Checklist")
        if not bounds(day)[2] < bounds(plan)[0] < bounds(plan)[2] < bounds(rail)[0]:
            raise RuntimeError("Home columns overlap or extend into navigation")
        (out / "home.png").write_bytes(capture())
        print("Home columns visible beside navigation")
    finally:
        shell("cmd", "device_state", "state", "reset")
        shell("wm", "user-rotation", *rotation)
        if previous == "null":
            shell("settings", "delete", "system", setting)
        else:
            shell("settings", "put", "system", setting, previous)


if __name__ == "__main__":
    run(Path(sys.argv[1]))
