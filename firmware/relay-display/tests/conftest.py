"""Fixtures, lifecycle and the screen reader for the Relay panel's emulator suite.

Run it with one command, from the repository root, after `firmware/relay-display/build.sh --qemu`:

    RELAY_QEMU=<espressif qemu-system-xtensa> pytest firmware/relay-display/tests

**It is skipped, not failed, without a QEMU and a built image**, and `--firmware` turns the skip
into a failure. CI passes it.

## What a green run here proves, and what it does not

**The image is the JC8012P4A1C's screen on an ESP32-S3** (qemu has no ESP32-P4): 1280 x 800, its UI
scale and its quarter turn. The emulator runs the shared firmware: the boot, the stored configuration
read from NVS, the settings decode, the panel ID made on first boot, the strips, the software turn of
the picture, and the Wi-Fi decision.

It does not reach what `qemu-system-xtensa` has no model of, and each is a bench item in README.md:

* **the P4 and its board drivers**: the DSI panel, the GSL3680, the backlight, the C6 radio over SDIO,
  and the JPEG decoder (so the signage pictures are not drawn here). The picture a test reads back is a
  frame buffer, not the glass.
* **Wi-Fi.** `esp_wifi_start` never returns under this emulator, so the radio is not started. The
  decision is logged, and the log says the radio was skipped. No association, DHCP, access point or
  setup page is tested.
* **PSRAM timing**, if the module's PSRAM is modelled at all; `test_boot.py` says what the boot line
  reports.
* **the radio under the caption stream.** `test_captions.py` runs the caption client over the emulator's wired
  link to a fake Relay on the host; Wi-Fi drops and an hour of real traffic are a bench item.
* **the touch panel.** There is no touch controller in the emulator, so touches are injected from the console (`touch <x> <y>`, `touch up`) on the 1280 x 800 frame. The rotation and LVGL's pointer are tested (`test_touch.py`); the chip, its address and its I2C traffic are bench items.

## The framebuffer

`memsave` over QMP writes the firmware's frame buffer, whose address the boot logs, as raw RGB565.
A colour is compared after truncating its 8-bit channels back to RGB565.

Adapted from the VXP compact display's `tests/firmware_compact/conftest.py`.
"""

from __future__ import annotations

import contextlib
import os
import re
from array import array
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from pathlib import Path

import pytest

import qemu
from qemu import Board
from seeds import SEEDS
from staleness import stale_reason

PROJECT = Path(__file__).resolve().parents[1]
IMAGE_NAME = "relay-display.bin"

# The module's flash: 16 MB (`sdkconfig.defaults`, the partition table). The emulated flash has to be the
# same size or the partition table is not the one that ships.
FLASH_BYTES = 16 * 1024 * 1024
# `nvs` in `partitions.jc8012p4a1c.csv`: above the two application slots, so a merged image cannot erase it, and
# the harness writes the seed there behind the merged file.
NVS_OFFSET = 0xC10000
NVS_BYTES = 0x8000

# The JC8012P4A1C's picture as it hangs on a wall, and its portrait glass (`main/boards/jc8012p4a1c.h`).
WIDTH = 1280
HEIGHT = 800
GLASS_WIDTH = 800
GLASS_HEIGHT = 1280

# What a wait costs when the caller does not say. The boot is a few seconds on a laptop and the timeout
# is generous for the same reason `qemu.py` gives its own.
BOOT_TIMEOUT = 90.0

# Everything whose change produces a different test image. `build.sh --qemu` writes the image and the
# seeds, so a source edited after the build makes both stale.
IMAGE_SOURCES = (
    "main",
    "components",
    "CMakeLists.txt",
    "partitions.jc8012p4a1c.csv",
    "sdkconfig.defaults",
    "sdkconfig.qemu",
    "build.sh",
    "tests/seeds.py",
)


def pytest_addoption(parser: pytest.Parser) -> None:
    with contextlib.suppress(ValueError):
        parser.addoption(
            "--firmware",
            action="store_true",
            default=False,
            help=(
                "fail rather than skip when QEMU or a built firmware image is missing. "
                "The switch CI passes when it means to actually run this suite."
            ),
        )


# The longest files, longest first. A parallel run hands work out in collection order (`--no-loadscope-reorder`), so
# these start at once and the short ones fill in behind them.
SLOW_FILES = (
    "test_update",
    "test_service_view",
    "test_panel_link",
    "test_caption_view",
    "test_service_buttons",
    "test_feed_picker",
)


def pytest_collection_modifyitems(items: list[pytest.Item]) -> None:
    rank = {name: i for i, name in enumerate(SLOW_FILES)}
    items.sort(key=lambda item: rank.get(item.path.stem, len(rank)))


def build_dir() -> Path:
    """Where `build.sh --qemu` left its output. `RELAY_FW_BUILD` overrides it."""
    override = os.environ.get("RELAY_FW_BUILD")
    if override:
        return Path(override)
    return PROJECT / "build-qemu"


def _stale(out: Path) -> str | None:
    """The image is older than the firmware it is supposed to be, or None (see `staleness.py`)."""
    return stale_reason(
        out / IMAGE_NAME,
        PROJECT,
        IMAGE_SOURCES,
        rebuild="firmware/relay-display/build.sh --qemu",
        override="RELAY_FW_BUILD",
    )


def _unavailable() -> str | None:
    """Why this suite cannot run here, in one sentence, or None."""
    try:
        qemu.find_binary()
    except FileNotFoundError as error:
        return str(error)
    out = build_dir()
    names = [IMAGE_NAME, "sdkconfig", *(f"{seed}.bin" for seed in SEEDS)]
    for name in names:
        if not (out / name).exists():
            return (
                f"{out / name} is missing. Build it with `firmware/relay-display/build.sh --qemu`, "
                "or point RELAY_FW_BUILD at a build made elsewhere."
            )
    return _stale(out)


@pytest.fixture(scope="module", autouse=True)
def _requires_qemu(request: pytest.FixtureRequest) -> None:
    # The seed layout and font checks read source files and need no emulator, so they always run.
    if request.module.__name__ in ("test_seed_layout", "test_caption_font"):
        return
    reason = _unavailable()
    if reason is None:
        return
    if request.config.getoption("--firmware"):
        pytest.fail(reason, pytrace=False)
    pytest.skip(reason, allow_module_level=True)


def new_board(workdir: Path, flash: Path) -> Board:
    """A board for this suite: the image and its flash."""
    return Board(merged_image(), workdir=workdir, flash=flash)


def merged_image() -> Path:
    return build_dir() / IMAGE_NAME


def flash_with_seed(flash: Path, seed: str | None) -> None:
    """The merged image at 0x0, and the seed's `nvs` behind it.

    `seed=None` leaves the partition erased, which is a board that has never been configured at all:
    the case `settings.cpp` answers with defaults.
    """
    qemu.write_flash(flash, merged_image(), size=FLASH_BYTES)
    if seed is None:
        return
    nvs = (build_dir() / f"{seed}.bin").read_bytes()
    assert len(nvs) == NVS_BYTES, f"{seed}.bin is {len(nvs)} bytes, expected {NVS_BYTES}"
    blob = bytearray(flash.read_bytes())
    blob[NVS_OFFSET : NVS_OFFSET + NVS_BYTES] = nvs
    flash.write_bytes(bytes(blob))


BOOT_LINE = r"boot: relay-display 0\.1\.0, Guition JC8012P4A1C"


def wait_ready(machine: Board, *, timeout: float = BOOT_TIMEOUT) -> None:
    """Block until the firmware says `boot: ready`, with a deadline."""
    assert machine.uart is not None
    machine.uart.wait_for(r"boot: ready", timeout=timeout)


@pytest.fixture(scope="session")
def provisioned(tmp_path_factory: pytest.TempPathFactory) -> Iterator[Board]:
    """One board, seeded with `nvs` and booted, for the tests that only read it."""
    workdir = tmp_path_factory.mktemp("relay-board")
    flash = workdir / "flash.bin"
    flash_with_seed(flash, "nvs")
    machine = new_board(workdir, flash).start()
    try:
        wait_ready(machine)
        yield machine
    finally:
        machine.stop()


@pytest.fixture
def boot(tmp_path: Path) -> Iterator[Callable[[str | None], Board]]:
    """Start a board of this test's own, seeded with `seed`, and stop it afterwards.

    Returns the started board without waiting for it, so a test can ask about the boot as it happens.
    `wait_ready` is there for the ones that want the whole boot first.
    """
    machines: list[Board] = []

    def start(seed: str | None = "nvs") -> Board:
        workdir = tmp_path / f"board-{len(machines)}"
        workdir.mkdir()
        flash = workdir / "flash.bin"
        flash_with_seed(flash, seed)
        machine = new_board(workdir, flash)
        machines.append(machine)
        return machine.start()

    yield start
    for machine in machines:
        machine.stop()


# ---------------------------------------------------------------------------
# The framebuffer
# ---------------------------------------------------------------------------


def pack565(r: int, g: int, b: int) -> int:
    """RGB888 to RGB565 by truncation, the rule `panel_format.h`'s `rgb565_pack` uses."""
    return ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)


@dataclass(frozen=True)
class Screen:
    """One frame of the emulator's glass, in the frame it was asked for in."""

    width: int
    height: int
    glass: array  # RGB565, GLASS_WIDTH a row: the portrait panel as the firmware wrote it
    turned: bool  # read as the panel hangs on a wall (a quarter turn), not as the glass is scanned

    def rgb565(self, x: int, y: int) -> int:
        assert 0 <= x < self.width and 0 <= y < self.height, (x, y)
        if self.turned:  # `panel_physical_x` and `_y` at 90
            x, y = GLASS_WIDTH - 1 - y, x
        return self.glass[y * GLASS_WIDTH + x]

    def rgb(self, x: int, y: int) -> tuple[int, int, int]:
        value = self.rgb565(x, y)
        r, g, b = value >> 11, (value >> 5) & 0x3F, value & 0x1F
        return (r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2)


def capture(machine: Board, name: str, *, glass: bool = False) -> Screen:
    """The emulated glass, read out of the emulator's memory (`memsave` is synchronous in QEMU).

    By default it is read as the panel hangs on a wall, 1280 x 800; `glass=True` reads the portrait
    800 x 1280 the firmware writes, for what it draws without a turn (the bench picture).
    """
    assert machine.qmp is not None and machine.uart is not None
    found = re.findall(r"panel: emulated glass 800x1280 RGB565 at (0x[0-9a-f]+)", machine.uart.text)
    assert found, "the boot never said where its glass is"
    out = machine.workdir / f"{name}.565"
    machine.qmp.command(
        "memsave", val=int(found[-1], 16), size=GLASS_WIDTH * GLASS_HEIGHT * 2, filename=str(out)
    )
    pixels = array("H", out.read_bytes())
    assert len(pixels) == GLASS_WIDTH * GLASS_HEIGHT, "the glass is short"
    if glass:
        return Screen(GLASS_WIDTH, GLASS_HEIGHT, pixels, False)
    return Screen(WIDTH, HEIGHT, pixels, True)
