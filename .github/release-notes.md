## Installing

Download the installer for your computer below. Until the installers are code-signed, your operating system will
warn about them once. This is expected; the steps to get past it:

- **Windows** (`Relay_*_x64-setup.exe`): SmartScreen shows **Windows protected your PC**. Click **More info**, then
  **Run anyway**.
- **macOS** (`Relay_*_aarch64.dmg` for Apple silicon, `Relay_*_x64.dmg` for Intel): open the disk image and drag Relay
  to Applications. The first time, Gatekeeper says it cannot verify the app: open **System Settings > Privacy &
  Security**, scroll to the message about Relay and click **Open Anyway**.
- **Linux** (`.AppImage` or `.deb`): `chmod +x` the AppImage and run it, or install the `.deb` with your package
  manager. A headless service install (Debian 12 or newer, Ubuntu 24.04, Raspberry Pi OS 64-bit) uses
  `Relay-server-<tag>-linux-x64.tar.gz` or `-arm64.tar.gz`: unpack it and run `sudo tools/install-service.sh` inside.
  Nothing needs Python.

- **Guition 10.1" panel (JC8012P4A1C)** — use `relay-display-app-guition-jc8012p4a1c.bin` for an update
  through Relay or `relay-display-guition-jc8012p4a1c.bin` for a first USB flash. The C6 radio firmware is bundled.
  The files without the board name are for the CrowPanel.
- **Relay Helper** (`Relay-Helper-windows-x64.exe`, `Relay-Helper-macos-arm64.pkg`, `Relay-Helper-macos-x64.pkg`): the same
  warnings. On Windows choose **More info**, then **Run anyway**. On a Mac, Control-click the package, choose **Open**,
  then **Open** again (or **Open Anyway** in **Privacy & Security**).
- **Ableton Live** (`Relay-Ableton-Script.zip`): unzip it, copy the `RelaySpike` folder to Live's *User Library >
  Remote Scripts*, restart Live and choose **RelaySpike** under Settings, Tempo & MIDI, Control Surface.

Installed copies of Relay offer new stable releases from the tray menu (**Check for updates**) and on the admin
page. Nothing is installed without you choosing it. Pre-releases (`-rc`, `-beta`) are never offered. A Relay
installed from the `.deb` does not replace itself: it opens the release page, and you install the new `.deb`.

---

