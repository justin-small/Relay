<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/export/svg/relay-lockup-on-dark.svg">
  <img src="brand/export/svg/relay-lockup-on-light.svg" alt="Relay" height="60">
</picture>

### One view of your whole production, built from the tools you already run.

Relay connects your slides, service plan, switchers, streams, lighting, audio, signage, and crew into a single pane of glass — built for the volunteer on their second Sunday, running locally on a computer in your building.

[**Download Latest Release**](https://github.com/justin-small/Relay/releases/latest) · [**User Guide (PDF)**](https://github.com/justin-small/Relay/releases/latest/download/Relay-User-Guide.pdf) · [**Architecture**](docs/rust-server.md) · [**Modules Guide**](docs/modules.md)

</div>

---

## Why Relay

Church and live productions run on a dozen separate tools that never talk to each other. Volunteers bounce between tabs, miss handoffs, and only notice a dropped stream or muted channel after the room does.

**Relay sits between the systems you already own.** ProPresenter stays ProPresenter. Your switcher stays your switcher. Relay watches them all at once, passes handoffs between them automatically, and gives every person in the building the one screen they actually need.

- **Built for volunteers.** Set it up once; after that, each person gets one sign-in and a role that hides everything they don't need. Practice safely with **Rehearsal mode** before Sunday.
- **Modular by design.** Every integration is a switchable module. While a module is off, Relay never touches or contacts that product.
- **Fast, native, and local.** One self-contained Rust server with a desktop app for Windows, macOS, and Linux — or a headless Linux systemd service on a rack PC or Raspberry Pi. No Docker, no Python runtime, no cloud lock-in.
- **More than the booth.** Serves lobby TVs, green room rundowns, stage caption panels, crew phones, ushers, kids check-in parent paging, and the safety team.

---

## What Relay Does

| Pillar | Highlights |
|---|---|
| **Connect** | Switch on only the gear you own. Auto-discovers caption panels, ATEMs, Dante, and NDI devices; maps racks, ports, cables, channels, routes, and network health from UniFi. |
| **See** | Live status view, custom operator boards, green-room Planning Center rundowns & micboards, camera tally, NDI single/multiview, stream health, sound levels, and signal-path tracing. |
| **Coordinate** | Slide-tag triggers for lighting & OBS scenes, REAPER auto-recording & song markers from ProPresenter, YouTube broadcasts scheduled from Planning Center, and named schedules across the building. |
| **Inform** | Multi-language live captions & translation on visitors' phones (no app or account), wall caption panels, stream overlays, intercom (local + remote), crew chat & checklists, alerts until acknowledged, digital signage, and parent paging. |

---

## Integrations (Switchable Modules)

Every integration lives in `native/modules/<id>` and is toggled independently from the **Modules** page:

| Category | Available Now |
|---|---|
| **Video & Stream** | Blackmagic (ATEM, HyperDeck, Videohub), OBS Studio, YouTube (live status & scheduled broadcasts), Tally Arbiter, NDI (discovery, viewer, multiview, router, analysis), [Cameras](#cameras) (RTSP and ONVIF) |
| **Plan & Slides** | ProPresenter (slides, lyrics, timers, slide-tag triggers, looks & songs), Planning Center Services LIVE & Check-Ins (parent paging) |
| **Sound & Comms** | 32-lane 48 kHz audio bus (`cpal`), Mixing consoles (Audio Mixers), Dante, Wireless mics (Shure), REAPER, Open Sound Meter, ProdMesh RTA, Intercom (local & remote), Talkback (live crew captions, voice matching & keyword alerts) |
| **Lighting & Control** | QLC+, Lightkey, Chroma-Q Vista, ShowXpress / TheLightingController, [Art-Net and sACN](#art-net-and-sacn), Panel button surfaces, Bitfocus Companion, Alert webhooks & OSC, Shared serial / Modbus / MQTT connections |
| **Screens & Building** | Digital signage (media, playlists, schedules, web & YouTube), Caption panels (ESP32 touch displays), Crew pages (checklists, chat, resources, Wi-Fi check-in), UniFi network monitoring (read-only), [UPS monitoring](#ups-monitoring), [Furman power sequencers](#furman-power-sequencers), [Network discovery](#network-discovery), Remote viewer access |

*In development:* spoken translation, Facebook Live, the shared React Native crew app for iOS and Android (`apps/mobile/`), multi-campus management and Q-SYS.

### Command Center

Run Relay by saying what you want. Switch **Command Center** on in the Modules page.

- **Chat:** on the **Command Center** page, ask a question ("Which mic is assigned to Sarah, and what is its battery?",
  "What is feeding Videohub output 6?") or give an order ("Cut OBS to Worship and go to the next slide"). The model is
  Claude Sonnet 5.5 through the Vercel AI Gateway unless you change it on the **AI models** page (OpenRouter and OpenAI work too). Keys
  are saved on the **Credentials** page.
  Your words, what the tools return and the names of your gear go to that provider.
- **It asks first** before anything the room, a stream or a recording would see or hear, shows each call in plain words
  and then what it reads back. Some things, such as quitting ProPresenter, it can never do. In **Rehearsal** mode those
  calls are only described.
- **Your role is the limit:** it does only what the signed-in person could do. Captions, talkback and anything else said
  in the room are never taken as a command.
- **AI apps:** Claude Desktop, Claude Code, Cursor and other [MCP](https://modelcontextprotocol.io) clients connect to
  `https://<relay>:<panel port>/api/mcp` with `Authorization: Bearer <API key>`. Make the key under **Users → My API
  keys** and limit it to what the app needs (it needs `mcp.use`). A call that needs a yes is asked in the app when the
  app can ask, and otherwise waits on the Command Center page for a signed-in person. The key itself cannot say yes.
- **Pipelines** save several tools in order and run them as one. Admins switch individual tools off on the same page.

Every call and refusal is in the audit log.

### Cameras

Watch security and other network cameras, and move PTZ cameras. Switch **Cameras** on in the Modules page, then add a
camera by its video address (with the user name and password in their own boxes) or find it with **Search the network**
(ONVIF). Set the camera's stream to **H.264**: Relay passes its video to your browser without converting it (RTSP cameras
sending H.265 are passed through too, for browsers that can play it). MJPEG is not shown and sound is not played. Up to 8
cameras are watched at once.

| Address | What it is |
|---|---|
| `rtsp://host:554/path` | RTSP |
| `rtmp://host/app/stream` | Playing from an RTMP server |
| `srt://host:port` | Calling an SRT sender (a `?streamid=` is passed on; a 10 to 79 character password encrypts) |
| `rtp://group:port`, `udp://group:port` | Listening for MPEG-TS or RTP H.264 |
| `whep+http://host/path`, `whep://host/path` | WebRTC, over HTTP or HTTPS (WHEP) |

- **PTZ:** choose **ONVIF**, **VISCA over IP** or **NDI** (needs the NDI module) under **PTZ control**, then watch the
  camera to move it and to save or recall presets. ONVIF cameras can import the presets they already have.
- **Tally interlock:** with a switcher input set, a camera on Program is not moved until you override it (or set the
  camera to warn, or to move regardless).
- **Triggers:** a ProPresenter slide tag `[relay:camera=Stage Left / Wide]`, an automation rule with **Move a camera to a
  preset** (start it from a Planning Center item), or a **Camera preset** button on a board. None of these override the
  interlock.
- **Multiview:** with [ffmpeg](https://ffmpeg.org) installed, cameras can be put in an NDI multiview box.
- **Boards:** the **Camera picture** widget shows a camera to people signed in on the HTTPS panel. Give the camera its
  switcher input number for a red or green tally border.
- **Share links:** **Make a share link** gives an address on port 8096 (plain HTTP, `share_port`) that plays one camera
  with no sign-in, to anyone on your network who has it. It can be embedded in another page. Remote access does not
  reach it, and turning it off ends it at once. The port opens when Relay starts, so restart after switching Cameras on.
- **Signage:** a screen can show a camera that has a share link (the **Camera** source). The admin preview over HTTPS
  does not draw it; the screen itself does.

### Art-Net and sACN

Watch the lighting network itself, whatever console drives it, and bring up house lights or black out when the console
cannot. Switch **Art-Net and sACN** on in the Modules page, then add up to 16 universes on the **DMX network** page
(Art-Net counts them from 0, sACN from 1).

- **Monitor:** each universe shows its sources, their priority, its levels, and whether it has stopped or two sources are
  fighting over it. Mark a universe **Alert if it stops** and choose an alert button: it flashes when that universe has
  been silent for five seconds during a scheduled service.
- **Snapshots:** set the look on the console and **Capture what is on now** (up to 24). Choose one as **House lights**.
- **House lights, blackout, recall:** each asks you to confirm and is sent until **Release to the console**. Boards have
  a **DMX look** button that asks for a second tap.
- **sACN** receivers follow Relay while its priority (150) is above the console's. **Art-Net has no priority:** the node
  merges Relay with the console, so set the node to latest-takes-precedence, or a blackout cannot darken what the console
  still holds up.
- Leave **Send to** empty for Art-Net broadcast and sACN multicast, or give one node's address. A console on the Relay
  computer itself is heard, but looks sent to that computer's own address may not reach other software on it.

### UPS monitoring

Switch **UPS monitoring** on, then add each UPS by its address on the **UPS** page. Relay asks it over **SNMP v2c**
(UPS-MIB, or APC PowerNet) for its power source, battery, run time and load, records what changes, and flashes the
alert button you name (default "Power") while one is on battery, low or not answering. It only reads: nothing is shut
down or switched. Turn SNMP v2c on in the UPS's network card and use a read-only community string. SNMP v3 is not
supported.

### Furman power sequencers

Sequence Furman Contractor Series outlets (CN-1800S, CN-2400S) on and off and watch their power. Switch **Furman power
sequencers** on in the Modules page.

- **Cable:** RS-232 on the sequencer's DE-9 port, straight through (2 to 2, 3 to 3, 5 to 5; not a null modem), to a serial
  server (for example a Waveshare RS232/485/422 to PoE ETH) or to the Relay computer.
- **Line:** 19200 baud, 8 data bits, no parity, 1 stop bit, no flow control. On a serial server, set this on the server
  and run it as a TCP server.
- **Sequencer:** on the primary, **DIP switch 8 on** (primary mode) and the **key switch in REMOTE**, or it ignores Relay.
- **Relay:** add the connection under **System > Connections** (kind serial), then choose it on the **Power** page.
  **Test connection** on the Modules page shows the primary's model, serial number and firmware.

The page lists every sequencer in the chain with its three DELAY outlets, voltage, current and power, and offers sequence
on, sequence off, all off and single outlets. The alert button you name flashes on a protection fault, an active force
off input, a key switch out of REMOTE or a sequencer that stops answering. The line takes one request at a time, so a
command given while a sequence is running waits until the sequence is done, **all off included**: use the front panel or
the force off input for an emergency. Not yet tried on a real sequencer.

### Network discovery

Switch **Network discovery** on and press **Find devices** on the **Discovery** page. Relay looks at the networks this
computer is on, and at any other private range you add, up to 2,048 addresses at a time. It lists every device with what it
seems to be, how sure it is and why. **Add** puts a device in the module that works with it and switches that module on.
It only asks questions, and it looks only when you press the button.

Separately, give it private address ranges to watch (no wider than /22, at most 1,024 addresses). Relay asks every address
over SNMP v2c, reads hardware addresses and LLDP neighbours from those that answer, and adds them to the Network map with
when each was last seen. It watches nothing until a range is set.

### UniFi

Switch **UniFi** on, then give it the console's address and a read-only API key under **Network → UniFi console**
(make the key on the console under Control Plane, Integrations). The first time, Relay shows the console's certificate
fingerprint there: check it against what your browser shows and choose **Trust this certificate**. Relay then reads the
internet's health, the switches and access points, Wi-Fi and who is on the network, and draws them on the Network map.
It never changes anything on the console. A local read-only user is optional and makes joins show within seconds.

### Signal map

Switch **Signal map** on and paste your patch list (channel, name, port, socket, upstream) on the **Signal map** page,
or read one from a desk's show file. Each line is checked against the live Dante routing, so you see what is not on the
network, what nobody receives and what cannot resolve. Without Dante on, the list shows as pasted.

### Racks and the network's paperwork

- **Rack layout** (under System): lay gear out in each rack to scale, front and back, and cable port to port.
- **Network → Print and labels:** patch sheet, cable list and cable labels, on screen, as CSV or on label sheets.
- **Network → Alerts and snapshots:** choose which problems flash an alert button; save a known-good snapshot and see
  what differs from it.
- **Network → Pre-service check:** pick the expected route preset for each kind of route and see what differs.

### Sound log and alerts

On the Audio input page, Relay can save each sound meter's level once a second for every service, with the Planning
Center item that was live. The page shows each service's A and C averages (averaged as energy), peaks and time over your
marks, the same by plan item, recent services side by side, and CSV downloads. It can flash an alert button when a
calibrated room meter stays over its limit, or the stream mix is too quiet or clips. Rehearsals are left out.

### Song key out

Switch on **Song key out** to send the live song's key to the front-of-house rig, for a tuner or effects preset. The key
comes from the Planning Center plan and is sent once when a song goes live (or ProPresenter shows it), as OSC
(`/key <name> <pitch class>` and `/key/pc <pitch class>`), as a MIDI program change on a port of the Relay computer, or
over network MIDI (rtpMIDI). A key that cannot be read as one key, such as `G/B`, sends nothing.

### REAPER service projects

With the Relay Helper on a REAPER computer, Relay can make a project folder and `.RPP` file for each coming service and
open it. An existing project is never overwritten without asking. Setup is in [docs/helper.md](docs/helper.md).

### Ableton Live

With the Relay Helper on the Live computer and Relay's script chosen in Live, Relay shows what Live is doing and which
song marker (bridge, chorus) it is in, and can play, stop, jump to a marker, fire a scene, mix, and open or quit Live.
Setup is in [docs/helper.md](docs/helper.md#ableton-version-1).

### Spotify and Apple Music

With the Relay Helper on the Mac that plays the music, Relay shows what Spotify and Apple Music are playing and can
play, pause, skip, set the volume and start a playlist. Setup is in [docs/helper.md](docs/helper.md#music-version-1).

The modules below are switched on the same way, from the **Modules** page.

### Audio Mixers

Mirrors and controls Allen & Heath, Behringer, Midas and Yamaha sound desks: channel names, mutes, faders and scenes on
screens and boards.

On an Avantis with **Also read faders and scene names over AH-Net** turned on, the **Channel** tab shows one input as the
console holds it: preamp, filters, gate, inserts, EQ, compressor, delay, sends and routing. It is a view only: it never
changes the desk.

### Dante

Finds the Dante devices on the network, lists their transmit channels and checks that Relay can reach them. Setup is in
the [user guide](docs/guide/src/55-dante.md).

### ProPresenter

Follows ProPresenter's slides: lyrics and timers on panels and screens, control, the slide view, lobby rotation and
slide-note tags. Setup is in the [user guide](docs/guide/src/54-propresenter.md).

### Planning Center Services LIVE

Shows today's service plan and its live item on caption panels, lets chosen panels move Services LIVE on, and puts the
full rundown on screens. Setup is in the [user guide](docs/guide/src/52-planning-center.md).

### Parent paging

Kids workers page a parent from their room's page: the child's Check-Ins security code goes to a ProPresenter message,
never the child's name. See the [user guide](docs/guide/src/51-panels.md) for paging from a panel.

### OBS Studio

Shows whether OBS is streaming and recording and how healthy it is, switches scenes, and sends captions into the stream.

### YouTube

Shows whether the church's channel is live and how many are watching, and schedules its live streams ahead of time. It
can also check that the stream you expect is the one that is live. See the
[user guide](docs/guide/src/65-stream-and-alert-checks.md).

### REAPER

Starts and stops REAPER recording with the service, drops a marker for each song, and warns when a track is not armed or
goes silent.

### Cameras and tally

The Blackmagic module works with ATEM switchers (tally on camera screens; cut, take, fade and macros), HyperDeck
recorders and Videohubs. The Tally Arbiter module shows the tally it serves (ATEM, OBS, vMix and others) on Relay's
camera screens.

### Sound level

Shows the level Open Sound Meter measures in the room, or a remote ProdMesh analyser's level, loudness and spectrum,
next to Relay's own meter. See the [user guide](docs/guide/src/57-sound.md).

### RF monitor

Watches the wireless mic frequencies with an RTL-SDR and alerts when one drops out. A **Wireless mic levels** widget
on Boards shows the roster live, read only, on a crew board or a screen. With the Crew app on, choose an **Audio
position**: its people on today's plan are told about dropouts and unknown carriers, and **Check before service** puts
each mic's pass or fail on that position's checklist.

### Intercom

Crew intercom on phones over the church network, using a media server Relay runs itself.

### Intercom remote

Lets allowed crew use the intercom from outside the building, through Cloudflare Realtime. See the
[user guide](docs/guide/src/35-remote-access.md).

### Talkback

Transcribes the crew's talkback mic on a session of its own, apart from the caption feed.

### Remote access

Gives the viewer links an internet address, so people off the venue's Wi-Fi can follow along. See the
[user guide](docs/guide/src/35-remote-access.md).

### Crew app

An installable page for the crew, signed in with a Relay account, that shows the plan and hosts the other crew features.

### Panel buttons

Puts your own buttons on a caption panel. Each one presses a Bitfocus Companion button or calls a webhook.

### Alert events out

Sends a webhook or an OSC message when an alert or stage message is sent or an alert is acknowledged, and shows alert
state to Bitfocus Companion. See the [user guide](docs/guide/src/53-alerts.md).

### Stage timer

A countdown or count-up clock and short messages for the people on stage, on any screen with a browser and on touch
panels. To set it up, switch it on, open its page, press **Copy display link** and open that address on the stage screen.
More is in the [user guide](docs/guide/src/51-panels.md).

### Signage

Plays your images and videos on any TV with a web browser, each screen at its own address. The
Relay Signage app ([Android and Android TV](apps/signage-android/README.md),
[iPad, iPhone and Apple TV](apps/signage-apple/README.md)) turns a device into a screen that keeps playing while Relay is off.

### Signage: web pages and YouTube

Adds web pages and YouTube videos or playlists to signage playlists. They need the internet and are skipped while a
screen cannot reach it.

---

## Live Captions & Translation

Relay still makes it effortless for everyone in the room to follow along:

- **One soundboard feed, 16 target languages.** Viewers scan a QR code and read in their language on their own phone — nothing to install, no account, no microphone access.
- **Everywhere you need text.** Phone viewer pages, browser stream overlays, ESP32 wall/stage [caption panels](firmware/relay-display/README.md), and OBS CEA-608 stream captions.
- **Built for live rooms.** Streaming word/phrase blocklist (hot-reloaded in ~2 s with no asterisks or gaps), optional transcript recording & export, and no audio kept on disk.

---

## Install

Download the installer for your platform from the [**latest release**](https://github.com/justin-small/Relay/releases/latest):

| Platform | Download |
|---|---|
| **Windows 10 / 11 (x64)** | `Relay_<version>_x64-setup.exe` |
| **macOS (Apple Silicon)** | `Relay_<version>_aarch64.dmg` |
| **macOS (Intel)** | `Relay_<version>_x64.dmg` |
| **Linux Desktop (x64)** | `Relay_<version>_amd64.AppImage` or `.deb` |
| **Headless Linux / Raspberry Pi** | `Relay-server-<tag>-linux-x64.tar.gz` or `-arm64.tar.gz` |

Launch Relay and open the operator panel — it sits in the system tray / menu bar, serves viewers on HTTP (`80` / `8080`) and the locked operator panel on HTTPS (`443` / `8443`, self-signed with a verifiable SHA-256 fingerprint), and walks you through creating the first Owner account.

> **Headless Linux service:** Unpack the server archive and run `sudo Relay-server/tools/install-service.sh` to install a sandboxed `systemd` service under an unprivileged `relay` user (`RELAY_HOME=/var/lib/relay`).
>
> **Locked out?** Reset or create an Owner locally with `relay-desktop --reset-owner <username>` (or `sudo tools/install-service.sh reset-owner <username>` on headless Linux).

For full setup, multi-NIC routing, certificates, and operator walkthroughs, see the [**Relay User Guide**](https://github.com/justin-small/Relay/releases/latest/download/Relay-User-Guide.pdf) (`docs/guide/`).

---

## Run from Source

Requires Rust (`rustup`; on Linux also `libasound2-dev`):

```bash
cd native
cargo run -p relay-server -- --app-dir ../app
```

Open `https://127.0.0.1/admin` (or `:8443` if port 443 is unavailable) on that machine to complete first-run setup. State lives per user outside the repo (`~/Library/Application Support/Relay`, `%APPDATA%\Relay`, or `~/.local/share/relay`; override with `RELAY_HOME`).

### Testing

```bash
# Rust workspace tests & lints
cd native && cargo nextest run --workspace
cd native && cargo clippy --locked --all-targets --workspace -- -D warnings

# End-to-end live server & contract test suite (Python 3.11+ venv)
.venv/bin/python tests/run_all.py

# Browser script tests
node --test tests/js/*.test.mjs
```

---

## Repository Map

```text
native/             Rust Cargo workspace: relay-server, core crates, and native/modules/<id>
app/                HTML templates, shared UI helpers & tokens, SQLite migrations, module assets
desktop/            Tauri desktop shell (tray, window, signed auto-updates)
firmware/           ESP-IDF C++ firmware for Relay caption panels (JC8012P4A1C & CrowPanel)
apps/mobile/        Expo / React Native crew app for iOS and Android
docs/               Architecture docs (docs/rust-server.md, docs/modules.md) & user guide
tests/              Live black-box server tests, JS tests, and architecture/UI contract gates
site/               Marketing website
```

---

## Security & Privacy

- **Two isolated ports:** viewers get plain HTTP with no login; `/admin` and crew tools run strictly over HTTPS with role-based permissions (`member`, `viewer`, `operator`, `admin`, `owner`), audit logging, and optional trusted-device PINs.
- **Encrypted secrets at rest:** API keys and module credentials are sealed with a machine key (`0600`) and never exposed back to browsers.
- **No audio stored:** audio is processed in memory for transcription/routing and discarded.
- **Local first:** runs on your network, with optional per-install remote viewer access that never exposes admin or green-room screens.

---

## Status & Licence

Relay is built for real church production environments and shared publicly for reference.

**All rights reserved — no licence is granted.** Interested in using Relay at your church or venue? Visit the site or email [hello@relaychurchsystems.com](mailto:hello@relaychurchsystems.com), or open an issue to start a conversation.
