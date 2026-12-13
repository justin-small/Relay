# Emulators and fakes for testing Relay (searched 2026-12-12)

Nothing here has been downloaded or run. Claims come from each project's README or repo metadata.
Relay already has `relay-mock` (docs/mock-server.md). "No licence" means do not copy its code; GPL code must not be copied into Relay.
Running any of them as a separate test program is a different matter from copying code. Read a repo before you run it.

## Your two

| Repo | What it is | Licence, last push |
|---|---|---|
| [DavidAlmeida23/x32-mixer-emulator](https://github.com/DavidAlmeida23/x32-mixer-emulator) | Python X32/M32 over OSC UDP 10023. Full parameter get/set, /node, /xremote, meters with simulated levels, 61 effects. No scenes yet. Has a read-only tool that captures a real console and compares. | GPL-3.0, 2026-11 |
| [shaelr/bmd-emulator](https://github.com/shaelr/bmd-emulator) | ATEM (31 models) and Videohub (17 plus custom) for Blackmagic's own control apps. Mac app or `node emulator.mjs`, state persists. Videohub needs port 9990, so pause Blackmagic's Videohub Server. | No licence, 2026-10 |

## By Relay integration

### Audio mixers: X32 / M32
| Found | Notes | Licence, push |
|---|---|---|
| [pmaillot/X32-Behringer](https://github.com/pmaillot/X32-Behringer) | The original C emulator (X32.c) and many OSC tools; the reference the others port. [Site](https://sites.google.com/site/patrickmaillot/x32) | GPL per README, 2026-07 |
| [lillian-alicia/x32-emulator-docker](https://github.com/lillian-alicia/x32-emulator-docker) | Maillot's emulator in Docker | GPL-3.0, 2025-02 |
| [yoda-jm/tabula](https://github.com/yoda-jm/tabula) | Go console emulator; M32-Edit connects; HTTP page lists every request it did not understand | none, 2026-12 |
| [Adam-Behr/Mixer](https://github.com/Adam-Behr/Mixer) | Includes an M32C emulator that X32-Edit and Mixing Station can use | unclear, 2026-08 |
| [Jeisecke/X32-Emulator](https://github.com/Jeisecke/X32-Emulator) | Rust desktop X32 Compact with surface and DSP (README in German) | none, 2026-12 |
| [corecoding/ShadowConsole](https://github.com/corecoding/ShadowConsole) | Simplified Python port of X32.c | none, 2026-01 |
| [burtonrodman/x32emu](https://github.com/burtonrodman/x32emu) | C#, for testing MIDI and OSC clients | none, 2026-04 |
| [ericdahl-dev/link-devices](https://github.com/ericdahl-dev/link-devices) | Has a small X32 emulator inside an ESP32 project | none, 2026-10 |

### Audio mixers: WING, Allen & Heath, Yamaha, DiGiCo
| Found | Notes |
|---|---|
| [dannyfiresnake/libwing](https://github.com/dannyfiresnake/libwing) | WING protocol library (Apache-2.0). No emulator, but a basis for one and a check on our WING fake |
| [bitfocus/companion-module-behringer-wing](https://github.com/bitfocus/companion-module-behringer-wing) | Second WING protocol reference. No WING emulator found anywhere |
| [A&H dLive MIDI over TCP spec](https://www.allen-heath.com/content/uploads/2023/05/dLive-MIDI-Over-TCP-Protocol-V1.9.pdf) | No A&H emulator on GitHub. dLive Director (official offline software) may stand in on 127.0.0.1; forum reports disagree on whether it answers MIDI ([thread](https://forums.allen-heath.com/t/director-and-midi/7220)) |
| [togrupe/dlive-midi-tools](https://github.com/togrupe/dlive-midi-tools) | A client that works with Director offline: a way to compare what we send (MIT) |
| [BrenekH/yamaha-rcp-docs](https://github.com/BrenekH/yamaha-rcp-docs) | Unofficial RCP protocol docs, for improving our fake. No Yamaha emulator found. Yamaha's editors work offline; nothing found says they accept RCP |
| [patchbaylabs/yamaha-rcp-osc-bridge](https://github.com/patchbaylabs/yamaha-rcp-osc-bridge), [bitfocus/companion-module-yamaha-rcp](https://github.com/bitfocus/companion-module-yamaha-rcp) | RCP client references |
| [bitfocus/companion-module-digico-osc](https://github.com/bitfocus/companion-module-digico-osc) | DiGiCo, not a Relay desk today. No emulator found |

### Blackmagic: ATEM, Videohub, HyperDeck
| Found | Notes | Licence, push |
|---|---|---|
| [jonknoll/pyAtemSim](https://github.com/jonknoll/pyAtemSim) | Python ATEM Television Studio HD. A third-party note says input numbers can be wrong | MIT, 2026-11 |
| [Dev1an/Atem-Simulator](https://github.com/Dev1an/Atem-Simulator) | Swift, keeps ATEM Software Control connected; not full function | none, 2019-11 |
| [Dev1an/Swift-Atem](https://github.com/Dev1an/Swift-Atem) | Both sides of the ATEM protocol, to build a fuller fake | MIT, 2026-06 |
| [LibAtem/AtemProxy](https://github.com/LibAtem/AtemProxy) | ATEM proxy, serves clients from a real switcher; early prototype | LGPL-3.0, 2022-01 |
| [LouiseLvt/bmd-videohub-emulator](https://github.com/LouiseLvt/bmd-videohub-emulator) | Videohub on 9990 with web panel, lock buttons, REST, no dependencies. Good candidate for our Videohub route gap | none, 2026-11 |
| [peschuster/VideoHub-Simulator](https://github.com/peschuster/VideoHub-Simulator) | C++/Qt Videohub with Bonjour | none, 2019-02 |
| [johnellmore/bm-design-videohub-simulator](https://github.com/johnellmore/bm-design-videohub-simulator) | Small Node Videohub | none, 2016-05 |
| [mint-dewit/hyperdeck-server-connection](https://github.com/mint-dewit/hyperdeck-server-connection) | TypeScript library that emulates a HyperDeck | MIT, 2025-05 |
| [mochouinard/python-hyperdeck-server](https://github.com/mochouinard/python-hyperdeck-server) | Pi HyperDeck emulator that plays files; prototype | GPL-3.0, 2020-11 |
| [josh23french/fakedeck](https://github.com/josh23french/fakedeck) | Go HyperDeck emulator | none, 2021-03 |
| [Blackmagic developer manuals](https://www.blackmagicdesign.com/developer/products/atem/sdk-and-software) | Official protocol documents and SDK | |

### Cameras (ONVIF / RTSP). Relay has tests/_fake_camera.py, not in relay-mock
| Found | Notes | Licence, push |
|---|---|---|
| [GyeongHoKim/onvif-simulator](https://github.com/GyeongHoKim/onvif-simulator) | Go, Profile S, discovery, auth, built-in RTSP looping an mp4. Strongest fit | MIT, 2026-07 |
| [nie2100/vircam-nvr-sim](https://github.com/nie2100/vircam-nvr-sim) | Python, discovery, H.264/H.265/MJPEG, fault injection (wrong password, slow). Chinese README | MIT, 2026-09 |
| [daniela-hase/onvif-server](https://github.com/daniela-hase/onvif-server) | Wraps any RTSP stream as an ONVIF device | MIT, 2026-05 |
| [roleoroleo/onvif_simple_server](https://github.com/roleoroleo/onvif_simple_server) | Small C ONVIF server, Profile S and T | GPL-3.0, 2026-12 |
| [bugrauluyurt/onvif-devices](https://github.com/bugrauluyurt/onvif-devices) | Docker cameras each with own IP (macvlan, needs Linux) | none, 2026-09 |
| [bluenviron/mediamtx](https://github.com/bluenviron/mediamtx) | RTSP/WebRTC server; feed with ffmpeg test pattern | MIT, active |
| [BreeeZe/rpos](https://github.com/BreeeZe/rpos), [mpromonet/v4l2onvif](https://github.com/mpromonet/v4l2onvif) | Real ONVIF servers for Pi / V4L2 | see repo |

### Wireless mics (Relay supports Shure only)
| Found | Notes |
|---|---|
| [karlcswanson/micboard](https://github.com/karlcswanson/micboard), [mcschobert/micboard](https://github.com/mcschobert/micboard) | Shure monitor, MIT. Read its developer docs for a demo mode (not confirmed) |
| [ULX-D strings](https://goknight.com/content/documentation/ULXD_command-strings_en-US%20%281%29.pdf), [SLX-D strings](https://goknight.com/content/documentation/SLXD_command-strings_en-US.pdf) | Protocol text on TCP 2202, for extending our fake. No Shure emulator found |
| [Shure Wireless Workbench](https://www.shure.com/en-US/products/software/wwb) | Offline virtual devices live inside WWB only; nothing says they answer on the network |
| [Sennheiser Control Cockpit demo mode](https://docs.cloud.sennheiser.com/en-us/control-cockpit/control-cockpit/activating-demo-mode.html), [SSC spec](https://www.sennheiser.com/globalassets/digizuite/47000-en-ew-dx_sound_control_protocol_3_0_x.pdf) | Only relevant if Relay adds Sennheiser |

### Dante
| Found | Notes |
|---|---|
| [teodly/inferno](https://github.com/teodly/inferno) ([GitLab](https://gitlab.com/lumifaza/inferno), [network-audio/inferno](https://github.com/network-audio/inferno)) | Unofficial Dante device in Rust, GPL-3/AGPL-3. A second, independent device to test against. Needs a PTP daemon. Legal grey area. Relay issue #144 already discusses it |
| [stanelie/netaudio-controller](https://github.com/stanelie/netaudio-controller), [netaudio](https://github.com/chris-ritsen/network-audio-controller) | Controller side, protocol reference (second link from memory, unchecked) |
| [Dante Virtual Soundcard](https://www.audinate.com/dante-virtual-soundcard) | Official, paid; a real Dante endpoint on a computer |

### Lighting
| Found | Notes |
|---|---|
| [mcallegari/qlcplus](https://github.com/mcallegari/qlcplus) | Free; run the real program headless and test against it |
| [Tidwell/thelightingcontrollerclient](https://github.com/Tidwell/thelightingcontrollerclient) | Client plus link to the public protocol PDF. No TLC emulator found; ShowXpress itself has a free demo (unchecked) |
| [cbdevnet/midimonster](https://github.com/cbdevnet/midimonster), [OLA](https://www.openlighting.org/ola/) | OSC / Art-Net / sACN translate and receive |
| [Lightkey](https://lightkeyapp.com) , Vista | No emulator found; the vendors' own software in demo mode is the test (unchecked) |

### OBS, ProPresenter, REAPER, Open Sound Meter
| Found | Notes |
|---|---|
| OBS Studio itself, [protocol](https://github.com/obsproject/obs-websocket) | Free and scriptable; the best "emulator". No mock server found. [pr0pz/obs-websocket-tester](https://github.com/pr0pz/obs-websocket-tester) pokes a server by hand |
| [jeffmikels/ProPresenter-API](https://github.com/jeffmikels/ProPresenter-API) | Protocol docs and OpenAPI file, can drive a generic mock. No ProPresenter emulator found. ProPresenter itself runs unregistered with a watermark (unchecked) |
| [akael888/propre-sim](https://github.com/akael888/propre-sim) | Slide editor simulator, not a network fake |
| REAPER itself | Free to evaluate, runs on all three platforms |
| OpenSoundMeter itself | No fake found beyond ours |

### Planning Center, YouTube, Tally Arbiter, ProdMesh, UniFi
| Found | Notes |
|---|---|
| [Mockoon YouTube sample](https://mockoon.com/mock-samples/googleapiscom-youtube), [WireMock YouTube](https://library.wiremock.org/catalog/api/g/googleapis.com/googleapis-com-youtube) | Canned YouTube Data API v3 |
| [planningcenter/developers](https://github.com/planningcenter/developers) | Official API docs. No Planning Center mock found |
| [josephdadams/TallyArbiter](https://github.com/josephdadams/TallyArbiter) | Run the real server (free) |
| [prodmesh/prodmesh-rta](https://github.com/prodmesh/prodmesh-rta) | Run the real capture app; it streams over WebSocket |
| UniFi | No emulator found |

### NDI, intercom, push, general
| Found | Notes |
|---|---|
| [NDI Test Patterns](https://docs.ndi.video/all/using-ndi/ndi-tools/ndi-tools-for-mac/test-patterns), [NDI Signal Generator](https://apps.apple.com/us/app/ndi-signal-generator/id1080186452) | Free NDI sources (Windows / Mac); no Linux one found |
| [lk perf load-test](https://github.com/livekit/livekit-cli) | Simulated publishers and listeners for Intercom |
| [xocotrop/poc-web-push-mock](https://github.com/xocotrop/poc-web-push-mock) | A proof of concept for push testing |
| [babikov/mirage-api](https://github.com/babikov/mirage-api), [nexdeve/nexmock](https://github.com/nexdeve/nexmock), [Mockoon](https://mockoon.com) | Generic OpenAPI mocks |
| [stingalleman/awesome-audiovisual](https://github.com/stingalleman/awesome-audiovisual), [Mo-way/awesome-aoip](https://github.com/Mo-way/awesome-aoip) | Lists to browse |
| [Blender lighting visualizer](https://extensions.blender.org/add-ons/lighting-visualizer/) | Receives sACN / Art-Net |
| [space928/VMix](https://github.com/space928/VMix), [nizar2104/xone96-mixer-emulator](https://github.com/nizar2104/xone96-mixer-emulator) | Came up in searches; unlikely to help (VMix is Yamaha 02R only, Xone:96 is a browser DJ mixer) |

## Every GitHub search hit, unfiltered
Top 15 per query. Many are unrelated name matches; left in for you to judge.

### x32 emulator

- [corecoding/ShadowConsole](https://github.com/corecoding/ShadowConsole) — 0★, 2026-01. An X32 emulator that allows you to use X32-Edit and X32-Mix with REAPER
- [ericdahl-dev/link-devices](https://github.com/ericdahl-dev/link-devices) — 0★, 2026-10. Ableton Link tempo-sync hardware devices: X32Link (ESP32-S3) firmware + X32 emulator + shared pure modules; ESP32-P4 hub

### x32-emulator

- [xn--nding-jua/X86-on-X32](https://github.com/xn--nding-jua/X86-on-X32) — 5★, 2025-07. Running QEMU and some additional projects to run emulated x86 on Behringers X32
- [Jeisecke/X32-Emulator](https://github.com/Jeisecke/X32-Emulator) — 0★, 2026-12. 
- [corecoding/ShadowConsole](https://github.com/corecoding/ShadowConsole) — 0★, 2026-01. An X32 emulator that allows you to use X32-Edit and X32-Mix with REAPER
- [DavidAlmeida23/x32-mixer-emulator](https://github.com/DavidAlmeida23/x32-mixer-emulator) — 0★, 2026-11. Python emulator of the Behringer X32/M32 mixing console (OSC/UDP), based on pmaillot/X32-Behringer. Not affiliated with 
- [lillian-alicia/x32-emulator-docker](https://github.com/lillian-alicia/x32-emulator-docker) — 1★, 2025-02. A docker container running Patrick-Gilles Maillot's X-32 Emulator, used for development and testing code for the Behring
- [Step0491/Emux32](https://github.com/Step0491/Emux32) — 0★, 2026-11. Emux32, an emulator-translator for x32 game on x64 cpu devices
- [burtonrodman/x32emu](https://github.com/burtonrodman/x32emu) — 0★, 2026-04. an emulator of the Behringer X32 for the purpose of testing MIDI and OSC clients
- [yoda-jm/tabula](https://github.com/yoda-jm/tabula) — 0★, 2026-12. Tools for Behringer X32 / Midas M32 consoles in Go: OSC console emulator, remote web GUI, show recording and replay.
- [ericdahl-dev/link-devices](https://github.com/ericdahl-dev/link-devices) — 0★, 2026-10. Ableton Link tempo-sync hardware devices: X32Link (ESP32-S3) firmware + X32 emulator + shared pure modules; ESP32-P4 hub
- [Boonk8812/EmulatorVMBox](https://github.com/Boonk8812/EmulatorVMBox) — 0★, 2024-01. This piece of software emulates 4k, 8k, 16k, 24k, 32k, 64k, 68k, 128k, x16, x32, x64, x86 PC and Mac and computer emulat

### x32 simulator

- (no results)

### X32 OSC emulator

- (no results)

### xair emulator

- (no results)

### behringer wing

- [bitfocus/companion-module-behringer-wing](https://github.com/bitfocus/companion-module-behringer-wing) — 26★, 2026-12. 
- [dannyfiresnake/libwing](https://github.com/dannyfiresnake/libwing) — 16★, 2026-10. Library and tools for accessing the Behringer Wing digital mixer.
- [OpenMixerProject/OpenWING](https://github.com/OpenMixerProject/OpenWING) — 17★, 2026-11. Linux and Custom Firmware for the Behringer WING Audio-Mixing-Console
- [ralfferreira/behringer-wing-mcp](https://github.com/ralfferreira/behringer-wing-mcp) — 10★, 2026-09. Model Context Protocol server for Behringer WING digital mixers over OSC/UDP.
- [xn--nding-jua/WingCard](https://github.com/xn--nding-jua/WingCard) — 11★, 2025-02. A DIY card for the Behringer WING
- [austinginn/AM-WING](https://github.com/austinginn/AM-WING) — 5★, 2024-12. RT Latency documentation for the Behringer WING
- [xelarep/WingTools](https://github.com/xelarep/WingTools) — 3★, 2026-02. Some tools around the Behringer Wing
- [Gr3uc3anu/Behringer-Wing-Compact](https://github.com/Gr3uc3anu/Behringer-Wing-Compact) — 3★, 2025-12. Creating Automated Console Templates
- [austinginn/WING-to-LiveTrax](https://github.com/austinginn/WING-to-LiveTrax) — 5★, 2025-07. A cross platform app that integrates the Behringer WING with Harrison LiveTrax
- [O-Tom/wing-esp](https://github.com/O-Tom/wing-esp) — 3★, 2026-04. Wireless access enabler device for Behringer WING mixing console
- [arashiyama/wing-mcp](https://github.com/arashiyama/wing-mcp) — 3★, 2026-12. MCP server for controlling a Behringer WING console over the network
- [lightfreakDE/behringerWingTheaterSoftware](https://github.com/lightfreakDE/behringerWingTheaterSoftware) — 0★, 2026-12. 
- [Bibliophage305/BehringerWingSDCardReader](https://github.com/Bibliophage305/BehringerWingSDCardReader) — 1★, 2026-06. 
- [bawaaaaah/wing-mcp-server](https://github.com/bawaaaaah/wing-mcp-server) — 6★, 2026-12. MCP server and web dashboard for the Behringer WING digital mixing console, over its OSC control and binary metering pro
- [AC-Dubnica/wing-trainer](https://github.com/AC-Dubnica/wing-trainer) — 0★, 2026-11. Behringer WING rehearsal software

### allen heath emulator

- (no results)

### allen heath simulator

- (no results)

### dlive midi

- [togrupe/dlive-midi-tools](https://github.com/togrupe/dlive-midi-tools) — 61★, 2026-11. Python based tool to prepare channel lists for Allen & Heath dLive, Avantis, SQ  & many other Audio Consoles .
- [nerdysoundguy/dLive_MIDI_Controller](https://github.com/nerdysoundguy/dLive_MIDI_Controller) — 6★, 2021-02. Arduino code for dLive MIDI Controller
- [michaelkeithlewis/dlive-midi-bridge](https://github.com/michaelkeithlewis/dlive-midi-bridge) — 5★, 2026-10. RTP-MIDI to Allen & Heath dLive TCP bridge — eliminate the Mac Mini
- [royal-danza/dlive-hex-gen](https://github.com/royal-danza/dlive-hex-gen) — 0★, 2026-08. dLive MIDI over TCP/IP Hex Generator

### yamaha mixer emulator

- (no results)

### yamaha rcp

- [bitfocus/companion-module-yamaha-rcp](https://github.com/bitfocus/companion-module-yamaha-rcp) — 41★, 2026-12. 
- [BrenekH/yamaha-rcp-docs](https://github.com/BrenekH/yamaha-rcp-docs) — 46★, 2024-03. Unofficial documentation for Yamaha's mixer control protocol
- [patchbaylabs/yamaha-rcp-osc-bridge](https://github.com/patchbaylabs/yamaha-rcp-osc-bridge) — 2★, 2026-12. Connects to Yamaha consoles and creates bi-directional real-time OSC messages
- [TechnoMarc3/yamaha_rcp_flutter](https://github.com/TechnoMarc3/yamaha_rcp_flutter) — 0★, 2025-04. 
- [BrenekH/yamaha-rcp-rs](https://github.com/BrenekH/yamaha-rcp-rs) — 1★, 2025-01. Remote control of Yamaha mixing consoles using TCP/IP networking in Rust.
- [bodiemaas/yamaha-rcp-test](https://github.com/bodiemaas/yamaha-rcp-test) — 0★, 2022-08. 
- [vk0eppel/Yamaha-RCP-Chataigne-Module](https://github.com/vk0eppel/Yamaha-RCP-Chataigne-Module) — 1★, 2026-09. A Chataigne custom module to control Yamaha digital consoles over the Remote Control Protocol (RCP).
- [bitfocus/companion-module-stagetec-rcp](https://github.com/bitfocus/companion-module-stagetec-rcp) — 1★, 2026-12. Bitfocus Companion Module for Stagetec XDIP & NXC-T via Yamaha RCP

### digico osc

- [bitfocus/companion-module-digico-osc](https://github.com/bitfocus/companion-module-digico-osc) — 11★, 2026-11. 
- [Brendenfriedel/DiGiVor](https://github.com/Brendenfriedel/DiGiVor) — 3★, 2026-04. DiGiCo OSC converter for Vor
- [mikewoodld/DigicOSC](https://github.com/mikewoodld/DigicOSC) — 6★, 2022-06. Unofficial and incomplete - logging Digico SD series OSC and other network stuff as I discover it
- [btownsdin/micboard-digico-osc](https://github.com/btownsdin/micboard-digico-osc) — 0★, 2026-08. 
- [velocity23/digico-osc-passthru](https://github.com/velocity23/digico-osc-passthru) — 1★, 2024-05. A simple utility to allow multiple OSC clients to connect to a DiGiCo console.
- [MeestorX/companion-module-digico-osc](https://github.com/MeestorX/companion-module-digico-osc) — 0★, 2026-10. A module for controlling DiGiCo SD and Quantum digital mixers
- [mcaney006/ai-foh-engine](https://github.com/mcaney006/ai-foh-engine) — 1★, 2026-09. Open-source FOH analysis and bounded mix-move engine. C++ DSP kernel + Rust listen/reason/mix/verify. DiGiCo OSC dry-run

### bmd-emulator

- [LordNed/J3D-Model-Viewer](https://github.com/LordNed/J3D-Model-Viewer) — 20★, 2018-01. This project uses the JStudio library to load .bmd and .bdl models and apply bone and texture animations to them. It als
- [shaelr/bmd-emulator](https://github.com/shaelr/bmd-emulator) — 0★, 2026-10. Emulated Blackmagic ATEM switchers and Videohub routers for programming shows in ATEM Software Control and Videohub Cont
- [LouiseLvt/bmd-videohub-emulator](https://github.com/LouiseLvt/bmd-videohub-emulator) — 0★, 2026-11. emulator for BMD's videohub with complete API and GUI

### atem emulator

- (no results)

### atem simulator

- [Dev1an/Atem-Simulator](https://github.com/Dev1an/Atem-Simulator) — 74★, 2019-11. Simulates an Atem switcher
- [jonknoll/pyAtemSim](https://github.com/jonknoll/pyAtemSim) — 24★, 2026-11. Python Implementation of an ATEM simulator

### atem proxy

- [LibAtem/AtemProxy](https://github.com/LibAtem/AtemProxy) — 13★, 2022-01. Avoids ATEM client connection limits by acting as a proxy that forwards and redistributes commands
- [steijehillewaert/atem-proxy](https://github.com/steijehillewaert/atem-proxy) — 0★, 2026-10. Native macOS proxy for Blackmagic ATEM switchers: share one ATEM connection with many clients, for multiple ATEMs.
- [bent-coder/agent_node_script_atem-proxy](https://github.com/bent-coder/agent_node_script_atem-proxy) — 0★, 2026-03. This is a script for an agent node to let the server connect to an atem on the nodes local network.

### videohub emulator

- [LouiseLvt/bmd-videohub-emulator](https://github.com/LouiseLvt/bmd-videohub-emulator) — 0★, 2026-11. emulator for BMD's videohub with complete API and GUI

### videohub simulator

- [johnellmore/bm-design-videohub-simulator](https://github.com/johnellmore/bm-design-videohub-simulator) — 7★, 2016-05. Node.js simulation of a Blackmagic Design Videohub's API.

### videohub

- [TensaikunYT/Videohub](https://github.com/TensaikunYT/Videohub) — 778★, 2026-11. 
- [cacity/VideoHub](https://github.com/cacity/VideoHub) — 206★, 2026-12. VideoHub 是一款本地化多平台视频处理与智能剪辑工具，支持 YouTube、抖音/TikTok、Instagram、Bilibili 和 Twitter/X，提供视频下载、Whisper 转写、字幕翻译与润色、多模型 AI 配音、影视
- [sharadbhat/VideoHub](https://github.com/sharadbhat/VideoHub) — 89★, 2023-02. A rough replica of YouTube with Flask and MySQL
- [dirge2024/VideoHub](https://github.com/dirge2024/VideoHub) — 94★, 2026-10. 一个面向长视频内容理解的 Video Agent 平台。
- [gfto/videohubctrl](https://github.com/gfto/videohubctrl) — 27★, 2020-10. videohubctrl can be used to control Blackmagic Design Videohub SDI router device over the network.
- [peschuster/VideoHub-Simulator](https://github.com/peschuster/VideoHub-Simulator) — 15★, 2019-02. Simulator for Blackmagic Design VideoHubs (for development of custom client software without access to VideoHub hardware
- [lmginc/io-videohub](https://github.com/lmginc/io-videohub) — 13★, 2019-01. Black Magic Videohub driver for iojs and node.js
- [nocarryr/vidhub-control](https://github.com/nocarryr/vidhub-control) — 16★, 2024-09. Control Smart Videohub Devices
- [rwindwh/videohub](https://github.com/rwindwh/videohub) — 7★, 2018-12. Videohub: Java开源视频播放网站
- [bitfocus/companion-module-bmd-videohub](https://github.com/bitfocus/companion-module-bmd-videohub) — 7★, 2026-12. 
- [weilin9999/VideoHubGo](https://github.com/weilin9999/VideoHubGo) — 14★, 2022-08. 该项目使用Go语言编写的视频网站后端框架 ，使用GO+Gin+Gorm+Redis框架。GoLang Video Back-End ,The projectis make GoLang program,this project uses G
- [jnimmo/hass-smartvideohub](https://github.com/jnimmo/hass-smartvideohub) — 5★, 2026-12. Home Assistant integration for the Blackmagic Smart Videohub
- [Sodermalmskyrkan/BMDVideohubClient-Arduino-Library](https://github.com/Sodermalmskyrkan/BMDVideohubClient-Arduino-Library) — 0★, 2012-08. Arduino Library for Blackmagic Designs Videohubs
- [moschopsuk/ndi-router](https://github.com/moschopsuk/ndi-router) — 34★, 2020-02. NDI router that use the blackmagic videohub protocol
- [behappiness/ATEM-AudioHub](https://github.com/behappiness/ATEM-AudioHub) — 6★, 2025-02. An ATEM VideoHub-like app for audio routing with ATEM devices

### hyperdeck emulator

- [josh23french/fakedeck](https://github.com/josh23french/fakedeck) — 1★, 2021-03. HyperDeck Emulator (and library that will move to its own package at some point)

### hyperdeck server

- [mint-dewit/hyperdeck-server-connection](https://github.com/mint-dewit/hyperdeck-server-connection) — 11★, 2025-05. Typescript Node.js library for emulating a Blackmagic Hyperdeck
- [mochouinard/python-hyperdeck-server](https://github.com/mochouinard/python-hyperdeck-server) — 3★, 2020-11. 

### hyperdeck

- [bitfocus/companion-module-bmd-hyperdeck](https://github.com/bitfocus/companion-module-bmd-hyperdeck) — 15★, 2026-10. 
- [LA1TV/Hyperdeck-JS-Lib](https://github.com/LA1TV/Hyperdeck-JS-Lib) — 28★, 2023-05. A javascript library for communication with the Blackmagic Hyperdeck.
- [Sofie-Automation/sofie-hyperdeck-connection](https://github.com/Sofie-Automation/sofie-hyperdeck-connection) — 6★, 2026-07. Sofie HyperDeck Connection: A Part of the Sofie TV Studio Automation System
- [jmew24/blackmagic-hyperdeck-ui](https://github.com/jmew24/blackmagic-hyperdeck-ui) — 27★, 2026-03. Control a BlackMagic HyperDeck remotely from a web interface.
- [mint-dewit/hyperdeck-server-connection](https://github.com/mint-dewit/hyperdeck-server-connection) — 11★, 2025-05. Typescript Node.js library for emulating a Blackmagic Hyperdeck
- [iamjohnbarker/button-switch](https://github.com/iamjohnbarker/button-switch) — 47★, 2022-12. Control your ATEM and HyperDeck with a USB device
- [peschuster/casparcg-hyperdeck](https://github.com/peschuster/casparcg-hyperdeck) — 32★, 2022-12. Hyperdeck "interface" for CasparCG to enable integration in BMD ATEM switchers.
- [jcalado/hyperdeckctl](https://github.com/jcalado/hyperdeckctl) — 8★, 2020-10. Blackmagic Design Hyperdeck controller
- [hideakitai/HyperDeck](https://github.com/hideakitai/HyperDeck) — 8★, 2021-04. BlackMagic Design HyperDeck controller for Arduino via TCP
- [mochouinard/python-hyperdeck-server](https://github.com/mochouinard/python-hyperdeck-server) — 3★, 2020-11. 
- [FlantasticDan/pyperdeck](https://github.com/FlantasticDan/pyperdeck) — 2★, 2023-09. Python interface for Blackmagic Design HyperDeck recorders.
- [cjellison90/panel-for-hyperdeck](https://github.com/cjellison90/panel-for-hyperdeck) — 5★, 2025-11. Cross-platform browser control for Blackmagic HyperDecks
- [TelioTortay/ATEMLogger](https://github.com/TelioTortay/ATEMLogger) — 15★, 2024-12. Automatically generates logs and EDL from an ATEM and a HyperDeck
- [lucas-romanenko/bmdwire](https://github.com/lucas-romanenko/bmdwire) — 11★, 2026-11. Python libraries for Blackmagic broadcast hardware: ATEM switchers, HyperDeck recorders, Ultimatte keyers and Videohub r
- [ThomasPaillet/HyperDeck-Controller](https://github.com/ThomasPaillet/HyperDeck-Controller) — 6★, 2026-04. Blackmagic HyperDeck Remote

### blackmagic emulator

- (no results)

### obs-websocket server

- [BarRaider/obs-websocket-dotnet](https://github.com/BarRaider/obs-websocket-dotnet) — 261★, 2026-09. C# .NET library to communicate with an obs-websocket server
- [Elektordi/obs-websocket-py](https://github.com/Elektordi/obs-websocket-py) — 275★, 2024-08. Python library to communicate with an obs-websocket server (for OBS Studio)
- [acdvs/TD-OBSWebSocket](https://github.com/acdvs/TD-OBSWebSocket) — 7★, 2026-04. A packaged TouchDesigner component that connects to an OBS WebSocket server to send requests and receive events.
- [zxc90836/OBS_websocket_server](https://github.com/zxc90836/OBS_websocket_server) — 1★, 2022-12. 
- [ztchary/obsctl](https://github.com/ztchary/obsctl) — 0★, 2026-09. command line utility to interact with obs websocket server
- [UUoocl/Connect-OBS-to-OBS](https://github.com/UUoocl/Connect-OBS-to-OBS) — 0★, 2025-07. Connect local OBS browser sources to a remote OBS WebSocket Server
- [UUoocl/set-websocket-server](https://github.com/UUoocl/set-websocket-server) — 0★, 2025-11. A page to configure the OBS WebSocket Server and open OBS 
- [UUoocl/OSC_to_OBS_WebSocket](https://github.com/UUoocl/OSC_to_OBS_WebSocket) — 1★, 2024-07. An Electron App to route messages between ZoomOSC and OBS WebSocket Server
- [prince11jose/ndi-monitor-site](https://github.com/prince11jose/ndi-monitor-site) — 0★, 2026-07. Landing page for NDI Monitor - multiview NDI grid monitor with OBS WebSocket server
- [discharge97/twitchBot_obsWebSocket](https://github.com/discharge97/twitchBot_obsWebSocket) — 0★, 2022-12. Combineing Twitch chat commands with obs websocket server to change scenes and/or sources.
- [logbyjungle/ObsSaveReplay](https://github.com/logbyjungle/ObsSaveReplay) — 0★, 2025-09. saves obs's replay buffer with the pause button(fn+home) using obs websocket server
- [ddarbs/D2OBSTwitchChatBot](https://github.com/ddarbs/D2OBSTwitchChatBot) — 0★, 2025-09. Scene switcher based on matched phrases from Twitch chat using OBS WebSocket server via https://github.com/BarRaider/obs
- [Zed-CSP/macroBridge](https://github.com/Zed-CSP/macroBridge) — 0★, 2026-09. For bridging macro signals across Multi-Streaming PC setups. Change windows desktops natively while switching OBS websoc

### obs websocket mock

- (no results)

### fake obs

- [tier4/fake_obstacle_perception](https://github.com/tier4/fake_obstacle_perception) — 3★, 2019-09. fake obstacle maker / publisher / auto publisher
- [luckycyang/fakeobs](https://github.com/luckycyang/fakeobs) — 0★, 2024-11. Just fake Obs-studio
- [D00RF1X3R/FakeObsidian](https://github.com/D00RF1X3R/FakeObsidian) — 0★, 2026-04. 
- [Emontone21/FakeObsidian](https://github.com/Emontone21/FakeObsidian) — 0★, 2026-09. 
- [JouvinLea/FakeObservation](https://github.com/JouvinLea/FakeObservation) — 0★, 2017-10. script to create fake observations
- [Damsmh/FakeObsidian](https://github.com/Damsmh/FakeObsidian) — 0★, 2026-08. REST API for Fobsi
- [csiqueirasilva/fake-observatory](https://github.com/csiqueirasilva/fake-observatory) — 0★, 2024-04. 
- [ohataken/faker-obsidian](https://github.com/ohataken/faker-obsidian) — 0★, 2026-12. a set of Obsidian commands for the Faker.js API
- [rodrigobnogueira/faker-observability-provider](https://github.com/rodrigobnogueira/faker-observability-provider) — 1★, 2026-12. Correlated, seedable observability test data for Python Faker: OTel-style trace trees, 9 log formats, W3C trace context,
- [tonuoga/fake-observation-gen](https://github.com/tonuoga/fake-observation-gen) — 0★, 2022-01. Simple test application for generating REST requests
- [privvyledge/autodriver_fake_obstacle_publisher](https://github.com/privvyledge/autodriver_fake_obstacle_publisher) — 1★, 2025-01. A highly configurable ROS2 package for publishing dynamic fake obstacles to be used for reproducable tests by obstacle a

### propresenter mock

- (no results)

### propresenter emulator

- (no results)

### reaper osc

- [ThrashJazzAssassin/REAPER-OSC-panels](https://github.com/ThrashJazzAssassin/REAPER-OSC-panels) — 42★, 2023-12. Multi-touch panels for REAPER
- [LykaiosNZ/reaper-osc.js](https://github.com/LykaiosNZ/reaper-osc.js) — 10★, 2026-03. A JavaScript library for controlling Cockos Reaper using Open Sound Control (OSC)
- [hukl/reaper_osc_action](https://github.com/hukl/reaper_osc_action) — 10★, 2025-05. A Streamdeck Plugin to send OSC Commands to Reaper
- [ziginfo/Reaper-OSC-Chataigne-Module](https://github.com/ziginfo/Reaper-OSC-Chataigne-Module) — 2★, 2024-06. OSC Control for Reaper via Chataigne
- [UnveilStudio/.ReaperOSC](https://github.com/UnveilStudio/.ReaperOSC) — 1★, 2020-10. .ReaperOSC SLIM
- [jreus/ReaperOSC](https://github.com/jreus/ReaperOSC) — 1★, 2018-08. OSC Connections between SuperCollider and Reaper
- [jdmediatv/reaperOSCModuleFiles](https://github.com/jdmediatv/reaperOSCModuleFiles) — 0★, 2026-07. 
- [tmikulsk1/PDeactTable_ReaperOSC](https://github.com/tmikulsk1/PDeactTable_ReaperOSC) — 1★, 2017-12. DAW controller by OSC - only REAPER
- [lo-syn/reaper_osc](https://github.com/lo-syn/reaper_osc) — 0★, 2024-01. Open Sound Control scripting for Reaper DAW
- [Matfayt/reaper-osc-control](https://github.com/Matfayt/reaper-osc-control) — 0★, 2026-03. 
- [IvanVishnevskiy/deno-reaper-osc](https://github.com/IvanVishnevskiy/deno-reaper-osc) — 0★, 2025-01. A simple library for sending osc messages to Reaper using Deno
- [pino4536/reaper-osc-bugfix](https://github.com/pino4536/reaper-osc-bugfix) — 0★, 2025-04. Reaper Fancier html bug fix
- [szabdavroki91/Reaper-OSC-theme](https://github.com/szabdavroki91/Reaper-OSC-theme) — 0★, 2026-01. Custom Open Stage Control layout for REAPER. Tracks, FX, and 4 sends controllable. Function buttons assignable to any RE
- [VoxViola/PlaytimeReaperOSC](https://github.com/VoxViola/PlaytimeReaperOSC) — 0★, 2026-04. This is a small project that controls Playtime 2 and Realearn in Reaper, to create clip launching built in Open Stage Co
- [OpenActionMirrors/org.smyck.reaper-osc-action](https://github.com/OpenActionMirrors/org.smyck.reaper-osc-action) — 0★, 2025-11. Mirror of https://github.com/hukl/reaper_osc_action

### dante emulator

- (no results)

### netaudio

- [matrixcascade/stm32f407_NetAudioPlayer](https://github.com/matrixcascade/stm32f407_NetAudioPlayer) — 15★, 2019-07. Audio Player base on stm32f407
- [Phlow/netlabels.org](https://github.com/Phlow/netlabels.org) — 7★, 2025-10. Netlabels.org is your resource for netlabel and netaudio culture with lots of creative commons music.
- [Cyreslab-AI/netaudio](https://github.com/Cyreslab-AI/netaudio) — 3★, 2025-03. 
- [donridley1972/NetAudioControl](https://github.com/donridley1972/NetAudioControl) — 0★, 2024-04. 
- [kascaks/netaudiocable](https://github.com/kascaks/netaudiocable) — 2★, 2020-11. 
- [timpulver/netlabel-list](https://github.com/timpulver/netlabel-list) — 6★, 2026-05. A list of active and inactive netlabels in JSON-format
- [stanelie/netaudio-controller](https://github.com/stanelie/netaudio-controller) — 2★, 2026-04. Dante-Controller style patchbay for Linux
- [MikanseiLaboratory/netaudio-rs](https://github.com/MikanseiLaboratory/netaudio-rs) — 2★, 2026-08. 
- [aveniridm/netaudio](https://github.com/aveniridm/netaudio) — 0★, 2025-10. 
- [Lowci/netaudioradio](https://github.com/Lowci/netaudioradio) — 0★, 2013-07. Netaudio Radio App
- [TorNATO-PRO/.NETAudioVisualizer](https://github.com/TorNATO-PRO/.NETAudioVisualizer) — 0★, 2021-05. A simple .NET audio visualizer. NOTE: Not complete yet!
- [Mastlabs/netaudio](https://github.com/Mastlabs/netaudio) — 0★, 2016-10. 
- [xnor99/netaudio](https://github.com/xnor99/netaudio) — 1★, 2025-03. Real-time audio streaming over UDP
- [espartia/netaudio](https://github.com/espartia/netaudio) — 0★, 2025-09. Networked audio pipe
- [robertscatto/netaudio](https://github.com/robertscatto/netaudio) — 0★, 2026-10. 

### inferno dante

- [FredoSanchez/InfernoDante](https://github.com/FredoSanchez/InfernoDante) — 0★, 2018-07. 
- [CebolaFerida/InfernoDanteGame](https://github.com/CebolaFerida/InfernoDanteGame) — 0★, 2026-07. 
- [Pirarocu-Lorde-Acroniano/inferno-dante](https://github.com/Pirarocu-Lorde-Acroniano/inferno-dante) — 0★, 2024-08. a
- [1971AB/inferno-dantesco](https://github.com/1971AB/inferno-dantesco) — 0★, 2025-12. Dante
- [devtolps/Inferno-Dante](https://github.com/devtolps/Inferno-Dante) — 0★, 2026-07. 
- [ACCajuela/WebPostagemInfernodeDante](https://github.com/ACCajuela/WebPostagemInfernodeDante) — 0★, 2024-10. 
- [77neomax/inferno-privacy](https://github.com/77neomax/inferno-privacy) — 0★, 2026-12. Privacy policy for the iOS app Inferno — Dante Alighieri. The app collects no data.

### shure simulator

- (no results)

### shure emulator

- (no results)

### shure ulxd

- [byuoitav/shure-audio-microservice](https://github.com/byuoitav/shure-audio-microservice) — 4★, 2019-01. Controls and monitors Shure ULXD device
- [PepperDash/epi-shure-ulxd](https://github.com/PepperDash/epi-shure-ulxd) — 0★, 2026-01. Plugin for tracking shure ulxd microphones
- [ziginfo/Shure-ULXD-Chataigne-Module](https://github.com/ziginfo/Shure-ULXD-Chataigne-Module) — 0★, 2024-05. Module to control/monitor Shure ULX-D systems with Chataigne 
- [samollari/LaunchControl](https://github.com/samollari/LaunchControl) — 0★, 2025-03. Use a Launchpad MIDI Controller to monitor and control Shure ULXD receivers

### micboard

- [karlcswanson/micboard](https://github.com/karlcswanson/micboard) — 117★, 2022-10. Visual monitoring tool for network enabled Shure devices
- [SLFatemi/MicBoard](https://github.com/SLFatemi/MicBoard) — 3★, 2026-09. 
- [7bdn/micboard-pro](https://github.com/7bdn/micboard-pro) — 0★, 2026-05. micboard-pro
- [schplay/micboard](https://github.com/schplay/micboard) — 0★, 2026-02. 
- [Xoxa-Orig/micboard](https://github.com/Xoxa-Orig/micboard) — 0★, 2026-11. Play media files into your microphone with global hotkeys
- [creativedamage/micboard](https://github.com/creativedamage/micboard) — 0★, 2026-10. 
- [mcschobert/micboard](https://github.com/mcschobert/micboard) — 0★, 2026-08. Visual monitoring tool for network-enabled Shure devices. Modernized revival of karlcswanson/micboard.
- [jacksonhorton/micboard](https://github.com/jacksonhorton/micboard) — 0★, 2026-03. 
- [Floslis/micboard](https://github.com/Floslis/micboard) — 0★, 2026-10. Live mic and position display for churches and events. Self-hosted on any PHP webspace, Raspberry Pi or desktop. No clou
- [Jason-Addison/MicBoard](https://github.com/Jason-Addison/MicBoard) — 0★, 2021-08. A GUI based microphone soundboard using OpenAL and OpenGL in C++
- [devoncarde9-afk/MicBoard](https://github.com/devoncarde9-afk/MicBoard) — 0★, 2026-05. 
- [Jstills4960/biltmore-micboard](https://github.com/Jstills4960/biltmore-micboard) — 0★, 2024-01. 
- [MX1syk/MX-MicBoard](https://github.com/MX1syk/MX-MicBoard) — 0★, 2026-12.   一个 Windows 开黑音效盒：麦克风、音效、BGM 一起混进游戏麦克风，支持全局快捷键、按程序采集声音和自定义音效卡片。
- [sampreets3/PCB_MicBoard](https://github.com/sampreets3/PCB_MicBoard) — 0★, 2018-05. A microphone amplifier board, which utilizes electret microphones and an amplifier circuit. Can be used as input section
- [henriquecpp/MicBoard](https://github.com/henriquecpp/MicBoard) — 1★, 2022-12. Play audio through microphone

### sennheiser emulator

- (no results)

### onvif simulator

- [dacianmujdar/onvif-simulator](https://github.com/dacianmujdar/onvif-simulator) — 11★, 2019-02. Simulates an onvif camera which returns current frame via http 
- [GyeongHoKim/onvif-simulator](https://github.com/GyeongHoKim/onvif-simulator) — 3★, 2026-07. onvif simulator
- [j123b567/onvif-simulator](https://github.com/j123b567/onvif-simulator) — 2★, 2021-01. Very limited Onvif camera PTZ simulator
- [dehai168/iov-onvif-simulator](https://github.com/dehai168/iov-onvif-simulator) — 0★, 2026-11. C# WinForms ONVIF protocol simulator for local MP4/AVI streaming

### onvif server

- [BreeeZe/rpos](https://github.com/BreeeZe/rpos) — 752★, 2026-01. Raspberry Pi Onvif Server
- [daniela-hase/onvif-server](https://github.com/daniela-hase/onvif-server) — 205★, 2026-05. Virtual Onvif Server - Add support for multichannel Onvif cameras to Unifi Protect!
- [mpromonet/v4l2onvif](https://github.com/mpromonet/v4l2onvif) — 145★, 2026-09. ONVIF server for V4L2 Devices
- [legahero/OnvifServerSimu](https://github.com/legahero/OnvifServerSimu) — 31★, 2020-04. Onvif Server Simulator  write by QQ:502706647, device discovery service,rtsp media server,Some key interfaces of onvif
- [As772309423/onvif-server-with-rtsp](https://github.com/As772309423/onvif-server-with-rtsp) — 60★, 2019-02. The main function of this project is onvif server-side device discovery and docking with RTSP real-time video stream, so
- [As772309423/onvif-server-discover](https://github.com/As772309423/onvif-server-discover) — 35★, 2019-05. Onvif protocol based on the server-side program, the implementation of the function is device discovery. Note: must be i
- [roleoroleo/onvif_simple_server](https://github.com/roleoroleo/onvif_simple_server) — 95★, 2026-12. Light implementation of an onvif server intended for use in resource-constrained devices
- [hummatli/onvif-qt-server-client](https://github.com/hummatli/onvif-qt-server-client) — 234★, 2019-01. Onvif QT Server Client is a sample for creating Onvif Server and Onvif Client with QT C++
- [extinguish/onvif-camera](https://github.com/extinguish/onvif-camera) — 27★, 2019-03. ONVIF server camera based on Android platform
- [n1tsu/generic-onvif-server](https://github.com/n1tsu/generic-onvif-server) — 33★, 2021-05. ONVIF, WS-Discovery, RTSP servers loading camera from generic library.
- [Abay11/onvif_server_emulator](https://github.com/Abay11/onvif_server_emulator) — 16★, 2026-12. 
- [dicksonyuan/OnvifServer_Ipcamera](https://github.com/dicksonyuan/OnvifServer_Ipcamera) — 8★, 2019-09. 
- [QuickGBLink88/OnvifDiscoveryTool](https://github.com/QuickGBLink88/OnvifDiscoveryTool) — 34★, 2019-12. Onvif discover ipc tool, which is used in finding all onvif server devices in the local network.
- [rjsachse/ESP32-OnvifServer](https://github.com/rjsachse/ESP32-OnvifServer) — 11★, 2025-05. Onvif Server to work with RTSP Server
- [adas-eye/onvif-server](https://github.com/adas-eye/onvif-server) — 0★, 2021-11. 

### virtual onvif camera

- [tocje/ha-virtual-onvif](https://github.com/tocje/ha-virtual-onvif) — 2★, 2025-08. Home Assistant add-on for virtual ONVIF cameras
- [bugrauluyurt/onvif-devices](https://github.com/bugrauluyurt/onvif-devices) — 6★, 2026-09. Docker-based virtual ONVIF camera simulator using macvlan networking. Creates discoverable IP cameras with unique MAC ad
- [jwallen2139/onvif-events-bridge](https://github.com/jwallen2139/onvif-events-bridge) — 2★, 2026-11. Give any virtual ONVIF camera working motion events in UniFi Protect, driven by Frigate or MQTT. No AI Port required.
- [blai30/weather-forecast-dashboard](https://github.com/blai30/weather-forecast-dashboard) — 0★, 2026-06. A virtual ONVIF camera that streams a live weather dashboard to your NVR
- [bassrock/onvif-splitter](https://github.com/bassrock/onvif-splitter) — 0★, 2026-04. Split a multi-channel NVR into individual virtual ONVIF cameras with proper motion events
- [blai30/web-capture-camera](https://github.com/blai30/web-capture-camera) — 0★, 2026-09. A virtual ONVIF camera that turns any web page into a camera feed for your NVR.
- [stevepridemore/arlo2onvif](https://github.com/stevepridemore/arlo2onvif) — 0★, 2026-10. Home Assistant add-ons that bridge wired Arlo cameras into UniFi Protect as virtual ONVIF cameras, with motion events
- [Lexvdpoel/rtsp-onvif-bridge](https://github.com/Lexvdpoel/rtsp-onvif-bridge) — 0★, 2026-10. Turn RTSP streams into virtual ONVIF cameras, each with its own MAC and DHCP-assigned IP. Docker, with a web UI.
- [nie2100/vircam-nvr-sim](https://github.com/nie2100/vircam-nvr-sim) — 1★, 2026-09. 虚拟 ONVIF 摄像头 + 虚拟 NVR 模拟器 | Virtual ONVIF camera & NVR simulator (纯 Python, 零依赖)
- [mZ738/rtsp2unifi-protect](https://github.com/mZ738/rtsp2unifi-protect) — 2★, 2026-12. Virtual Onvif camera for any RTSP stream: adopt cameras UniFi Protect would not take, with audio, motion events from MQT
- [DueHack12/Wyze-to-ONVIF](https://github.com/DueHack12/Wyze-to-ONVIF) — 0★, 2026-07. Home Assistant add-on that exposes RTSP streams (e.g. Wyze cameras via docker-wyze-bridge) as virtual ONVIF cameras adop
- [ceb3/nest-to-ONVIF](https://github.com/ceb3/nest-to-ONVIF) — 0★, 2026-09. A Go control plane that pulls live video from Google Nest cameras through the official Smart Device Management (SDM) API

### rtsp test server

- [RSATom/rtsp-test-server](https://github.com/RSATom/rtsp-test-server) — 45★, 2023-06. simple server providing some test rtsp streams
- [TravisPooley/RTSP-Test-Server](https://github.com/TravisPooley/RTSP-Test-Server) — 0★, 2025-04. A lightweight Docker setup that streams a looping video via RTSP using FFmpeg and MediaMTX
- [AttilioGreco/rtsp-test-server](https://github.com/AttilioGreco/rtsp-test-server) — 0★, 2026-08. An RTSP server written in Rust that exposes two test streams for checking streaming clients/infrastructure.
- [fxxholub/rtsp-test-server](https://github.com/fxxholub/rtsp-test-server) — 0★, 2025-09. 
- [dvexamples/rtsp-test-server](https://github.com/dvexamples/rtsp-test-server) — 0★, 2026-08. 

### mediamtx

- [bluenviron/mediamtx](https://github.com/bluenviron/mediamtx) — 20913★, 2026-12. Ready-to-use Media-over-QUIC / SRT / WebRTC / RTSP / RTMP / LL-HLS / MPEG-TS / RTP live media server and media proxy tha
- [PsymoNiko/mediamtx-dashboard](https://github.com/PsymoNiko/mediamtx-dashboard) — 64★, 2026-11. 🎥 Modern web dashboard for MediaMTX – real-time stream monitoring, config management, and built-in Prometheus/Grafana ob
- [bluenviron/mediacommon](https://github.com/bluenviron/mediacommon) — 106★, 2026-12. Entities shared between gohlslib, gortsplib, gortmplib, MediaMTX
- [bcanfield/mediamtx-connect](https://github.com/bcanfield/mediamtx-connect) — 86★, 2026-12. Web UI for MediaMTX. Watch streams, browse recordings, and edit config from your browser.
- [seekwhencer/mediamtx-ui-old](https://github.com/seekwhencer/mediamtx-ui-old) — 64★, 2026-10. Depenency free (so far) Vanilla JS Dashboard UI for the mediamtx streaming server. Dockerized.
- [bluenviron/mediamtx-rpicamera](https://github.com/bluenviron/mediamtx-rpicamera) — 32★, 2026-12. Raspberry Pi Camera component for MediaMTX
- [karlcswanson/feedboard](https://github.com/karlcswanson/feedboard) — 45★, 2026-01. Web based toolkit for MediaMTX
- [lgcshy/mediamtx-ui](https://github.com/lgcshy/mediamtx-ui) — 31★, 2026-04. Modern admin dashboard for MediaMTX streaming server — Vue 3 + TypeScript + Element Plus + ECharts
- [takwerx/mediamtx-installer](https://github.com/takwerx/mediamtx-installer) — 26★, 2026-12. MediaMTX video streaming platform with web-based configuration editor — RTSP/RTMP/HLS/SRT support for ISR drones, camera
- [greatmastix/MediaMTXUI](https://github.com/greatmastix/MediaMTXUI) — 32★, 2026-12. 
- [JoeHogan/ha-mediamtx](https://github.com/JoeHogan/ha-mediamtx) — 4★, 2026-09. A Home Assistant WebRTC Video Component for MediaMTX
- [winkmichael/mediamtx-moq](https://github.com/winkmichael/mediamtx-moq) — 20★, 2026-10. MediaMTX fork adding MoQ protocol support for ultra-low latency streaming ( 300ms). WebTransport + native QUIC.
- [takwerx/infra-TAK](https://github.com/takwerx/infra-TAK) — 105★, 2026-12. Browser based Team Awareness Kit Infrastructure Management Platform. One-click deployment of TAK Server, Authentik ident
- [twtrubiks/django-chat-room](https://github.com/twtrubiks/django-chat-room) — 60★, 2026-11. Django Channels 4 即時聊天室，整合 MediaMTX 進化成低延遲（WebRTC   1 秒）直播間 — 影像、彈幕、房間狀態各司其職
- [yacinedraidz09-hue/family-stream-relay](https://github.com/yacinedraidz09-hue/family-stream-relay) — 0★, 2026-11. Family Stream MediaMTX High-Performance HLS Relay

### tally arbiter

- [josephdadams/TallyArbiter](https://github.com/josephdadams/TallyArbiter) — 359★, 2026-12. The flexible and customizable camera tally light system
- [josephdadams/TallyArbiter-M5StickCListener](https://github.com/josephdadams/TallyArbiter-M5StickCListener) — 25★, 2021-11. Tally Arbiter M5Stick-C Listener is an accessory program that allows you to connect to a Tally Arbiter server and contro
- [mg-1999/TallyArbiter-M5AtomMatrixListener](https://github.com/mg-1999/TallyArbiter-M5AtomMatrixListener) — 2★, 2021-10. Simple tally viewer using a M5 Atom Matrix
- [NoahCallaway/TallyArbiter-arduino-neopixel](https://github.com/NoahCallaway/TallyArbiter-arduino-neopixel) — 11★, 2020-12. 
- [josephdadams/TallyArbiter-Blink1Listener](https://github.com/josephdadams/TallyArbiter-Blink1Listener) — 6★, 2021-11. Tally Arbiter Blink1 Listener is an accessory program that allows you to connect to a Tally Arbiter server and control b
- [josephdadams/TallyArbiter-GPOListener](https://github.com/josephdadams/TallyArbiter-GPOListener) — 5★, 2021-11. Tally Arbiter GPO Listener is an accessory program that allows you to connect to a Tally Arbiter server and control GPO 
- [josephdadams/TallyArbiter-RelayListener](https://github.com/josephdadams/TallyArbiter-RelayListener) — 5★, 2024-06. Tally Arbiter Relay Controller is an accessory program that allows you to connect to a Tally Arbiter server and control 
- [fragstat/TallyArbiter](https://github.com/fragstat/TallyArbiter) — 0★, 2022-09. 
- [ksprs/TallyArbiter](https://github.com/ksprs/TallyArbiter) — 0★, 2024-05. Fork of TallyArbiter
- [locobiker/CS_TallyArbiter](https://github.com/locobiker/CS_TallyArbiter) — 0★, 2026-02. Based on Joseph Adams Tally Arbiter work to send Tally data to remote M5 Sticks
- [peterfdej/TallyArbiter-TTGO_T](https://github.com/peterfdej/TallyArbiter-TTGO_T) — 0★, 2024-04. Tally Arbiter TTGO_T Listener is an accessory program that allows you to connect to a Tally Arbiter server and control T
- [josephdadams/TallyArbiter-Pimoroni-Blinkt-listener](https://github.com/josephdadams/TallyArbiter-Pimoroni-Blinkt-listener) — 0★, 2021-11. Tally Arbiter Pimoroni Blinkt Listener is an accessory program that allows you to connect to a Tally Arbiter server and 
- [sunjoo1968-design/TallyArbiter-ESP8266-NodeMCU](https://github.com/sunjoo1968-design/TallyArbiter-ESP8266-NodeMCU) — 0★, 2026-06. 
- [peterfdej/TallyArbiter-TTGO_T_V2](https://github.com/peterfdej/TallyArbiter-TTGO_T_V2) — 0★, 2024-11. Tally Arbiter TTGO_T Listener is an accessory program that allows you to connect to a Tally Arbiter server and control T
- [jcalado/tallyarbiter-esp8266-listener](https://github.com/jcalado/tallyarbiter-esp8266-listener) — 1★, 2024-06. ESP8266 / neopixel Tally Arbiter listener

### unifi mock

- [sharadmishra01/UnifiedMockUps](https://github.com/sharadmishra01/UnifiedMockUps) — 0★, 2018-01. 
- [sanfordhuynh/Unifi-Mockup](https://github.com/sanfordhuynh/Unifi-Mockup) — 0★, 2020-10. 
- [alexspatz/unified-mocks-service](https://github.com/alexspatz/unified-mocks-service) — 0★, 2026-12. Unified mock service for Payment Edge, Fiscal Edge, and KDS with Telegram bot management
- [aagrawal2/unified-mock-provider](https://github.com/aagrawal2/unified-mock-provider) — 0★, 2022-12. 
- [knh7532/sqream_monitor_unified_mockup](https://github.com/knh7532/sqream_monitor_unified_mockup) — 0★, 2026-07. 

### planning center api

- [planningcenter/developers](https://github.com/planningcenter/developers) — 104★, 2026-09. Planning Center API docs and support
- [smadeira/planning-center-api](https://github.com/smadeira/planning-center-api) — 11★, 2022-12. PHP Wrapper for the Planning Center API
- [zeatful/planning-center-mcp](https://github.com/zeatful/planning-center-mcp) — 5★, 2025-07. An MCP Server for Planning Center APIs
- [quelea-projection/planning-center-java-api](https://github.com/quelea-projection/planning-center-java-api) — 1★, 2026-07. Java implementation of the planning center API.
- [svecs132/pco-api](https://github.com/svecs132/pco-api) — 4★, 2025-09. a TypeScript library for the planning center API
- [andrewspringman/PCO-API-Tools](https://github.com/andrewspringman/PCO-API-Tools) — 4★, 2019-11. A growing collection of Planning Center API Utilities.
- [afristrup/planningcenter-python](https://github.com/afristrup/planningcenter-python) — 4★, 2025-09. Python wrapper and MCP server for the Planning Center API for churches.
- [themattmorris/planning-center](https://github.com/themattmorris/planning-center) — 2★, 2025-08. Python wrapper around the planning center API
- [adamtootle/pco-js](https://github.com/adamtootle/pco-js) — 2★, 2017-07. JS client for the Planning center API
- [twcrews/planningcenter-api](https://github.com/twcrews/planningcenter-api) — 2★, 2026-12. Contains foundational modules for interacting with Planning Center APIs.
- [bstag/PlanningCenterApiLib](https://github.com/bstag/PlanningCenterApiLib) — 2★, 2025-12. C# .net core SDK for Planning Center API https://developer.planning.center/docs/#/overview/
- [brandonburdick-gif/Planning-Center-Test](https://github.com/brandonburdick-gif/Planning-Center-Test) — 0★, 2026-05. Planning Center API exploration
- [davidatdavidmarais/planningcenter](https://github.com/davidatdavidmarais/planningcenter) — 0★, 2022-08. Planning Center API Integration
- [Budmin/pcgo](https://github.com/Budmin/pcgo) — 1★, 2023-05. Planning Center API for Go
- [maddiesch/pco-auth](https://github.com/maddiesch/pco-auth) — 1★, 2019-10. Planning Center API Oauth Authentication

### planning center mcp

- [zeatful/planning-center-mcp](https://github.com/zeatful/planning-center-mcp) — 5★, 2025-07. An MCP Server for Planning Center APIs
- [paulyerrick/planning-center-mcp](https://github.com/paulyerrick/planning-center-mcp) — 0★, 2026-05. The first Model Context Protocol (MCP) server for Planning Center Online. It lets Claude (or any MCP-compatible AI) work
- [a-kamari/planning-center-mcp](https://github.com/a-kamari/planning-center-mcp) — 0★, 2026-07. A FastMCP server exposing read-only tools for the Planning Center People API
- [nathanrcast/planning-center-mcp](https://github.com/nathanrcast/planning-center-mcp) — 1★, 2026-11. 
- [jadehajj/planning-center-mcp](https://github.com/jadehajj/planning-center-mcp) — 0★, 2026-04. Remote MCP server for Planning Center — connects Claude to PCO People, Services, Groups, Check-Ins, and Giving
- [spencergrimes/planning-center-mcp](https://github.com/spencergrimes/planning-center-mcp) — 0★, 2025-07. An MCP server that lets you chat with your Planning Center account to plan, schedule, and organize your volunteers
- [gfa-world/planning-center-mcp](https://github.com/gfa-world/planning-center-mcp) — 0★, 2026-02. Remote MCP server on Cloudflare Workers for Planning Center Services API
- [cotlet-connect/planning-center-mcp](https://github.com/cotlet-connect/planning-center-mcp) — 0★, 2026-11. Connect Planning Center to ChatGPT, Claude and other AI agents through Cotlet.dev.
- [brandon-lifechange/planning-center-MCP](https://github.com/brandon-lifechange/planning-center-MCP) — 0★, 2025-07. 
- [ehud84/planning-center-mcp](https://github.com/ehud84/planning-center-mcp) — 0★, 2026-11. 

### youtube api mock

- [jtkp66/youtube-api-mock-app](https://github.com/jtkp66/youtube-api-mock-app) — 0★, 2019-01. 

### api mock server openapi

- [babikov/mirage-api](https://github.com/babikov/mirage-api) — 4★, 2025-12. Blazing-fast universal API mock server – OpenAPI YAML → instant backend. Rust-powered.
- [nexdeve/nexmock](https://github.com/nexdeve/nexmock) — 0★, 2026-09. API mocking server — OpenAPI spec, fake data, latency simulation

### qlcplus

- [mcallegari/qlcplus](https://github.com/mcallegari/qlcplus) — 1608★, 2026-12. Q Light Controller Plus (QLC+) is a free and cross-platform software to control DMX or analog lighting systems like movi
- [mcallegari/qlcplus-extras](https://github.com/mcallegari/qlcplus-extras) — 32★, 2023-03. Additional resources for QLC+ like fixtures, gobos, templates and scripts
- [mcallegari/qlcplus-docs](https://github.com/mcallegari/qlcplus-docs) — 10★, 2026-11. QLC+ documentation for Learn2 + Git sync
- [EmerickH/qlcplus-dark-theme](https://github.com/EmerickH/qlcplus-dark-theme) — 24★, 2023-07. Simple dark theme for QLC+
- [filipolszewsk/qlcplus](https://github.com/filipolszewsk/qlcplus) — 16★, 2026-09. Q Light Controller Plus (QLC+) is a free and cross-platform software to control DMX or analog lighting systems like movi
- [bitfocus/companion-module-massimo-callegari-qlcplus](https://github.com/bitfocus/companion-module-massimo-callegari-qlcplus) — 4★, 2026-12. 
- [OpenLightingProject/qlcplus-buildbot](https://github.com/OpenLightingProject/qlcplus-buildbot) — 5★, 2020-12. Buildbot configs for the QLC+ project
- [marcocoldagelli/qlcplus_auto_palette_fxengine](https://github.com/marcocoldagelli/qlcplus_auto_palette_fxengine) — 7★, 2026-11. Stop building QLC+ scenes by hand. One command generates your entire palette — colors, positions, movement effects and c
- [polemon/qlcplus-local](https://github.com/polemon/qlcplus-local) — 4★, 2018-04. local directory of qlcplus - shows and fixtures
- [sandinak/qlcplus-tools](https://github.com/sandinak/qlcplus-tools) — 16★, 2024-11. Tools for managing QLC+ Files
- [pnolle/qlcplus_resources_rgbscripts](https://github.com/pnolle/qlcplus_resources_rgbscripts) — 2★, 2022-12. only the rgbscripts directory from qlcplus
- [janosvitok/qlcplus-workspaces](https://github.com/janosvitok/qlcplus-workspaces) — 7★, 2017-08. My QLC+ workspaces
- [realevanhughes/qlcplus-mobile-controller](https://github.com/realevanhughes/qlcplus-mobile-controller) — 8★, 2026-08. An Android app for controlling some basic functions of QLC+
- [Nukethefox/QLCplus-MA2theme](https://github.com/Nukethefox/QLCplus-MA2theme) — 8★, 2026-05. grandMA2 theme for the DMX open source software "QLC+"
- [lucabusi/QLC_Merge](https://github.com/lucabusi/QLC_Merge) — 7★, 2026-08. Merge, compare and edit QLC+ .qxw projects. Copy scenes, chasers and shows, remap fixtures, resolve conflicts and bulk r

### lighting console emulator

- [nanocodium/wholehog2-mame](https://github.com/nanocodium/wholehog2-mame) — 0★, 2026-09. Flying Pig Systems Wholehog II lighting console emulated in MAME (i960CF, real OS v3.3), front panel, touch LCDs, DMX ou

### TheLightingController

- [Tidwell/thelightingcontrollerclient](https://github.com/Tidwell/thelightingcontrollerclient) — 8★, 2017-04. Node.js client for talking to TheLightingController products (ShowXpress, QuickDmx, SweetLight)
- [bitfocus/companion-module-thelightingcontroller](https://github.com/bitfocus/companion-module-thelightingcontroller) — 7★, 2023-11. 

### lightkey osc

- [dmuhr/WEOSTY](https://github.com/dmuhr/WEOSTY) — 0★, 2025-10. Max for Live - Lightkey OSC Parser

### opensoundmeter

- [AGordiGuerrero/OpenSoundMeter](https://github.com/AGordiGuerrero/OpenSoundMeter) — 4★, 2020-12. Continuous-measurement sound-level meter with Wi-Fi connectivity, to be integrated into the sensor network of the Escuel
- [rkdunlop/OpenSoundMeter-MCP](https://github.com/rkdunlop/OpenSoundMeter-MCP) — 0★, 2026-12. 
- [bitfocus/companion-module-smokotnin-opensoundmeter](https://github.com/bitfocus/companion-module-smokotnin-opensoundmeter) — 0★, 2026-12. 

### prodmesh

- [prodmesh/prodmesh](https://github.com/prodmesh/prodmesh) — 5★, 2026-11. A free show running dashboard application for your Church.
- [prodmesh/prodmesh-rta](https://github.com/prodmesh/prodmesh-rta) — 4★, 2026-09. A free RTA + SPL + Loudness data capture that can be run on any Mac or Windows computer. Streams metrics anywhere over a
- [prodmesh/prodmesh-graphics](https://github.com/prodmesh/prodmesh-graphics) — 0★, 2026-12. A distributed (nodes), template-based multi-output graphics engine written in Rust and WebAssembly.
- [prodmesh/prodmesh-paging](https://github.com/prodmesh/prodmesh-paging) — 0★, 2026-11. Super simple nursery paging for use with USK or DSK in a video system
- [prodmesh/prodmesh-caption](https://github.com/prodmesh/prodmesh-caption) — 1★, 2026-12.  Proof of Concept  Closed on-device captioning of 1..many audio streams to feed into translation, or display software
- [prodmesh/prodmesh-mix](https://github.com/prodmesh/prodmesh-mix) — 0★, 2026-10. Trying to make the world's best DAW geared 75.45% for Live stream mixing

### visca emulator

- (no results)

### tsl tally

- [monoxane/v_remote4-tsl](https://github.com/monoxane/v_remote4-tsl) — 6★, 2021-01. Docker container to update the Multiview on a Lawo V_Remote4 to reflect TSL tally state of outputs.
- [bcecilpgh/TSL-Tally-Tester](https://github.com/bcecilpgh/TSL-Tally-Tester) — 0★, 2026-09. Send TSL 3.1 tally over UDP to video switchers, tally bridges, and UMD displays. 80 inputs with labels, chase and demo m
- [LeeO86/mxl-talktome-bridge](https://github.com/LeeO86/mxl-talktome-bridge) — 0★, 2026-12. MXL  -  TalkToMe intercom bridge: Bridge API, plain RTP/Opus, NMOS IS-04/IS-05, feed video, TSL tally

### companion satellite emulator

- (no results)

### artnet simulator

- (no results)

### sacn simulator

- (no results)

### midi mixer simulator

- (no results)

### ndi generator

- [darksidds/2022-gubkin-rsu-broadcast-ndi-generator](https://github.com/darksidds/2022-gubkin-rsu-broadcast-ndi-generator) — 0★, 2022-06. 

### livekit load test

- [Akhdanre/livekit-load-testing](https://github.com/Akhdanre/livekit-load-testing) — 0★, 2026-08. 
- [jambonz/jambonz-livekit-load-testing-benchmarks](https://github.com/jambonz/jambonz-livekit-load-testing-benchmarks) — 0★, 2026-07. Load testing benchmarks for jambonz vs Livekit including methodology, results, and tools needed to recreate

### web push mock

- [xocotrop/poc-web-push-mock](https://github.com/xocotrop/poc-web-push-mock) — 0★, 2022-12. POC para testar envio de push para vários navegadores

### awesome audiovisual

- [stingalleman/awesome-audiovisual](https://github.com/stingalleman/awesome-audiovisual) — 279★, 2026-07. Curated list of audiovisual projects
- [GeWu-Lab/awesome-audiovisual-learning](https://github.com/GeWu-Lab/awesome-audiovisual-learning) — 297★, 2024-12. A curated list of audio-visual learning methods and datasets.
- [awelist/awesome-audiovisual](https://github.com/awelist/awesome-audiovisual) — 12★, 2026-12. A curated list of awesome tools, libraries, frameworks, and resources for working with audiovisual content, including vi
- [plnguyen2908/awesome-audio-visual-mllm](https://github.com/plnguyen2908/awesome-audio-visual-mllm) — 8★, 2026-03. Awesome AudioVisual MLLMs
