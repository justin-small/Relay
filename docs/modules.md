# Modules: how integrations are built

> The server is Rust (`native/`); the Python server it replaced was removed in #665 (git tag `python-final` holds it).
> See [rust-server.md](rust-server.md) for the server's architecture and crate layout.

**Rule: every integration with another product is a module that can be switched on and off.**
ProPresenter, Planning Center, mixing consoles, wireless mics, lighting, streaming encoders — anything
that talks to something outside Relay is a module crate, never part of core. A church that uses
none of them runs none of their code.

The rule is enforced. `tests/test_rust_modules.py` runs on every pull request (`.github/workflows/tests.yml`)
and fails the build when it is broken. See [What the test checks](#what-the-test-checks).

## What counts as core

The caption feeds and the transcription backends, translation settings, the audio path, viewers, panels and their firmware protocol, alerts, schedules,
recordings and the admin panel itself. Core is every crate in `native/` outside `native/modules/`, plus
`app/templates/` and `app/static/`.

## Where a module lives

```
native/modules/<id>/     the crate relay-module-<id>
  src/lib.rs             MANIFEST and the type that implements relay_core::Module
  src/*.rs               the integration itself: client, follower, routes
  tests/                 its tests, against fakes
app/modules/<id>/
  templates/             its admin pages (included in admin.html only while it is on)
  static/                its admin scripts and stylesheets (admin_styles), served at /static/modules/<id>/
  migrations/            its tables, if it has any
```

To add one: `cargo new native/modules/<id>` as `relay-module-<id>`, then one dependency line and one `Arc::new(...)`
in `relay-server` (`src/modules.rs`).

`<id>` is lower_snake_case and is also the module's key under `"modules"` in config.json.

## The interface

A module implements `relay_core::Module` (`native/relay-core/src/module.rs`, which documents every method);
`native/modules/dante/src/lib.rs` is a full example.

```rust
pub const MANIFEST: Manifest = Manifest {
    id: "mixer",
    name: "Mixing console",
    version: "1.0.0",
    summary: "Follows the console's scenes and mutes.",
    settings_key: "mixer",                 // config.json key for its own settings
    guide: "/docs/mixer",                  // setup guide, shown next to its settings
    uses: &[],                             // other modules it does more with, if they are on
    route_prefixes: &["/api/admin/mixer"], // every route it adds is under one of these
    renamed_from: "",
    section: "Sound",                      // its heading in the admin sidebar (see below)
};
```

| Method | What it is |
|---|---|
| `manifest`, `permissions`, `admin_pages`, `admin_scripts`, `admin_styles` | what the module declares |
| `defaults`, `clean`, `public`, `secret_settings`, `configured` | its settings: normalised on load, secrets stripped before a browser sees them |
| `routes` | an axum `Router`, answering 404 while the module is off |
| `attach`, `detach` | take and let go what it holds from start-up to shutdown; no offers, nothing that runs |
| `start`, `stop` | its background work and what it offers by name; `stop` undoes all of `start`, and the registry withdraws the offers |
| `health`, `test`, `status`, `pills` | what the Modules page, "Test connection" and the status feed show |
| `streams`, `stream`, `listeners`, `traffic` | a `/stream?stream=<name>` it owns, a port of its own, its traffic classes |
| `signs`, `adopt` | how to recognise its devices on the network, and how to add one that was found (see [Devices found on the network](#devices-found-on-the-network)) |

**In the admin sidebar** each module that is on is one entry, under the heading named by `section`: one of
`NAV_SECTIONS` in `native/relay-core/src/registry.rs` (Show, Crew, Screens, Sound, Building), else "Modules". A module with
one admin page is a link straight to it, named by the page's `title`; one with several is an entry named by the
module's `name` that opens to its pages, so give those pages short titles that read well under it ("Control",
"Settings"). The entry's icon is its first page's `icon`, and a dot beside it shows `health()`. An `Error` health is also
told to people who are not looking: core offers the automation triggers "A module stops working" and "A module works
again", and the Network page's alerts can raise an alert button for it, so report `Error` only for a real failure.

**The pre-service check** (Network page, and read only on crew phones) lists routes, modules that report `Error` and
every `ready.<owner>` capability: `Arc<relay_core::caps::Readiness>` with a label and rows of `{"name", "ok",
"detail"}`. A module provides one in `start()` for things that are not routes (Wireless mics: receivers, transmitters
and batteries; core: caption panels checked in). Looking must change nothing. Crew reads the whole check through
`core.preservice` (`PreService`), which leaves out gear addresses and health detail.

**Scene changes** are automation triggers: `obs.scene` (value: the scene's name) and `audio_mixers.scene` (value:
`Desk=number`). The scene a desk reports as it connects is not a recall.

What the registry (`native/relay-core/src/registry.rs`) does with it:

| While the module is **on**                          | While it is **off**                         |
|-----------------------------------------------------|---------------------------------------------|
| `start()` at startup and when switched on            | `stop()` when switched off; never started   |
| its routes answer                                   | every one of its routes answers 404         |
| its admin pages, nav links and scripts are rendered | none of them are on the admin page          |
| `status()` and `stream()` reach panels and viewers  | it adds nothing                             |

The operator switches modules on the admin page's **Modules** page, which also shows each module's
health, its setup guide, a link to its settings and its connection test.

## Secrets

A setting that is a password, token or key goes in `Module::secret_settings`. `config.json` keeps it encrypted with the
machine key (`relay-config`, #278); in memory, `clean()` and the module see plain text, and `public()` must
still strip it. A secret a module keeps elsewhere (a file, a database row) is sealed through the `core.secrets`
capability (`relay_core::caps::SecretsCap`: `seal(text, "<module id>:<what>")` and `unseal(value, same purpose)`),
which returns `None` when this computer's key no longer opens it. Never write a secret to a file another program reads:
pass it in that program's environment, as the intercom does for LiveKit.

## Permissions

Relay has users with five ranked roles: member, viewer, operator, admin, owner. A member
never opens the admin panel (it lacks the core `admin.open`): it signs in to use the features it
is granted and lands on `/home`, which lists them. What a
role may do is a list of named permissions, and the server checks one on every admin
route. A module declares its own; core never names them.

**Declare them** in `Module::permissions`, as `relay_core::access::Permission` (`id`, `label`, `group`, `min_role`):

- the id is `<module id>.<action>`, so it must start with the module's id (the registry refuses
  the module otherwise);
- every module declares at least `<id>.view` and `<id>.manage`;
- `label` is the sentence shown on the Users page, `group` the heading it is listed under;
- `min_role` is the lowest role that has it, and every higher role has it too. Pick the role
  that should be allowed to do it: `member` for a feature people use outside the admin panel
  (with a `UserPage`, below), `viewer` for looking, `operator` for live actions during a
  service (ProPresenter's `propresenter.control`), `admin` for setup, `owner` only for what an
  admin must not touch.

**Guard every admin route** with `relay_core::gate::gate(&host, "<id>.<action>", route)` (which delegates to
`Authorizer::require`). It answers 401 when nobody is signed in and 403 when the role lacks the permission, like core's
routes. Never substitute the core permission `modules.manage` for a module's own permission. Each route under
`/api/admin` or `/admin` asks for one of the module's own permissions. Routes that are public on purpose (viewer
streams, panel routes) carry their own rules instead.

**Pages.** An `AdminPage` shows in the nav only for a user who holds its `permission`; empty
means `<module id>.view`. Core filters navigation by permission, and a module's scripts are
loaded only for a user who can see at least one of its pages.

**Tabs on a core page.** An `AdminPage` with `tab_of: "network"` is not a sidebar entry: it is a tab on
the Network page, after core's own tabs (Racks, Map, Ports and notes, This computer, Find and add),
with the same permission rule. Core renders its template in the tab's panel (`data-pane="<page id>"`),
and `#<page id>` or `#network/<page id>` opens it. The command palette lists it by the module's name and the tab's title. The UniFi module's Internet, Wi-Fi and who's on,
NDI and Dante, and UniFi console are tabs this way. `relay_core::module::TAB_PAGES` names the core pages that take tabs
(`"network"`, `"signage"`): Signage web's Web & YouTube is a tab on Signage (`#signage/signageweb`). A module that
knows devices adds them to the map itself through `gear.<id>` (see Gear, ports and channels), not through a tab.

**Pages as tabs.** A module with `admin_tabbed() == true` and several pages gets one sidebar entry, and each of its pages
shows the same bar of tabs under its title (ProPresenter does; so does System, #591). Page tab bars are `.page > .tabs`
in `admin.css`: full width, one height on every page.

**Features outside the admin panel.** A `relay_core::module::UserPage` (`title`, `path`, `permission`, `note`) in
`Module::user_pages` lists one of the module's own pages on the home page (`/home`) of a signed-in
user who holds `permission`, while the module is on. `path` must sit under the module's
`route_prefixes` and `permission` must be one the module declares (the registry refuses it
otherwise). The page checks the permission itself with `gate(...)` or `PageService::gate(...)`,
and should serve only on the operator (HTTPS) port, where the sign-in cookie lives.

**Hide controls** in the module's script with `relayUI.can("<id>.<action>")` (see "Shared helpers for module
scripts"), which is true when the signed-in user holds the permission. It only tidies the screen: the server
enforces the permission whatever the page shows.

**Tables of its own.** A module that needs database tables puts `NNNN_name.sql` files under
`app/modules/<id>/migrations/` and applies them through its SQLite migration helper on startup. Each file runs once, in
order, and what has run is recorded under the module's id, so its tables never collide with core's.

## A port of its own

A module whose pages are opened by devices that should reach nothing else (signage on a TV) can ask for a plain-HTTP
port of its own with `Module::listeners`:

```rust
vec![Listener {
    name: "screens",
    label: "signage screens",
    port_setting: "port",
    default_port: 8090,
    prefixes: &["/signage"],
    traffic: "viewers",
}]
```

At startup `relay-server` opens one listener for each `Listener` of a module that is on, at the port in the module's
`port_setting` (or `default_port`). Only the module's routes under `prefixes` answer on that port, and those routes
answer on no other port. A port that cannot be opened, or that Relay already uses, is a notice on the admin page; Relay
starts anyway. A change of port, or switching the module on, takes effect at the next start, so say so in the module's
health. The prefixes must be under the module's `route_prefixes`, and `default_port` 1024 or above.

`traffic` names the class whose network port the listener uses (default `"viewers"`; the crew join page uses
`"crew"`, and a module may name one of its own classes). Unrouted, it listens on all interfaces. Routed, it listens
only on that port's address and `127.0.0.1`, and moves automatically when that address changes.

## Network traffic

A machine running Relay often has several network ports: the church Wi-Fi, a crew network, a Dante or NDI
network. A module that talks to devices declares each kind of traffic it sends, and the operator chooses which
port carries it (`relay-server` routes traffic classes and passes a `relay_core::net::Net` handle on `Host::net()`).
The operator's side, with a typical cabling layout and switch settings, is the guide's
[Using more than one network port](guide/src/36-network-ports.md) chapter.

A module that talks to anything outside Relay does four things:

1. **Declares** each kind of traffic in `Module::traffic()`, returning `&'static [Traffic]`, with an id that is the
   module's id or starts with `"<module id>."`.
2. **Checks** `host.net().problem(class_id)` / `host.net().routed_address(class_id)` where needed, and does not start
   a strict (`media: true`) class whose port is unavailable.
3. **Connects** only through `host.net()` (`relay_core::net::Net`), passing the class id.
4. **Reconnects** when `Module::network_changed()` fires (port goes away, comes back, or is re-chosen).

`tests/test_rust_modules.py` enforces rule 3 for every module crate.

```rust
const TRAFFIC: &[Traffic] = &[
    Traffic { id: "dante", label: "Dante control and discovery", media: true, exclusive: false },
    Traffic { id: "dante.audio", label: "Dante audio", media: true, exclusive: true },
];
```

- Each id is the module's id or starts with `"<module id>."`, like permissions. Core has `viewers`, `crew` and
  `discovery`.
- `media: true` (audio, video): when the chosen port is missing or down the class does **not** run, and the
  module's health shows a warning naming the port. Core adds that warning; the module writes nothing. Other
  classes use the system's default network instead. The operator can change either per class.
- `exclusive: true`: the class needs a port no other exclusive class is on.

Ask `Host::net()` where to send, never read `config["network"]` directly:

```rust
let net = host.net();
let problem = net.problem("dante");     // empty when available; safe sentence when unavailable or fallen back
let stream = net.connect_tcp("propresenter", host_name, port, timeout).await?;
let sock = net.udp("blackmagic", &UdpOptions::default())?;
```

A class with no route follows the system default. When a class's port goes away, comes back, changes address or is
re-chosen, core calls `Module::network_changed(&self)`. Never block inside `network_changed()` — notify the module's
background task to reconnect.

Routes are chosen from the ports Relay has seen (`known_ports` in `config.json`), never typed in. A route to a port
Relay has never seen is dropped with a notice when config loads.

Open sockets through `Host::net()` (`relay_core::net::Net`), never `tokio::net`, `std::net::Tcp*`/`Udp*`, or `socket2`
directly. Binding to the port's address alone picks only the source address, and the OS may still send through another
port. `Net` pins sockets to the port (`SO_BINDTODEVICE` on Linux, `IP_BOUND_IF` on macOS, `IP_UNICAST_IF` on Windows)
and gives an ordinary socket when the class is not routed.

**A module never opens a socket itself** (#348). `tests/test_rust_modules.py` fails on any module source in
`native/modules/<id>/src/` that references `tokio::net`, `std::net::Tcp*`/`Udp*`, or `socket2` without a justified
`// allow-socket: <reason>` comment (for address-only types or loopback-only local services such as LiveKit).

`Net` returns `relay_core::net::RouteError`, whose `message` is a fixed, operator-safe sentence — never leak raw OS or
library `io::Error` text onto admin pages. Core adds a routed class's missing port to the module's health, for both a
strict class and one that fell back to the default network.

**HTTP and HTTPS go through `relay_core::http`** (#910), never a `hyper` handshake of your own. Build a
`Request` (it takes a time limit and a reply byte cap) and call `net.fetch(TRAFFIC, request)`; connections are kept
per class and dropped when the network changes. `net.open` streams a download or a live feed, and `net.fetch_over`
takes your own connect for other TLS rules (UniFi's pinned certificate). For TLS under another protocol use
`relay_core::http::public_tls()`. Mark a request `replayable()` only when sending it twice does no harm, and remember
that some products act on a GET.

Each module's classes, and what happens when the port changes (`network_changed`):

| Module | Class | Goes through | On a port change |
|---|---|---|---|
| Blackmagic (ATEM, HyperDeck, Videohub) | `blackmagic` | `Net::udp` (ATEM & discovery), `Net::connect_tcp` (HyperDeck, Videohub) | every device's connection starts again |
| ProPresenter (and its Planning Center link) | `propresenter` | `Net::connect_tcp`, `Net::udp` (mDNS discovery) | the live connection opens again |
| Tally Arbiter | `tally_arbiter` | `Net::connect_tcp` (WebSocket) | connects again |
| Wireless mics (Shure) | `wireless_mics` | `Net::connect_tcp` | every receiver's connection starts again |
| RF monitor | `rf_monitor` | `Net::connect_tcp` (a remote SDR's `rtl_tcp`); a dongle on this computer is USB, not a socket | every remote SDR's connection starts again |
| REAPER | `reaper` | `Net::udp` (bound to Relay's listen port; `127.0.0.1` when REAPER is on this computer) | every computer's socket opens again |
| Planning Center | `planning_center` | `Net::connect_tcp` (HTTPS) | asks again now |
| Remote access | `remote_access` | `Net::connect_tcp`; `cloudflared` gets `--edge-bind-address` | `cloudflared` restarts |
| Intercom | `intercom` (media, strict) | LiveKit's `rtc.node_ip`, `rtc.interfaces` and `rtc.ips` | LiveKit restarts |
| Crew | `crew.push` | `Net::connect_tcp` (web push) | next push |
| Signage web | `signage_web` | `Net::connect_tcp` (link checks) | next check |
| Alert events | `alert_events` | `Net::connect_tcp` (webhook), `Net::udp` (OSC) | next event |
| Panel buttons | `button_surface` | `Net::connect_tcp` (Companion, webhook) | next press |
| Dante (discovery and control-port check) | `dante` (media) | core's mDNS listener on the port's address; `Net::udp` (control-port check) | scans again |
| Cameras | `cameras` (media) | `Net::connect_tcp` (RTSP over TCP, handed to the RTSP library through a loopback forwarder), `Net::udp` (ONVIF discovery), `Net::fetch` (ONVIF requests) | every camera connects again |
| Art-Net and sACN | `dmx` | `Net::udp` (Art-Net 6454, sACN 5568 and its multicast groups; sending; an ArtPoll broadcast and unicast to chosen addresses when the operator presses Find nodes) | listens again; a look being sent goes on |
| Network discovery | `network_discovery` | `Net::udp` and `Net::connect_tcp` (the questions in each module's `signs()`, asked only when the operator presses Find devices), SNMP | next search |
| Core translation | `translation` | routed WebSocket (realtime) & HTTPS (text) | next connection |

Not steered yet: the remote intercom bridge's media (WebRTC ICE gathers on every interface), the phones' LiveKit
signalling (it arrives on the crew port), and LiveKit's download (the system default, since the intercom port may
have no internet). Dante and NDI are built on this from the start: Dante discovery and control join and send
on the `dante` port via `Net::udp` with multicast options; Dante Virtual Soundcard and Dante Via choose their own
network card in their own app, so set the same one there. NDI reads its own adapter list (`ndi-config.v1.json`); check
what the SDK version supports before writing it per run.

Route notes surfaced to operators cover:

- Linux refused the pin because Relay lacks `CAP_NET_RAW`. The socket still sends from the port's address,
  which works for devices on that port's own network.
- Strict reverse-path filtering (`rp_filter=1`) may drop replies.
- Two ports are on the same subnet. Nothing can steer between them reliably.

On Windows, the weak host model can still send replies out of another port; keep each port on its own subnet.

### Dante

A Dante device's primary and secondary (redundant) ports are the device's, not Relay's. Relay joins one Dante
network, through the port routed to the `dante` class: the primary. Do not declare a second class for the
secondary network. Dante discovery (mDNS) and control (ARC on UDP 4440 and its neighbours) answer only on the
network the device shares with Relay, so a Dante module never falls back: its classes have `media: true`. In the
module's pages and docs, say "works with Dante devices" (Dante is Audinate's trademark), never anything implying
certification; for NDI, "NDI is a registered trademark of Vizrt NDI AB".

### Testing without a second network card

Unit and integration tests in `native/relay-server/tests/` use fake network adapters and loopback-pinned routers so no
second NIC is required. Before a release that changes networking, run the manual
[hardware test plan](reference/multi-nic-hardware-test.md).

## Soundboard channels for Planning Center

The Planning Center page's Team and mics tab offers the audio source channels core holds (see "Gear, ports and channels"):
a module that reads a mixing console (Audio Mixers, #150) reports its input channels there and they appear in the tab's "Add channel" list. The
operator adds the ones they want to the board and assigns each to positions of any service type; until some are reported
they type them in by hand. The board is saved as `planning_center.rundown.channels` (`{id, number, name, channel_ref,
positions: [...]}`), and the rundown turns it into the older position-to-mics shape in `rundown.effective_mics`.

## Lighting cues from another module

A module that wants to fire a lighting cue (a ProPresenter slide tag, a schedule) never depends on `lighting`. The
lighting module provides a `TagAction` as `tag.action.<tag>` while it is on (`relay_core::caps::TAG_ACTION`, see
[Reaching another module](#reaching-another-module)); the answer is a sentence, `Ok` or `Err` (lighting off, the cue is not
on a cue page, or the program did not answer). Only a cue the operator put on a page can be fired this way, never the
controller's whole list, and a press is sent once: a dropped connection is reported, never retried, because the cue
may already have happened. A new lighting program is a backend in `native/modules/lighting/src/`; it gets cue pages,
permissions and the audit trail from the module.

**Cue pages on a screen** (#379). Each page can have its own browser screen at `/screen?lighting=<page>&key=<key>`,
a page of big buttons for a tablet. A page holds the cues the operator chose (a cue may sit on several pages) on a grid
of its own, laid out with core's shared layout editor (#421, see [Boards and the shared layout
editor](#boards-and-the-shared-layout-editor)): each cue is a button with a place in whole cells and a look (text,
shape, colours, icon). Pages saved before #421 with free placement were moved once to the nearest cells of an 8 x 6 grid.
`/screen` is plain
HTTP with no sign-in, so the page's own key is its whole authority: 128 random bits that admin turns on, rotates (the old
link stops at once) and turns off, one per page, so a leaked link opens one page. The key can press only that page's cues,
is shown only by a `lighting.manage` route, and never reaches a config read. A wrong key, a page that is off and a page
that does not exist all answer the same plain 404; wrong keys are counted per address and slowed (429) and never logged,
and a press (20 per 10 seconds per address) is logged only once the key checked out ("Lighting: Worship, Verse (from the
Worship screen)"). The screen is told only `unreachable`, `refused` or `slow`, never the program's own text. Core serves
this through the capabilities named `screen_pages.<query parameter>`, provided by the module (`Host::using_all("screen_pages.")`),
the same way the cue capability works; core never imports the module. Admin and chosen crew roles still press from signed-in pages.

The first backend is **QLC+ v4** (`native/modules/lighting/src/qlcplus.rs`): start QLC+ with `-w`, then set the host and port (default 9999) on the
Lighting page. It lists the virtual console buttons, presses one (a toggle button toggles) and reads which are on. It
also lists sliders (ids like `s14`, set as 0 to 100 percent through `POST /api/admin/lighting/level`) and, when
"Also list the program's functions" is on, scenes and chases (ids like `f12`, toggled by pressing). State comes from one
held connection that re-reads on QLC+'s function pushes and every few seconds, so the page shows lit cues without a
connection per read. It uses the `lighting` traffic class, so it follows the network port chosen for it. QLC+'s OSC and
MIDI routes are not used.

**Show builder** (the Lighting page's Builder tab, `builder.rs`, `lighting.manage`). QLC+'s web API cannot create
functions, so the admin chooses a show file (`.qxw`), adds scenes, chasers and a timed show, and downloads a copy with
them in it (folder "Relay"); the original is not changed and nothing is loaded into QLC+. The running QLC+ must have the
same file open: `getChannelsValues` is how Relay learns what each channel is. Only colour channels and the first
intensity channel without a colour (the dimmer) are set, since fixtures describe reset, lamp and effect speed channels
the same way (a fixture with nothing but such channels is a dimmer pack, so all are set); pan, tilt, shutter and
colour wheels are left alone.

Widgets with several controls list one cue for each (`<widget>.<action>`): a cue list's play, next, previous and stop; a
frame's next and previous page, enable and disable; audio triggers on and off; a clock's start and reset; an animation's
level (`m9`) and preset controls. The grand master (`gm`, plus `gm.off` for a blackout) and "Stop all functions"
(`stop.all`) are always listed. Releasing a button lets go of a flash button. QLC+ must be in operate mode (`-p`): in
design mode it ignores presses, and the web API cannot say which mode it is in. The web API also cannot read the grand
master (the fader shows what Relay last sent) and has nothing for XY pads or speed dials.

The second backend is **ShowXpress / TheLightingController** (`native/modules/lighting/src/thelightingcontroller.rs`; also sold as Showtec QuickDMX
and Sweetlight Controller): its Live API over TCP port 7348. Set the address, port and the Live API password. It lists the
buttons (a cue id is `b` plus ten hex digits of the button's name, since the API knows buttons only by name, so a
rename is a new cue), presses one (a toggle button toggles, a flash button is pressed and let go), releases, and lists
the faders as sliders (`s<index>`, 0 to 100 percent is -100 to 0 on the controller). A held connection follows the
controller's pushes and re-reads the list when its interface changes, reconnecting with a growing wait; a press is
sent once and never retried. Buttons whose name holds a `|` or a line break cannot be addressed and are left out.

The third is **Chroma-Q Vista** (`native/modules/lighting/src/vista.rs`), over OSC (UDP, Vista 3 R5 or later). In Vista, switch on File >
Preferences > OSC > OSC Server Enabled and add this computer as an OSC client; in Relay set the console's address,
the port (8000 unless changed) and the console type (`EX`). Vista has no OSC "jump to cue", so a cue is a playback
button or action grid cell that runs the cuelist, added by hand to a cue page with the id
`<type>.<console>.<panel>.<bank>.<row>.<column>` (`EX.1.0.1.0.0`, or `1.0.1.0.0` to use the console type setting).
Vista lists nothing and reports nothing, so these cues never show on or off. A press is a tap (the OSC strings `true`,
then `false` 20 ms later), exactly as the Bitfocus Companion module sends it; numbers outside Vista's limits (panel 0-10,
bank 0-100, row 0-11, column 0-59) are refused before anything is sent, because Companion warns they have crashed
Vista. The test message only proves Relay could send it: Vista does not answer.

The fourth is **Lightkey** (`native/modules/lighting/src/lightkey.rs`), over OSC (UDP, default port 21600; Lightkey also takes TCP, which Relay does not
use). **Lightkey runs on macOS only, so a church on Windows or Linux cannot use this backend**; the Relay computer can be
any system, since Relay sends OSC across the network to the Mac. Set the Mac's address, the port and, if you want one, a
fade time in seconds (blank lets each cue use its own). A cue is added by hand to a cue page with the id `Page:Cue`,
Lightkey's own spelling with spaces as underscores (`My_Control_Panel:Walk-in`; `selected:` is the page open in Lightkey;
in Lightkey, control-click a cue and choose External Control > Copy OSC Address to see it). Only letters, digits and
`_ . -` are allowed, so the OSC wildcards cannot fire every cue. A press sends `/live/<page>/cue/<cue>/activate` and a
release `.../deactivate`, each with the fade time when one is set. Lightkey lists nothing and reports nothing over OSC
(its feedback is MIDI), so these cues never show on or off. Lightkey's External Control Log (Window menu, OSC tab) shows
every message Relay sends and whether it matched a cue.

## Screens and places

A physical display is one core **screen** (`relay_core::screens::ScreenDirectory`, tables in `app/migrations/0008_screens_places.sql`, #527), with
one name, one **place** (Foyer, Stage, Kids) and an address. Boards, signage, alerts and panels attach to it; a module
never keeps its own list of displays.

**Attach by key.** Call `ScreenDirectory::adopt("<module>:<your id>", name, false)` when your feature learns of a display
(`heard = false` records it without saying it was seen). The same name is the same screen: adopting a key whose name another
screen already has joins that screen, and renaming a screen to another's name merges the two (`ScreenDirectory::rename`). Show
the core name, never a copy of your own. Signage does exactly this: `signage_screens`
keeps what signage adds (address, sound, default playlist) and its name and place are the core screen's.

**What a screen shows.** A screen shows one board or one signage playlist: `normal_*`, or `during_*` while a named schedule
is open, or `hold_*` put on by hand from the Screens page until cleared. `relay_core::screens::showing`
decides; while Signage is off a signage choice falls back to the board it last showed. A browser opened on a board or a
signage address is sent to the right one: the board poll answers `goto`, and the signage state carries `board` with a
port and path (the player follows it). A link from a screen's own address uses `?screen=screen-<id>` so the screen
keeps its identity across the move.

**Alerts and places.** An alert button's `screens` list may hold a place ref (`place:relay:3`); core expands it into
every panel and browser screen in that place. Boards keep the place's name beside its ref (`place_ref`), and renaming a
place carries over.

## The church and its buildings

One Relay serves one church (the **organization**) with one or more **buildings** (Main Sanctuary, Youth Sanctuary, Fellowship
Hall), #1028. Both are in `relay.db` (`app/migrations/0020_organization.sql`, `relay_show::org`), not in `config.json`. Each has a
random id made once: it stays when the name changes and is never given to another building. Refs are `org:relay:<id>` and
`building:relay:<id>`; the cloud, licences and the phone app use them later.

- A **place** belongs to a building, and its name is unique inside that building only (two buildings can each have a Stage).
  Screens, gear and racks take their building from their place.
- **Equipment a module keeps in its own settings** carries `"building": "building:relay:<id>"` on the device, mixer, universe,
  lane and so on; none means the whole church. Give each piece of equipment an `id` and keep them in a list directly under
  the module's settings. The field is core's: `Host::save_settings`, `replace_settings` and `update_settings` carry it over
  from what is saved (`relay_core::screens::keep_buildings`), so a module's cleaner and page need not know it.
- **Never keep a list of buildings.** In Rust ask `Host::using::<BuildingsCap>(BUILDINGS)` (`BuildingDirectory`: `all`, `get`,
  `several`); in a page script use `relayUI.buildingPicker(host, { module, list, id })`, which draws a "Building" field, saves it
  through core (settings and audit log) and draws nothing while the church has one building. Mark the row or card that shows the
  equipment with `relayUI.buildingTag(row, module, list, id)`: the page then gets a "Show building" control that filters by it.
  A page for a church with one building shows no building anywhere.
- Core writes the audit log for naming the church (`org.rename`), `buildings.create`, `buildings.rename`, `buildings.delete`,
  `buildings.move_place` and `buildings.assign` (moving equipment). Removing a building that still holds places or equipment
  needs `?move_to=<building id>`; its equipment is moved by walking the settings for a matching `building` field, so a module
  needs no code for that.
- An upgrade makes one building, "Main building" (renamed after the church the first time its name is saved), and puts every
  place in it.
- **Roles per building** (#1024). A user's role is church-wide; `building_roles` only adds to it. A route that acts on a
  building's equipment opts in with `relay_core::gate::gate_in(host, permission, buildings, route)`, where `buildings`
  names every building the request touches (`None` for anything church-wide; `building_of_item` reads it from settings).
  The church-wide role is asked first; only its 403 asks about the buildings. A route on plain `gate` or `require` takes
  the church-wide role only. Commands are listed to anyone who can run them somewhere (`Caller::can_anywhere`), so a
  command's own route must still ask about its building.

## Gear, ports and channels

One seam, for everything a module has that is a piece of equipment, a connector on it, or a signal through it (#545).
A module provides `gear.<module id>` (`GearFeed`) and optionally `gear.rename.<module id>` (`GearRename`) via `Host::provide`,
and registers route handlers through `core.routes` (`relay_core::routes::RoutesCap`). Core polls the feed and syncs
devices, ports, and channels into the shared tables; a module never keeps its own copy of gear, ports, cables, channels,
or routes.

```rust
// Provided in start() (withdrawn in stop() via host.withdraw_all(id)):
host.provide("blackmagic", "gear.blackmagic", Arc::new(GearFeed(Box::new(move || gear_list()))));
// Returns JSON: { "devices": [...], "ports": [...], "channels": [...] }
```

* `devices` are the boxes the Network map merges (see Gear and racks); read what is already in memory, send no secrets.
  The module's one-sentence `Module::network_map_adds()` stays on the `Module` trait so the map's Sources card can say
  what it adds while the module is off.
* `ports` and `channels` are every connector and signal it has now, as the Ports and Channels sections describe. One it
  stops listing turns missing, not deleted, so its name, note and cables stay. Leave a device out while you
  cannot see it: a Videohub that is not connected does not say how many inputs it has.
* **Switching a module off** withdraws `gear.<id>` with everything else it provided; its gear stays in core, shown as missing,
  with its names, notes and cables. Switching it on brings it back as the same records.
* **Core's own sources** (the audio bus, cpal sound devices, sound-level sources) are not modules and report directly to
  core's catalog. The tally state (`core.tally`, `relay_core::caps::TallyBoard`) carries live program and preview
  flags, not a list of channels: a tally camera points at its channel by `"channel"` (see Channels).

## Gear and racks

A piece of equipment (a switch, an ATEM, a Dante stage box, this computer) is one core **gear** record (`relay_core::gear::GearCap`,
tables in `app/migrations/0011_gear_racks.sql`, #547, part of the gear/ports/channels epic #539), with one name, one **rack** and one
place. A rack is inside a core place (Booth > Rack A); gear sits in a rack, or straight in a place. The network map and
Blackmagic attach to it; a module never keeps its own list of equipment, racks or places.

**Attach by key.** Call `Gear::adopt(&["<module>:<your id>", ...], name, kind)` when your
feature learns of a box. Every key you pass is the same box: keys that two records hold merge them, so a box seen first by
address and later by MAC is one record, and a name, a note and a rack survive a new IP address. A record that has a MAC
is known by it alone and drops its `ip:` and `host:` keys. Do not put an address key on two devices of your own that are
not one box. Refs are `gear:relay:<id>` and `rack:relay:<id>`.

**Names.** The gear's name is what Relay shows. It follows what the source reports until an operator names it
(`Gear::rename`); after that it stays, and nothing is sent to the device unless the module provides `gear.rename.<id>`.
Show the core name, never a copy of your own. Blackmagic keeps a device's connection settings (address, port, kind, tally)
in its own config and its name, model, drawing and place on gear (`blackmagic:<id>`); the rack-or-shelf place is "in a
rack" or "in a room outside any rack", and the list order is the gear's `position`. A module reaches gear, port notes and
cables through the `core.gear` capability (`relay_core::gear::GearCap`, provided by `relay-server`).

**The network map.** It stores what it merges as gear on every fresh read (Dante boxes from mDNS discovery are gear of kind
`dante`, keyed `dante:<host name>` too). A closet on the Network page is a rack inside a core place of the same name. Names, notes
and closets saved in config before #547 move onto gear the first time they are read.

## Ports

Every physical connector is one core **port** on its gear (table in `app/migrations/0012_ports.sql`, #540): a
switch's Ethernet or SFP cage, an SDI input, an XLR, a USB socket, a mains inlet, this computer's network adapter. A ref is
`port:relay:<id>`. A TCP port number is not a port; it stays a field of a host address (`"port": 9910`). Each port has a `key`
(the gear's own name for it: `"12"` on a switch, `"in1"` on a Blackmagic device, the adapter id on this computer), a kind
(`eth`, `sfp`, `sdi`, `hdmi`, `xlr`, `trs`, `usb`, `iec`, `dc`, `other`), a direction (`in`, `out`, `both`), the gear's name for
it, a Relay-only name, a note, and network fields (link, speed, PoE, errors) that are `None` when the source does not say.
`link_up` `None` is "unknown" and stays apart from `false` ("no link", "no signal"): never show a connector as live unless the
device reports it.

**Report, do not keep.** A module lists, under `ports` in its `gear.<id>` answer (Gear, ports and channels), `{"gear": gear_id,
"items": [{"key", "kind", "direction", "gear_name", ...}, ...]}` with every port its gear has now; a port it no longer
reports is marked `missing`, not dropped, so its note stays. Report only while you can see the device (a Videohub that is
not connected does not say how many inputs it has). Keep no list of ports or connectors of your own, in a table, in config,
or in a page script.

Who reports what: the network map syncs each switch's ports (keyed by number) from what its sources merge; core's network
routing syncs this computer's hardware adapters on gear `relay:this`, and a route is saved as
`{"port": "port:relay:<id>", "key": "<adapter id>"}` so it still resolves while the database is down; Blackmagic builds each
model's faces on the server and syncs their connectors while the device is connected. Port notes saved in config before
#540 (network map `"<switch>#<port>"`, Blackmagic `notes`) and traffic routes' `known_ports` move onto ports the first
time they are read.

## Cables

A cable joins two core ports (table in `app/migrations/0013_cables.sql`, #541) on any gear: an ATEM's SDI out
to a Videohub input, an ATEM's Ethernet to a switch port, a device to the switch port UniFi says it is on. A ref is
`cable:relay:<id>`. Each cable says who said so (`by`): `"operator"` for one a person recorded, or the id of the module that
reports it. An operator can remove their own cable and add a note to any cable; a reported cable cannot be removed
(`Gear::cable_remove` refuses it), only annotated, because its source owns it. A port may have more than one cable (a patch panel,
a split), but the same two ports are one cable whichever way round they were entered.

**Report, do not keep.** A module that lets an operator record cables calls `Gear::cable_add(a, b)` via `core.gear`; the
Blackmagic page does, so a cable recorded there shows on the Network page's Cables list and Map, and the other way round.
UniFi's uplinks sync through core's network map: a device's `uplink_port` is the switch port, and the device's own end is
its uplink port or a port `eth` made on it. Keep no list of cables of your own in a module table or default config. Cables
saved in Blackmagic config before #541 move onto core cables the first time they are read.

## Channels

A channel is one audio, video or talk signal an operator thinks of as one thing, such as "Camera 2" (`relay_core::caps::ChannelCatalog`,
tables in `app/migrations/0014_channels.sql`, #542). A ref is `channel:relay:<id>`. A channel is made of **ends**: what each module
reports (NDI's `BOOTH (Camera 2)`, a Videohub input, an ATEM input, a tally camera). Every page shows the channel under one name:
the one an operator typed, else the first reporting end's own.

**Report, do not keep.** A module that has channels lists, under `channels` in its `gear.<id>` answer (Gear, ports and channels),
`{"gear": gear_id, "items": [{"key", "kind", "direction", "number", "gear_name"}, ...]}` with every channel it sees now. `kind` is
`audio`, `video` or `talk`; `direction` is `source` or `destination`; `key` is the module's own stable id for it, kept per module
(put the device id in it when the module has several devices, as Blackmagic does). One it no longer reports is marked `missing`, not
dropped, so its name and note stay; `within: "<key prefix>"` limits that to one machine when a module reports one at a time (OBS).
Report only while the source is readable. Today NDI (sources and Relay's outputs), Blackmagic (ATEM inputs, Videohub inputs and
outputs), OBS (scenes), the audio bus (patched lanes and outputs), audio hardware input channels, sound-level sources and the intercom
(talk) report theirs.

**Joins are the operator's.** Relay never joins two ends by itself. Core suggests likely pairs (the same name, or the
same number on one gear; a name a device gives everything, like "Input 3", is not a reason) and the Network page's Channels section
lets an operator join them, say they differ, or split an end back out. After a join the old ref still works: `ChannelCatalog::by_ref` follows it.

**Pick by ref.** A page that lets an operator choose a channel saves its ref beside the typed name and resolves it through
`core.channels` (`relay_core::caps::ChannelsCap`), flagging a name-only channel that is not matched. The rundown's board
channels and mic labels do this (`channel_ref`, `mic_refs`): a typed name that matches exactly one present audio channel adopts its ref
once. A tally camera may carry `"channel"`, the ref of its video channel, and shows that channel's name. Keep no list of channels of
your own (the intercom keeps its talk settings on its table, and the rundown keeps each channel's positions).

## Routes

A route says which source channel feeds which destination channel, such as "Lobby TV takes Camera 2", with a gain in dB where the
gear has one (`relay_core::routes::Routes`, tables in `app/migrations/0015_routes.sql`, #544). Both ends are core channels (see Channels). A
**salvo** is a saved set of routes taken in one click; its `scope` says whose it is (`ndi`, `blackmagic:<device id>`).

**The module that owns the destination applies it.** It implements `relay_core::routes::RouteProvider` and calls
`routes.register("<module id>", api)` through `core.routes` (`RoutesCap`) when starting (and `withdraw` on stop):
`exclusive()` (whether a destination takes one source or mixes several), `gain()` (per-route gain support),
`apply(end, wanted)` (apply the requested `WantedSource` list and return `""` or a fixed refusal sentence),
`read(end)` (report what the gear currently routes as `Option<Vec<ReadSource>>`), and optional `permission()` (a module
permission that may route its destinations besides `network.manage`, such as `ndi.manage` or `blackmagic.control`).
A module whose gear forgets its routes when it restarts calls `routes.reapply("<module id>").await` from `start()`.

**The gear is the truth.** Route status compares what was asked for (`wanted`) with what the gear reports (`actual`):
`same`, `differs`, `wanted` (the gear cannot say), `actual` (the gear does something nobody asked for here) or `none`.
Pages show a difference and Relay never quietly overwrites the gear. The Network page's Channels list shows both upstream
feeds and downstream destinations for every channel ref.

**Make a route from anywhere.** `Routes::set`, `clear`, `save_salvo`, `take_salvo`, and `delete_salvo` are async methods
on `RoutesCap`. The admin API is `/api/admin/routes` (`network.view` to read, `network.manage` to change), and a board's
**Route** button makes the same route. The NDI page, the Blackmagic page (Videohub) and the audio bus crosspoints all
read and write through it; the NDI router keeps only the outputs it creates (`router_outputs`), the Videohub only its
connection, and the audio bus's crosspoints are the routes into its output channels (`out:<id>:<n>`, from lanes
`lane<n>`). Routes and presets saved by those pages before #544 moved to core the first time they were read. Keep no
separate list of routes, salvos, or matrix crosspoints in a module.

## Signal path

The Network page traces a signal from any connector or channel, upstream and downstream (#821,
`native/relay-show/src/trace.rs`). Core joins its own cables (not network or power ones) and routes. A module that knows a
step core cannot see provides `trace.<module id>` (`relay_core::caps::TraceSource`) in `start` and withdraws it in `stop`,
so turning it off removes only its hops. A hop runs the way the signal goes and says where the knowledge came from and
whether anything disagrees; its ends name a core channel (`end`), a core connector (`port`) or a point of the module's own
(`id`, `name`, `device`). Its `state` is `ok`, `differs`, `unknown`, or a fault (`muted`, `offline`, `broken`), which
replaces a plain `ok` between the same two points. Do not guess a step: where nothing is known, the page says so.

Who says what (#931): Blackmagic, each connector to the signal on it; the Signal map, the patch list; Dante, its
subscriptions and this computer's receivers; Audio Mixers, each input's sends into the mixes (a desk's main bus is not
read); Wireless mics, each channel to its receiver's output (a connector a cable can be recorded from) and, at the same
address, its Dante channel; NDI, multiviews, router faults and routed outputs; OBS, each audio input into the scene on
air (capture inputs are connectors) and that scene to the stream and recording.

## Phones and computers

A phone or computer a person carries is one core **device** (tables in `app/migrations/0009_devices.sql`, #528): a name,
a platform, its user and when it was last seen. A ref is `device:relay:<id>`. What it can do is a **part**, and each part
stays in the table of the feature that owns it, with a `device_id` that references `devices (id)`:

| Part | Table | Owner |
| --- | --- | --- |
| Sign-in trust (a PIN works there) | `trusted_devices` | core |
| Intercom credential | `intercom_devices` | Intercom |
| Wi-Fi check-in (MAC address or hostname) | `crew_devices` | Crew |
| Web push for crew pages | `crew_push_subs` | Crew |

A module that holds a part does three things:

- its migration adds `device_id integer references devices (id) on delete cascade`, so the part goes when the device does,
  even while the module is switched off, and attaches the rows it already holds (one device each);
- it attaches parts to a core device record (matching by user + non-empty user agent when one has no part of that kind
  yet, or creating a new device; an admin can merge two with **Join…**);
- it provides `devices.part.<kind>` (`relay_core::caps::DevicePart`) via `Host::provide` (withdrawn on stop), supplying
  `describe(device_id)` (short sentences for the phones list) and `revoke(device_id)` (ends the part's live side, e.g.
  the intercom closes the phone's socket). Core never imports the module.

"Forget this phone" runs every registered part's `revoke`, then deletes the device row and cascades its part rows
(sign-in trust is deleted explicitly, ending PIN sessions from it). The routes are `GET /api/admin/phones`,
`PUT|DELETE /api/admin/phones/{id}`, `POST /api/admin/phones/{id}/merge` and the signed-in user's own
`/api/admin/me/phones`. A module's own "sign this phone out" still ends only its part.

## Boards and the shared layout editor

Core has one editor for laying items out on a grid (#421): `app/static/layout-editor.js`, drawn by
`app/static/layout-render.js` with `app/static/layout.css`, and validated in `relay-show`. Boards
(`/board/<slug>`, #156) and the lighting module's cue pages use it; any later surface that lays out buttons or widgets
(panel button surfaces #223, crew pages) must use it too rather than build its own.

**The schema.** A grid is `cols` x `rows` whole cells (1 to 24). An item has `x`, `y`, `w`, `h` in
cells and a `style`: `label`, `shape` (rounded, rect, pill, circle), `bg`, `fg`, `pressed` (`#rrggbb` only) and `icon`
(from a fixed list). Store your items next to your own data and validate style/placement server-side so items stay inside
the grid and never overlap. Never send raw CSS to a page.

**In a page.** Load `layout-render.js`, `layout-editor.js` and `layout.css` (the operator panel already does), then:

```js
const ed = RelayLayout.edit(holder, {
  title: 'Worship', noun: 'page', paletteName: 'Cues', inline: true,           // inline: always editing, list beside
  cols: 4, rows: 3, sizes: [[4, 3], [6, 4]], ratio: '4/3',
  items: [{id, kind: 'button', title, x, y, w, h, style, props}],
  palette: [{group, name, kind, type, w, h, props, style}],
  fields: function (item) { return [{key, label, type: 'text' | 'select' | 'check' | 'time' | 'ro' | 'note', options}]; },
  addById: {label, placeholder, make: function (id) { return paletteEntry; }},
  onSave: async function (state) { /* PUT it; throw an Error to keep editing */ },
});
RelayLayout.draw(root, {cols, rows, items}, onPress);   // the same drawing, no editor (a screen)
```

Options for a surface laid out in place on an admin page (the Boards page uses them): `bar: {title, note}` (a bar of
title, note, Undo, Cancel and Save instead of the toolbar), `between` (an element under the bar, such as page tabs),
`tray: true` (the widgets in a row of groups above the grid; a tap drops one in the first free space), `card: true`
(the selected item's settings in a card beside it, with `swatches` for its background), `canvasClass` and `hintText`.
`ed.setBar(bar)` changes the bar's words.

`kind` picks the drawing: `button`, `captions`, `clock`, `countdown`, `text`, `status`, `lines`, `list`, `fader`.
`RelayLayout.update(element, data)` feeds an item live data (`{lit}`, `{lines}`, `{rows}`, `{on_air, live_since,
viewers}`, `{strips}`).

A `fader` widget (#150) draws up to 16 touch faders from `{"strips": [{"id", "label", "pos", "db", "muted"}]}` (`pos` is
0..1, `db` the text shown above it). Like a button it needs its `press_permission`: moving a fader posts `{"strip", "pos"}`
and its mute button `{"strip", "mute"}` to the same press route, and the module reads them from `Pressing::body` in its
`BoardPress` handler. A strip the person touched in the last few seconds is not redrawn from a reading.

**Widgets on boards from a module.** Provide capabilities from `relay_core::caps` while the module is on; core never
imports the module:

- `board.widgets.<id>` (`BoardWidgets`: widget definitions and synchronous live `data(&[Value]) -> Value`), or
  `board.fetch.<id>` (`BoardFetch`: async live data);
- `board.press.<id>` (`BoardPress`: async handler receiving `Pressing` and returning `{"ok": true}` or
  `{"ok": false, "error": "a fixed sentence"}`).

- A widget type starts with the module's id; a `press_permission` must be one the module declares. Core leaves out a
  definition that breaks either rule.
- Settings are checked against `fields`: a `select` keeps only an offered value, text is cut, unknown keys are dropped.
- A board may be public, on the viewer port: live widget data sends nothing private, no addresses and no error text.
- Core checks the press: someone signed in on the operator port who holds `press_permission`, even on a public board,
  at most 20 presses per 10 seconds per address. Audit entries use `Host::note` / `Host::record`.
- While the module is off its widgets stay on boards, drawn as off, and its presses are refused.

**Pages, places and what a screen shows.** A board has pages (each its own layout on the board's grid) and a place
(Foyer, Stage) the Boards page groups by. Which page shows is decided in core (`relay-show`): one page, a rotation
every N seconds (each screen turns it from the clock, so screens agree), a schedule by day and time, or following
another program. A module offers something to follow by providing `board.follow.<id>` (`relay_core::caps::BoardFollow`),
returning `Option<Value>` with `{"name", "connected", "now": {"presentation", "group", "label"}, "suggest": {...}}`
from what is already in memory.

A board's rules match the presentation, slide group or slide label (any case) and pick a page. A page chosen by hand
on the Boards page holds until what decides the page changes. Each screen polls `/board/<slug>/_/data` with its own id,
so the Boards page lists and names the screens showing a board, and reloads them when the board is saved or when
"Reload all screens" is pressed.

## NDI sources, receivers and outputs

The `ndi` module (#294, in Rust since #658) finds NDI sources and owns every NDI receiver. A module that wants video from an NDI
source (a viewer, multiview, router) never opens its own receiver and never names `ndi`; a Rust module asks core for the `ndi`
capability (`relay_core::ndi::NdiCap`, looked up each time with `Host::using`), which the NDI module provides while it is on.

- `sources()` lists `{name, machine, source, address, port, groups, converter, online, width, height, fps, listeners, via_bridge}`;
  empty while NDI is off. A source in a custom group is listed only if that group is watched.
- `subscribe(source, on_frame)` returns a function that stops listening (or `None` while NDI is off or the runtime is
  missing). There is one receiver per source however many subscribe, closed when the last one leaves. `on_frame`
  gets an `NdiFrame` (`width`, `height`, `fps`, `fourcc`, `data` borrowed for the call) on the receiver's thread and must not block.
- `register_output(name, width, height, fps)` returns an `NdiOutput` (`send(bgra)`, `close()`), or `None` (off, missing runtime, or the
  name is taken). Close it only after the last `send`.
- `host.provide(owner, "ndi.outputs.<your id>", ...)` offers pages as NDI outputs (#299): returning
  `[{"id", "name", "url", "alpha", "group"}]`, where `url` is a path on the viewer port or `http://127.0.0.1:<port>/...` for
  a page on a port of its own (anything else is ignored). The NDI page lists them for the operator to switch on; the NDI
  module renders each in a hidden browser and sends it. Signage offers each signage screen this way, never importing `ndi`;
  the NDI module lists core's screens, overlays and public boards itself (a board that needs a sign-in cannot be rendered).

The router (#298) and page outputs are in `docs/ndi-router-and-outputs.md`.

Discovery is mDNS (`_ndi._tcp`) plus extra addresses asked directly; a BirdDog converter's `_birddog._tcp` adds what it
is set to. Everything that talks to NDI runs in Rust (`native/relay-ndi` and `native/modules/ndi/`, #606): the finder, a
receiver thread per source, senders, routers, the picture scopes, the audio meter, the viewer's JPEG encode and the test
patterns. The NDI runtime is installed separately (NDI's licence does not let Relay bundle it; `native/relay-ndi` opens
it with `dlopen`, so a build needs no SDK): without it the module says so on its page and stays off. Board widgets:
`ndi.summary`, `ndi.sources`, `ndi.source`, `ndi.view`. Discovery servers (#295) are set on its page and written to an
NDI config in Relay's state folder; see `docs/ndi-discovery-server.md`.

**The single-source viewer** (#296, `native/modules/ndi/src/`): `/ndi/view/<source>` plays one source in a browser as
MJPEG (`/ndi/stream/<source>`), on the HTTPS operator port only (`panel_prefixes`) and behind `ndi.view`, so it stays on
the LAN. A source is a **feed**: one lease on the shared pool, one JPEG encode at most `view_fps` times a second (Rust,
`relay-ndi`), sent to every browser watching it; nothing is encoded with no viewer, and the lease is given back with the
last one. `view_fps` (1-30, 15), `view_quality` (20-90, 60), `view_width` (320-1920, 1280) and `view_max` (1-8, 4
sources at once; the next is a 503) are settings, and so is `view_bandwidth` (`high`, the default, or `low`): "Picture
detail" on the NDI page. Low takes NDI's reduced-size stream for the viewer and multiviews, not for analysis or the
router (a bare 1080p full receiver grows about 800 MB, a low one stays near 90 MB); an open feed keeps its receiver until
its last viewer leaves, and a low receiver does not report frame size, so the sources list takes it from the scan. A
source with a camera number in `tally` (source name -> number) gets a red or green border from core's tally state
(`core.tally`, `relay_core::caps::TallyBoard`, filled by the ATEM, OBS and Tally Arbiter modules, which NDI lists in
`uses`). The audio meter reads a peak level the receiver sends alongside video (`audio_db`, from the Rust receiver;
proved on a real NDI stream carrying a -23 dBFS tone, #606). WebRTC would add lower latency and audio; it is not built.
The `ndi.view` board widget is a tile drawn by core's `frame` kind (`{"image": "/path", "tally", "note"}`): it shows
only for people signed in on the operator port, since it reads the same stream.

**Multiview** (#297, `native/modules/ndi/src/`): saved multiviews (`multiviews` in the NDI settings, up to 20) are
a layout (2x2, 3x3, 4x4, or 1 big with 5 or 7 small) and one box each: an NDI source (label, audio meter, tally border
from the source's camera number), a clock, or a countdown (to a time of day, or to the next service start). Each has a
page, `/ndi/multiview/<id>`, and a stream, `/ndi/multiview/<id>/stream`, on the operator port behind `ndi.view` like the
single-source viewer. Relay composes the picture once in Rust, at most `view_fps` times a second, however many
browsers watch it, holds one pool lease per source while anyone watches and releases them all after the last leaves.
`view_max` does not apply (a 4x4 holds up to 16 receivers). The service countdown asks for `plan.starts_at` via
`Host::using`, the capability a module that knows service times (Planning Center) provides. **Not built:** sending the
composed picture out as an NDI source (#299 has no output yet).

## Recording and presentation hooks (and reaching another module)

A module that wants a recorder to start, stop, drop a marker or run an action never imports `reaper`. It looks up
`reaper.recording` via `Host::using`, provided by the REAPER module while it is on (#413). The answer is
`{"ok": true, "done": [names]}` or `{"ok": false, "error": "..."}`; with a `source` the REAPER module writes a system
audit entry saying where it came from.

`host.announce(relay_core::caps::PRESENTATION_UP, name)` is called by the ProPresenter module each time a new
presentation is up. A module that wants to know registers a callback with `host.listen(owner, PRESENTATION_UP, cb)`
(withdrawn via `host.withdraw_all(owner)`); the callback must not block. REAPER uses it for its song markers.

## Audio sources and outputs

Core captures and plays audio through the Rust audio bus (`native/relay-bus` and `native/relay-audio`), which registers
local sound devices via `cpal` (`relay-bus-cpal`). A module that brings network audio in or out (e.g. NDI, Intercom)
registers its source/sink through the core audio/lanes capabilities while on and withdraws it on stop.

Capture reads one bus lane (`audio_lane`, 1 to 32, default 1): the input itself is patched to that lane on the Audio bus
page. Resampling to 24 kHz, metering, silence gating, reconnecting, and fan-out to consumers stay in core (`relay-bus` /
`relay-audio`), so a source only delivers frames without allocating or blocking in its callback.

### The 32-lane audio bus

Core runs a 32-lane mono audio bus at 48 kHz (`native/relay-bus`, `native/relay-audio`, #92). Any device of any
registered source can be patched to any lane; a crosspoint **matrix** routes lanes to **outputs** of up to 32 channels.
It is always on (there is no switch): with nothing patched it opens nothing, and a device that is missing is a lane or
output that waits and reconnects. The operator's setting, saved in `audio_bus` and edited through
`GET`/`POST /api/admin/audiobus`:

```json
{"lanes":   [{"lane": 1, "name": "Pastor", "source": "cpal", "device": "Core Audio: Scarlett", "channel": 0},
             {"lane": 9, "source": "ndi", "device": "Camera 1", "channel": 0}],
 "outputs": [{"id": "monitor", "output": "cpal", "device": "Core Audio: Speakers", "channels": 2, "latency_ms": 60}],
 "matrix":  [{"in": 1, "out": "monitor", "ch": 1, "gain_db": -6}]}
```

A device is opened once however many lanes use it, and changing one lane, input or output leaves the others running.
Modules tap lanes through `relay-core::lanes` (never blocking on the audio callback thread). Relay's own sounds
(`alerts`, `test`, and `speech:<language>`) play to named destinations routed to output channels like any lane. Outputs
follow each lane's clock with a resampler trimmed by at most 0.5%, so two devices on different clocks do not click; the
cost is the output's `latency_ms` (default 60) of passthrough delay.

## Public pages on the viewer port

A module needs nothing from core to serve a page there: a path listed in `route_prefixes` and not in `panel_prefixes`
(or an admin or listener prefix) answers on the viewer port too, with the server's CSP and Host and Origin checks.
The viewer port has no sign-in and is plain HTTP, and a remote access tunnel points at it, so the route carries its
own rules. Talkback's `/talkback` (#97, `viewer.rs` and `access.rs`) is the example of one behind a PIN: the PIN is
posted, never in a URL, and swapped for a short-lived cookie that the page's data and its `Module::stream` both check.

## Pages that need HTTPS

A module whose pages need a secure context (a service worker, the microphone, web push) lists their prefixes in
`Module::panel_prefixes`, each under `route_prefixes`. Those paths answer only on the HTTPS operator port; on the
plain-HTTP viewer port, and so through a remote access tunnel (which points at it), they answer 404. The crew app
(`native/modules/crew/`, `app/modules/crew/`) is the example. A page that needs a sign-in uses
`PageService::gate(&parts, perm)` via `core.pages` (`relay_core::caps::PagesCap`), which returns the signed-in `Caller`
or the response to send instead (the sign-in form, or "not allowed"); a route used by a browser that sends no cookie (a
web app manifest, a service worker) is public on purpose and must carry nothing private.

## Tabs on the crew page

The crew page (`/crew`, the `crew` module, #226) hosts the other crew features as tabs. A `CrewTab` (`id`, `title`,
`template`, `permission`) in `Module::crew_tabs` adds one for a signed-in user who holds `permission` (one the module
declares) while the module is on. The module's template in `app/modules/<id>/templates/` is rendered inside the tab's
panel and the scripts in `Module::crew_scripts` (from `app/modules/<id>/static/`) are loaded on the page; the page fires
a `crew:tab` event on `document` when the tab changes. The routes a tab calls check the permission themselves. A tab
that needs the microphone lists the page in `Module::microphone_pages` (`&["/crew"]`): only then, and only while that
module is on, is the page sent `microphone=(self)` instead of `microphone=()`. A tab that needs the phone's position
(crew check-in, #231) lists the page in `Module::geolocation_pages` the same way and is sent `geolocation=(self)`.

## The audit log

Every change made through a module's `/api/admin` route already goes in the audit log (#172),
with the person or API token that made it, once it succeeded: core's middleware writes it as
"`POST /api/admin/<your path>`". To say what happened in words, call `Host::note` inside the handler:

```rust
host.note(&parts, "mixer.scene_recall", "Recalled a mixer scene", &name, None).await;
```

A `POST` that only reads (it asks the other side again and saves and sends nothing) calls `Noted::only_read(&parts)`, and leaves
no entry. The route keeps its permission.

For the module's own work with no request behind it (an overnight sync, a schedule firing), call
`host.record("mixer.sync", "Synced the scene list", "").await`; with no request actor it is entered as Relay itself.

- the action is `<module id>.<what>`; the log's Kind filter lists it under the module's id;
- `summary` is the sentence people read; `target` names what it acted on;
- `detail` is a small JSON object of plain values. Never put a password, token, key or request body in
  any field: the log is read by every Admin.

Neither call fails the request: a database that is down drops the entry and logs a warning.

## The incident timeline

"What just changed" (#1147) is the Timeline page, the board widget of the same name and `timeline.csv` in a
recording's download. Operators' actions, module switches, a module's health going bad or coming back, alerts,
streams and cues reach it from core on their own. A module adds what only it knows, such as a device dropping off:

```rust
relay_core::timeline::add(&host, "my_module", Kind::Connection, Level::Warning, "Stage receiver stopped answering");
```

- The kinds are connection, module, alert, action, stream, mic and cue; `add_by` also names who did it.
- Report a change once, when it happens, not on every poll.
- Keep a failure readable after things work again: Alert events adds one entry when a destination fails and one when it is
  reached again with how many events were lost, naming the host only, never the address's path, query or sign-in.
- Operator roles read the timeline, so never put a password, token, key, message text or request body in an entry.
  `timeline::scrub` hides what looks like one, as a second line of defence only.
- The call never blocks or fails: a full queue drops the entry and says how many were dropped. Entries are kept for
  14 days, at most 20,000.
- A change with no `Host::note` is told by the name of the command that sends the same request, and otherwise by the module's name
  and the words of the path ("Removed from Intercom: channels").
- An audit entry with no person behind it (`Host::record`) reaches the timeline only for captions and automation.

## Per-user preferences

Each person's own choices (a layout, a default view, a language) are kept per user in SQLite (#173), so they follow the
person to every device.

- `scope` is the module's id; core's own are under `"core"`;
- a name is lowercase, `a-z`, `0-9` and `_`, with up to two dots (`"layout.columns"`);
- a value is plain JSON of at most 4000 bytes, and a person keeps at most 200 preferences in all;
- they are personal, not configuration: never put a secret in one, and they are not in the audit log;
- they go when the user is deleted.

A page reads and writes the signed-in user's own through `GET /api/admin/me/prefs` (every scope),
`PUT /api/admin/me/prefs/<scope>/<name>` with `{"value": ...}`, and `DELETE` on the same path. The
API accepts `core` and the id of any installed module. `GET /api/admin/me` carries them too, so a
page has them as it loads.

**A preference is untrusted input.** Any signed-in user, of any role, and any API token can store any
plain JSON under `core` or under any installed module's id, so a read under `scope = "mymodule"` returns
whatever that person sent through the API, not necessarily something your module wrote (#288):

- check the type and range before using a value: a number is a number within the limits you allow, a
  choice is one of the strings you expect; otherwise use your default;
- never let a preference pick a host, port, path, file name, URL or command argument, or anything else
  the person could not already choose for themselves;
- show one on a page with `textContent` (or other DOM APIs that make text), or in a template through
  MiniJinja's autoescaping; never through `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`,
  or `|safe` (#289). An API token's holder could otherwise plant script that runs in the
  person's signed-in admin session. `tests/test_prefs_render.py` refuses a line that sends a preference
  to one of those; it reads line by line, so it cannot see a value passed through a variable first.

## Steps for the "No sound?" walk

The "No sound?" walk (#263) starts at Relay's input and walks upstream so a volunteer can see where
the sound stops. Core owns the first steps (is Relay capturing, is sound arriving). A module that knows a link further
upstream (a Dante input, a sound desk mute) provides `nosound.<module id>` via `Host::provide`, taking the capture
status and returning ordered steps (`id`, `title`, `state`, `checked`, `look`), from nearest Relay to farthest. `state`
is `"ok"`, `"fail"` or `"unknown"` (Relay cannot read it: never a guess); `checked` says what Relay looked at, `look`
what the person should do next. Add steps only when the input is yours, and read what the module already knows: send
nothing. The walk stops at the first `"fail"` and shows the rest as not checked. Providers carry an upstream order
(lower is nearer Relay: Dante 10, the sound desk 20), so the nearest fault is reported first. Shown on the admin Health
page and on the crew page's "No sound?" tab.

## Livestream status

A module that watches a livestream (OBS, Resi, YouTube, ...) publishes into the shared stream status capability in core
(`core.streams`, `relay_core::caps::StreamsCap` / `StreamBoard`), which the status view (`/status`, and a panel on the
Status feed) shows:

```rust
if let Some(streams) = host.using::<StreamsCap>(caps::STREAMS) {
    let _ = streams.0.publish("obs", StreamEntry { label: "OBS Studio".into(), on_air: true, health: "ok".into(), .. });
}
```

The source is the module's id. Publish from the module's own background work when what it knows changes, and call
`clear("<id>")` on stop, so a module switched off leaves nothing on the screen. The status view is on the viewer port
with no login: put reasons, addresses and keys in `detail`, never in `label`.

**OBS Studio** (`native/modules/obs/`, #250) publishes one entry per OBS computer it follows (up to four: a stream PC
and a record PC, say), with the source `obs_<computer id>`. It holds one obs-websocket 5 connection per computer and
does everything over it: following the scene and the outputs, switching scenes, the admin preview and the caption
sender. Health is fixed: error when OBS cannot be reached or the stream stopped without passing through "stopping"
(for ten minutes, or until it starts again); warn while reconnecting or when over 1% of frames were dropped (network),
skipped (encoding) or lagged (rendering) in the last minute; ok while streaming or recording; idle otherwise.

**YouTube** (`native/modules/youtube/`, #252) publishes one entry, `youtube`, labelled "YouTube": on air while the
channel has a broadcast whose lifecycle is `live`, with the summed concurrent viewers and the earliest start. It signs
in with core's device sign-in (below) and checks through the YouTube Data API, whose daily quota every install shares,
so it waits `live_s` (60 s) while it or any other entry in the stream status is on air (`others_on_air`) and `idle_s`
(600 s) otherwise, and stops asking until after midnight Pacific when the quota is used up. Health: warn when the
sign-in is refused or the channel cannot be read, ok while live, idle otherwise. Broadcast titles go in `detail` only.

**The expected stream** (`native/modules/youtube/src/expected.rs`, #1224): "the channel is live" is also true while last
week's broadcast is still running, so an Admin can choose the one broadcast that should go live. The YouTube page then says
what YouTube reports for that ID (waiting, live, ended, missing, or not verified once the answer is over 15 minutes old),
its watch link, and any other live broadcast by name. It is read from the list the live status reads anyway; when it is not
in that list it is asked for by ID (1 unit): once when chosen or when it leaves the list, on Check now, and at most every 5
minutes from an hour before its start to three hours after. An encoder the Admin pairs with it is compared by event ID
through `stream.encoder.<module id>` (`relay_core::caps::EncoderFeed`), which a module that follows encoders provides. The
feed carries the encoder's name, whether it sends, the event ID and how old that reading is, never a stream key or server,
and the permission a caller must hold to be shown it. Nothing here changes a broadcast or an encoder, and nothing goes in
the login-free stream status.

**Scheduled streams and Planning Center Publishing** (`native/modules/youtube/src/schedule.rs`, #411): the YouTube module
`uses` Planning Center. Its planner lists upcoming broadcasts every 30 minutes (only while a schedule or a linked
episode is set up), creates and binds one broadcast per service (weekly rules and followed service types' plans,
remembered under `created` so none is made twice), and writes the matching broadcast's watch link into each linked
Publishing episode's times through the `plan.api` capability (`relay_core::caps::PlanServices`: `channels`, `episodes`,
`set_episode_video`). Creating needs a scope that can write: `youtube.force-ssl` through relay-cloud, `youtube` with a
church's own device-flow app. Refusals use fixed sentences, never raw error text.

**Scenes from another module.** A module that wants to switch a video scene (a ProPresenter slide tag) never depends on
`obs`: the OBS module provides a `TagAction` as `tag.action.obs` while it is on. Every connected OBS computer that has a
scene of that name (any case) switches; the answer is a sentence, `Ok` or `Err`. When an operator maps scenes to camera
numbers, the OBS module also publishes into core's tally (`core.tally`, `TallyBoard`) as `obs_<computer id>`.

## Signing in to another service

A module whose service needs a signed-in account (YouTube) uses `relay_core::oauth` (#304, #1130) instead of asking the
operator to paste a token. It knows no service and does the whole life of a sign-in: start, finish, keep, refresh,
revoke and "needs signing in again". Relay on a church's own computer has no callback URL, so **Connect** opens a
sign-in that returns to Relay's cloud (which does the `state` and PKCE checks), or, with the church's own app, shows a
short code for OAuth device authorization (RFC 8628). There is no Facebook sign-in yet (#998), and relay-cloud holds the
app secrets, so a new service also needs its relay-cloud route.

- **Describe the service.** Give `oauth::Account::new` a `Provider` (the module's id, the service's name, its traffic
  class, the device, token, revoke, broker and identity URLs, and a function that reads the account's name), plus how to
  get the church's own client and the scopes. Least scope: ask to write only when a feature needs it.
- **Keep it sealed.** The account is one JSON value in the module's own settings (`oauth::SETTING`, `"account"`), under
  the settings key named after the module. Put it in `defaults` as `""` and in `secret_settings`, and drop it in
  `public()`. A refreshed access token stays in memory; `config.json` is written only on connect, disconnect and a
  rotated refresh token.
- **Routes.** Merge `oauth::routes(account, "/api/admin/<id>/account", "<id>.view", "<id>.manage")` into the module's
  router. Give `<id>.manage` `min_role: "admin"`, so only Admins and Owners connect or disconnect. A page that puts the
  account in its own reply uses `status_for`, which leaves a waiting sign-in's link and code out for everyone else.
- **Health & Stop.** Surface `account.health()` in the module's health, and call `account.close()` in `stop()`.
- **The page.** `RelayOAuth.mount(container, '/api/admin/<id>/account', {manage: '<id>.manage'})` (core's
  `app/static/oauth.js`) draws the Connect card. It shows only the account's name, its scopes and who connected it.
- **Audit.** Connect (with who pressed it), disconnect and the service refusing Relay's sign-in are recorded as
  `<id>.connect_start`, `<id>.connect`, `<id>.disconnect` and `<id>.signed_out`, never with a token.
- All calls go out through `Host::net()` on the module's traffic class, over `https://` only.
- Disconnect asks the service to revoke Relay's access; if it does not confirm, the card tells the operator to remove
  it from the account's own security page. Say how in `docs/guide/src/58-connected-accounts.md`.

The client IDs Relay signs in with, and how to make them, are in
[reference/oauth-apps.md](reference/oauth-apps.md).

## Start and Stop (the stream)

Start does not mean "start captions" (#592). Core owns Start and Stop (`relay-captions` / `relay-server`): it opens the
stream (a running flag and a clock), runs live captions and translation as one part of it while the operator keeps
**Run live captions and translation with Start** ticked (`stream_captions`, on by default), and announces the change.
With captions off, Start needs no key and no audio input. A caption start that is refused (no key, no sound card)
refuses the whole Start and leaves nothing half started.

A module that wants to follow Start and Stop never imports the stream's internals. It listens on `Host::listen` for
`"stream.started"` and `"stream.stopped"` (withdrawn on `stop()` / `withdraw_all`); callbacks must not block (signal the
module's own async task). Follow only when the module's own setting says so, so nothing starts a recorder or an encoder
that its operator did not ask to be tied to Start.

Following Start and Stop today: **OBS** (per computer, "Start recording when Start is pressed" and "Go live when Start
is pressed"; Stop ends only what Start began, never an output the operator started by hand) and **REAPER** (per computer,
"Record while Start is pressed", beside the stream and schedule options).

The admin status keeps `running` and `started_at` for the stream and adds `stream` (`running`, `started_at`,
`captions`) and `captions_running`. The viewer feeds and the status feed keep `running` for the captions themselves.

## Captions from another module

Core hands every committed line, after the blocklist, to the recorder and registered line sinks (`relay_core::hub`).
A module's line sink must not block: queue the line on a bounded channel and send it from the module's own task so a
slow sender can never cost viewers a line. The OBS module's caption sender is the first: per computer, a switch and a
language (the source captions or one translation), finished lines only, split to 32 characters for CEA-608, sent with
`SendStreamCaption` and only while that OBS is streaming.

## Talkback text from another module

Keyword hits (#840) are offered apart from the lines, as `talkback.hits` and the `talkback.hit` event: see "Keyword
alerts used elsewhere" under Talkback in `docs/rust-server.md`.

The Talkback module (#93, `native/modules/talkback/`) transcribes one or more audio bus lanes on sessions of their own,
with a transcription backend chosen apart from the captions (blank follows the main feed's). Its text is kept in the
module, never in `hub`, so it cannot reach the caption feeds, a recording or an export. Another module reads it through
`Host::using("talkback.lines")` (recent lines and subscription events for `delta` and committed `line`). Talkback is a
second stream of billed audio seconds: its status shows them beside the main feed's.

Talkback can run several lanes at once (#842: production, audio, camera party lines), each with its own audio input,
session, transcript and cost. `recent` is all the lanes together, oldest first by time; every line and event names its
lane (`lane_id`, `lane_name`), and `seq` counts within a lane. A reader written for one lane keeps working: with one lane
there is one `lane_id`, and nothing else changed.

A module that **shows the text to a signed-in person** uses neither of those, which carry every lane. It uses
`lanes_of(account)` (the lanes that account may read) and `follow(account, lane, headers)` (that lane's feed as the
response to answer with), so Talkback alone decides who reads. Crew chat does this for its Talkback channels (#716) and
stores none of it.

A backend that tells voices apart reports who spoke through `SessionRequest::on_turn` (core's `Turn`), and Talkback then
labels each line with a `speaker`, a `name` and a `confidence` (all `null` when nobody has). `subscribe` also gets
`{"type": "label", ...}` when a turn labels a line already sent and `{"type": "speakers", "speakers": [...]}` when the
speakers or their names change; a listener that only reads `delta` and `line` is unaffected. The same text is published
as `GET /stream?stream=talkback` to a guest who has given a lane's PIN, and on the crew page to the accounts that are
members of the lane (see "One person in several lanes" and "The reading page" under Talkback in `docs/rust-server.md`);
it is not a caption stream and is not listed with them.

A Talkback lane can start and stop with the schedule (#841): it listens from a set number of minutes before a service
starts until a set number after it ends. The module reads the services through the core capability
`core.schedule_windows` (`ScheduleWindowsCap`: `(from, to)` in UTC seconds, the windows of the schedules picked for
the engine that overlap that range, merged where they touch), so it names no scheduler and keeps no copy of the day
logic. See "Start and stop with the schedule" under Talkback in `docs/rust-server.md`.

### Talkback voices (#96)

Talkback keeps a roster of saved speaker names on disk, shared by every lane, and can suggest a name for a returning
voice. A module that wants the audio a session hears sets `SessionRequest::on_audio` (core's `OnAudio`: mono 24 kHz
PCM16 and the wall-clock time it began). The server hands it the same lane audio through a second tap consumer, only
while that session runs; the audio never leaves the process. The voice print is a 512-number vector from the 3D-Speaker
CAM++ English VoxCeleb ONNX model (29 MB, Apache-2.0), run by pure-Rust `tract-onnx`; the operator installs the file at
`<state dir>/talkback/voice/model.onnx`, and with no file Talkback only keeps the roster. Matching is off until the
operator turns it on (`PUT /fingerprint`). A match is only a suggestion the operator accepts or rejects, and a rejected
name is not suggested again that session. Measured on 26 real LibriSpeech speakers (CC BY 4.0, clips in
`native/modules/talkback/tests/voices`): 0 false matches in 6,450 comparisons at the 0.6 threshold, 2.7% false
rejects. That is clean audio; comms audio is not yet measured (#884). To score a recording of your own (clips named
`<person>_<anything>.wav|flac`, at least 3 each), from `native/`:
`cargo run --release -p relay-module-talkback --example voice_accuracy -- <model.onnx> <folder>`. Prints are in `prints.json` beside `roster.json` (both 0600), never returned by any route and removed when a
name is forgotten; the audio kept for matching is in memory only.

## Shared helpers for module scripts

Core's `app/static/relay-ui.js` (#461) gives every script `window.relayUI`. The operator panel, the crew page and
every standalone page whose script uses it load it first; a new page that uses it adds
`<script src="{{ static('relay-ui.js') }}"></script>` before its own script.

| Helper | What it does |
|---|---|
| `can(perm)` | True when the signed-in user holds the permission (true on a page with no permission check). |
| `api(method, path, body, opts)` | One JSON request. Throws an `Error` carrying the server's sentence (or "That did not work."), `.status` and `.data`. `opts`: `cache: 'no-store'`; `session: true` sends an ended panel session to the sign-in page; `note: element` writes the error there and answers `null`; `reload: [401]` reloads the page on those statuses; `status: true` makes the fallback "HTTP 500". |
| `client(opts)` | `api` with those options fixed: `const send = relayUI.client({ cache: 'no-store', session: true })`. |
| `el(tag, attrs, ...children)` | An element. `attrs` is a class name or an object of properties (`text` sets the text); children are nodes or text. Never markup. |
| `say(target, text, bad, opts)` | A status line (element or id), marked `err` or `ok`. `opts`: `plain`, `hide` (hidden while empty), `ms` (a toast that hides itself). |
| `confirm(text)` | A promise for the operator's yes or no: `if (!(await relayUI.confirm('Delete it?'))) return;`. |
| `button(text, fn, opts)` | A `type=button` button. `opts` is a class (`'primary'`, `'danger'`, `'quiet'`, `'sm'`) or `{ cls, error }`; with `error` a click clears it, disables the button while `fn` runs and shows what `fn` threw. |
| `buttons(error)` | `button` with the error line fixed: `const button = relayUI.buttons(showError);`. |
| `field(label, control, id)` | A `.field`: the label above the control, joined to it. |
| `fieldError(control, text)` | Says what is wrong right under a field (which needs an id): marks it invalid, joins and announces the message, moves the focus and the page to it. The next edit clears it, or an empty `text`. |
| `stackRows(body, id)` | Call after drawing the rows of a `<table class="stack">`: on a phone each row becomes a card with the record's name (column `id`, 0 by default) beside its buttons and every other cell labelled with its heading. A heading that only a screen reader reads (`.sr`) or an empty one marks the column of buttons. |
| `pill(text, cls)` | A status pill with its dot (`'on'`, `'warn'`, `'err'`, `'idle'`). |
| `link(text, href)` | A link that opens in a new tab without handing the page to it. |
| `kv(dl, term, value)` | A `dt`/`dd` pair added to a `<dl>`, skipped when the value is empty. |
| `note(target)` | A function that shows an error line in `target` and hides it while empty. |
| `shown(node)` | True while the node's tab panel is open and the page is in front. |
| `portPicker(host, opts)` | Choose one port by its core ref (#546). Opens a drawer: gear on the left, its ports on the right, with a kind filter. `opts`: `value`, `kind` (fixes the connector kind), `label`, `disabled`, `onChange(ref, item)`. Returns `{ value(), set(ref), lock(kind) }`. |
| `channelPicker(host, opts)` | Choose one core channel by its ref. `opts`: `kind` (`audio`, `video` or `talk`) and `direction` (`source` or `destination`), either of which shows as text when fixed, plus `value`, `label`, `empty`, `disabled`, `onChange(ref, item)`. |
| `taskTabs(page)` | Turns two or more direct children with `data-task` into a keyboard-accessible tab set. The operator panel calls this once per parent of labeled sections. |
| `routeEditor(host, opts)` | Destinations down, sources across, one dot per route; audio takes a gain, video one source. Core stores the route and the module that owns the gear applies it. `opts`: `kind`, `provider` (only that module's ends), `gear` (only ends on that gear id), `anySource` (sources from every module), `perm` (the module permission that may route, as in its `routes.<id>`), `source(c)` and `destination(c)` (keep a channel), `extra(c)` (a node under a destination's name, such as a Remove button), `empty`, `onChange()`. Handle: `reload()`. Used by the NDI router, the Videohub routes on the Blackmagic page and the Audio bus page. |

Use them by alias (`const el = relayUI.el;`), never by copying. A helper core lacks is added to `relay-ui.js`, not
written into the module. `tests/test_ui_contract.py` fails on a module script that defines its own `can`, `api`,
`el`, `say` or `confirm`, on any direct `confirm()` call, on a page that loads a `relayUI` script without
`relay-ui.js` before it, and on any function body of more than 60 characters copied between two scripts. The copies
that were already there are listed in `tests/ui_contract_baseline.txt`, which may only shrink. The same test fails on any script other than `relay-ui.js` that calls core's `/api/admin/routes`, or reads its channel list or its cable gear list, to build a choice of its own; the baseline for that rule is empty, and the Network page's own list scripts are the only ones named in it.

These helpers are for a module's browser scripts. The server side has one pattern of its own for reaching core and
other modules, `Host::provide()` and `Host::using()` (see [Reaching another module](#reaching-another-module)); a
script never calls another module's routes by name either, since core pages and scripts do not name a module's routes.

## Shared styles for module pages

Every control is drawn by `app/static/components.css` (#463) on the tokens in `app/static/tokens.css`: buttons
(`button`, with `.primary`, `.danger`, `.quiet`, `.sm` and `.icon`), fields (one height per size: 34px, or 28px with
`.sm`), `.badge`, `.pill`/`.spill`, `.tabs` (mark the chosen tab with `aria-selected=true` or `.on`), `.seg`, tables
(`table` or `.tbl`), `.note`, `.notice`, cards (`main section`, `.pcard`), `.lrow` list rows and the switch. A module
places these; it does not redraw them.

For separate tasks on an operator page, give sibling sections a `data-task` label. Two sections with the
same label share a panel. The first available task opens by default unless a section has `data-task-first`.
The helper observes changes to each section’s `hidden` attribute. Use `data-tasks` on the parent only for
static panels with unique labels and IDs where the tab bar itself can control `hidden`. Left and Right switch tasks, and Home
and End select the first and last. Keep related controls together in a `.task-pair` wrapper when they need to
be visible side by side. Audio input in `app/templates/admin.html` shows both patterns.

The tab helper owns the task wrapper's `hidden` attribute. Keep conditional sections inside the wrapper so
permission and device state can still hide them independently. Switching tasks keeps the original controls and
unsaved edits. For polling that only needs to run while visible, check the control's `closest('[hidden]')`.

- A module's styles live in its `static/*.css`, named in `admin_styles` (loaded by the operator panel while the module
  is on, for a user who may see one of its pages) or `crew_styles` (loaded by the crew page with its tab).
- Sizes, colours and radii come from the tokens: `var(--fs-sm)`, `var(--ctl-h)`, `var(--r-ctl)`, `var(--ok)`,
  `var(--danger)`, `var(--inset)`, `var(--font)`, `var(--mono)` and the rest in `tokens.css`.
- No `<style>` in an admin template, no CSS written from a script (`style.textContent`, `insertRule`, a `<style>`
  element, `cssText`), and no font stack outside `tokens.css`.

`tests/test_style_contract.py` enforces this with a ratchet: the literal px font sizes, hex/rgb colours and px radii
in each file may only go down from `tests/style_contract_baseline.txt`. `tests/e2e/styles.e2e.ts` checks the drawn
result: on every operator page, in every preset, buttons are 34, 28 or 32px tall and text sits on the type scale.
The pages that keep their own sizes (the viewer pages, overlay, rundown, signage, boards and cue canvases, tally,
stage, the crew phone pages) are listed in `docs/ui-audit/standardization-spec.md`.

## Shared names, days and clock times

Core and every module compare names and read days and times through `relay-core` (#522, part of the
shared-concepts epic #521, audit in `docs/reference/shared-concepts-audit.md`):

- `relay_core::text`: `same_name(a, b)` and `fold()` (case and spacing ignored) for matching a scene, cue, team,
  position or tag by name; `plain()` and `strip_accents()` for fuzzy matching.
- `relay_core::timewin`: **days count from Sunday = 0** everywhere.

**Time columns are ISO UTC text** (#529): a new column is `<name>_at text` (`2027-01-15T08:00:00Z`), not a number.
A session of the remote intercom is a row of `intercom_sessions` with `via = 'remote'`, not a table of its own.

## Named schedules and the Relay time zone

One time zone, set under **Settings > System** (`config.timezone`, `relay_core::schedules::clean_zone`), is read by every
schedule, signage slot, board row, call time, YouTube rule and Planning Center fallback (#526, part of #521). A module
has no zone setting of its own; an older one is carried over on load.

A **named schedule** (`native/relay-core/src/schedules.rs`, config `schedules`) is a name plus weekly windows and
one-off dates, and can also be open around each service time of today's Planning Center plan (`plan_times`, with minutes
before and after). The Schedules page edits them. A feature that runs on a schedule stores a **ref**,
`schedule:relay:<id>` (`schedules::REF_PREFIX`, `ref_id`, `find`), in place of its own days and times, and evaluates it
with `schedules::is_open_local(...)` / `schedules::windows(...)` (or reads core's `core.schedule_windows` capability):

- the engine's start and stop (`engine_schedules`, a list of refs), a signage slot (`signage_slots.schedule_ref`), a
  board rotation row (`schedule`) and a crew call time (`crew_calltimes.schedule_ref`, N minutes before each window
  starting today) pick one. Each keeps its own runner and rules for what to do when the window starts.
- Plan times come from Planning Center via a `Host` capability (`schedules.plan_times`), coping with `None` while the
  module is off.
- A module that picks schedules reports where it uses them via `schedules.used.<module>` so the Schedules page can list
  uses and refuse to delete a schedule that is still referenced.

## Who a person is in another product

`users` is the one person record, and core's person directory (`person_links` table, #524, part of the shared-concepts
epic #521) says which person in a provider's system a user is (user, provider, provider's id, saved name, match source,
confirmation; one link per user and provider, one user per provider id), so it works whichever modules are on:

- A person is named by a ref: `person:relay:<user id>` or `person:pco:<Planning Center id>`. A module that stores a
  person stores a ref in a `*_ref` column; it does not add a free-text `pc_person` or `person_id` column.
- A provider module offers the people it knows through `Host::provide("directory.<provider>", ...)` (Planning Center
  provides `directory.pco`); callers cope with an empty list while it is off.
- Matching names to people stays in Crew (fuzzy and confident only); admin accept, dismiss and unlink actions update
  `person_links`. With Crew off, existing links keep answering for intercom, the rundown and parent paging.

### Teams and positions

Teams and positions (#525, step 4 of the epic) are named the same way: `team:pco:<id>` and
`position:pco:<team id>/<position id>` (`relay_core::caps::team_ref`, `position_ref`, `parse_item`, `team_of`). A module
that stores one keeps the ref in a `*_ref` column and the name it had when saved in the column beside it; it does not
add a free-text `team` or `position` column on its own.

- A provider module offers its teams via `Host::provide` (`directory.<provider>.teams`; Planning Center provides
  `directory.pco.teams` from its followed service types).
- Core caches them in `directory_items`, announces `relay_core::caps::DIRECTORY_CHANGED` when one was added, renamed or
  went missing, and preserves the cache when the list is empty so saved names still show with Planning Center off.
- `Directory::describe(ref, saved_name)` (`core.directory`, `relay_core::caps::DirectoryCap`) returns `Described` (the
  current name, whether the ref is missing from the provider, or whether a name never matched); always show those
  states, never ignore them.
- `Directory::match_name(kind, text)` finds the ref for a typed name (`relay_core::text::same_name`, only when exactly
  one matches). A module refreshes its own saved names after a rename when it hears `DIRECTORY_CHANGED`.
- Crew call times, checklists, leads and resources, and the rundown's mic mapping and channel assignments, are saved this
  way. A team ref is everyone on the team; a position ref is that position only. Crew's `crew_role` (the job a person
  fills, no longer called `role`) defaults to their usual Planning Center position, learned from the plans they are
  scheduled on, and an admin's own role replaces it.

## Shared transports: serial, Modbus and MQTT

A module that talks to a device over a serial line, Modbus or MQTT never opens a socket, a serial port or a broker
connection itself (#629). Core provides the transports in `native/relay-links/` (`relay-links` crate), and the operator
sets up the connection once on **System > Connections**.

| Module | What it gives a module |
|---|---|
| `relay_links::serial` | Serial over TCP or UDP (e.g. Waveshare RS232/485/422 to PoE ETH) or a local serial port, with bounded unread buffers (`BUFFER_MAX`), reconnect backoff, status reporting, and framing by terminator (CR, LF, NUL, CRLF). |
| `relay_links::modbus` | Modbus TCP or RTU over a serial port / serial-over-TCP link: coils, discrete inputs, holding and input registers; unit id, timeout, retries. |
| `relay_links::mqtt` | MQTT 3.1.1, QoS 0 and 1, wildcards, retained messages, last will, username/password, TLS (system trust or pasted cert), automatic reconnect and re-subscribe. |
| `relay-server` connections service | The operator's saved connections and Test. A module reads the saved serial ones through `Host::using("core.serial_connections")` (`relay_core::caps::SerialConnectionsCap`) and opens its own `serial::Link` (Furman does). |

- **Pass your own traffic class** (declared in `Module::traffic()`) so the connection's sockets leave through the port
  the operator routed your module to. Without it the connection uses `relay_links::DEFAULT_TRAFFIC` (`"connections"`),
  which the Network page routes like any other. TCP, UDP and TLS all open through `Host::net()`.
- **Do not keep a handle across an edit.** Editing or deleting a connection closes its handles; request a handle again
  when needed.
- **Errors carry a fixed, operator-safe sentence** (`relay_links::Error`). Never expose raw `io::Error` text on a route.
- An MQTT password is sealed at rest via `core.secrets` and never sent to a browser.
- **Permissions**: `connections.view` and `connections.manage`, both admin; `connections.manage` is barred from API tokens.

Why Modbus and MQTT are implemented in `relay-links` instead of external client crates: external clients open their own
sockets and would bypass Relay's per-class network routing (#345). Protocol parsers are covered by unit, property
(`native/relay-links/tests/properties.rs`), and fuzz tests (`native/relay-server/fuzz/fuzz_targets/{modbus,mqtt}.rs`).

## Devices found on the network

**Find devices** on the Discovery page finds what is on the network and offers to add it. The Network discovery module does
the looking and names no other module: each module says how to recognise its own devices, with the types in
`relay_core::finds`. A module that talks to a device declares both of these, in its own `src/finds.rs`:

- **`signs()`** gives one `Sign` for each kind of device.
  - Its **probes** are questions in the product's own protocol, with a pure function that reads the answer. An answer
    settles what the device is. `reads` gets bytes from anything on the network, so it must accept any input; the
    `finds` fuzz target of `relay-server` runs every module's.
  - Its **clues** (an open port, a maker, an announced service, words on its web page), each with how often it is right in
    percent, are for a device that did not answer. Clues add up, but never beyond 95.
  - Its **fields** are what only the operator knows, such as a password.
- **`adopt(settings, found)`** returns the request that the module's own page would send to add the device. It is pure, and
  the request runs through the module's own route as the operator who pressed Add, so its checks and audit entry apply.
  `settings` is what is saved without the module's text secrets. If the route takes the whole list, send the whole list,
  and give a sentence instead when it is full.

A probe only reads. It must change nothing on the device, make no sound and print nothing: ports 9100 to 9109
(`finds::NEVER`) are never opened, because a printer prints what it is sent there.

`relay_core::guess` weighs the answers and clues. `native/relay-server/tests/finds.rs` checks it against a list of
devices, and checks that adding one loses nothing already saved. Add a case for each new sign.

The search uses two capabilities core offers: `core.finds` (every module's signs, whether a module already has a device,
and its `adopt`) and `core.look` (this computer's networks, what is announced over mDNS and the address table).

## Reaching another module

One pattern for a module to give core or another module something, and for them to ask for it (#523, part of the
shared-concepts epic #521). Nothing imports a module: not core, and not another module.

```rust
// In the module that has the thing, in start(); stop() takes it back with host.withdraw_all(id):
host.provide("obs", "tag.action.obs", Arc::new(TagAction(switch)));

// Anywhere that wants it, at the moment it needs it (not when starting, so it does not matter which module came on
// first). None while the provider is off:
let Some(action) = host.using::<TagAction>("tag.action.obs") else { return off() };
```

A capability is an `Arc<T>` whose type lives in `relay-core` (`caps.rs`), so neither side names the other. A name is
`<area>` or `<area>.<what>`, lower case. Turning the owner off removes everything it provided (`withdraw_all`).
`host.using_all("screen_pages.")` returns every capability under a prefix, by the rest of the name.

Other names offered today include `crew.notify` (crew: `(message, user ids)` sends a notification that buzzes until
read; the audio mixers' watchdog uses it), `crew.position` (crew: who is in a team or position today, and a checklist a
module keeps for one; the RF monitor uses it), `plan.rundown_now` (Planning Center: the rundown with each mic's channel and
person), `stream.encoder.<id>` (OBS: the event each computer is set to stream to; YouTube compares it with the expected one)
and `gear.<id>` / `routes.<id>` (below).

To hear about something instead of asking for it, `host.listen(owner, topic, fn)`; the provider calls
`host.announce(topic, arg)`. Planning Center announces `plan.changed` when the
followed plans change (the crew's people matching and the ProPresenter link listen); neither depends on it.
Talkback announces `talkback.hit` when a shared keyword alert is heard (a JSON argument, listed on `TALKBACK_HIT`;
Alert events listens). It is private crew talk, so a listener has its own switch and sends it nowhere public.

A **cue** is something heard that the rest of Relay can react to without knowing who heard it: offer
`cues.<module id>` (`Cues`) with `{"id", "name"}` for each, and announce `cue.heard` (`CUE_HEARD`). A consumer lets the
operator pick an id. Talkback offers its shared keyword alerts; boards, schedules and the rundown react.

A provider offers only what an asker needs. Each name, who provides it and its type are documented on the name's
constant in `relay-core` (most in `caps.rs`; also `gear.rs`, `routes.rs`, `remote.rs`, `screens.rs`, `lanes.rs`,
`ndi.rs`), which is the list to read. For gear: `gear.<module id>` is the module's feed (`GearFeed`) and
`gear.rename.<module id>` (`GearRename`) sends a Network page rename to the gear itself (Audio Mixers desks and
Videohub labels); a module without it is "Rename in Relay only".

**The gear feed.** A `GearFeed` answers `{"devices", "ports", "channels"}`, read every few seconds. A `channels` group
holds one device's channels: `within` is the prefix of their keys, so channels of that prefix it no longer lists are
marked missing and no other device's are touched. A device that is not answering sends no group. A group's `key` is the
gear the channels are on; core makes that gear if no `ports` group did, from the group's `name`, `kind`, `model` and
`device` (the network address, only when the address is that one box's).

**Copes with it being off.** `using()` is None while a module is off, and a module that works with another (it names it
in `uses`) says what it does then: shows nothing, refuses with a sentence, or waits. Do not keep what `using()` returned
in a variable that lives past the call, since the provider can be switched off in between.

**When two modules are one feature** (the remote intercom and the intercom), they still do not depend on each other:
the shared seam is a capability in `relay-core` (`remote.rs`).

## Commands: what can be done to Relay

`relay_core::commands` is the one list of actions Relay can take (#324). Automation rules run from it, Command Center
(#494) is built on it, and an AI layer reads it instead of reaching into code. A module that can *do* something offers
it in `start()`, in its `src/commands.rs`:

```rust
commands::offer(host, "obs", "obs.stream", Command::post(
    "Start or stop the stream", "Start or stop OBS streaming.", "obs.control", Risk::Confirm, "/api/obs/stream",
).arg(Arg::boolean("on", "Whether to stream")));
```

`withdraw_all(owner)` removes them, so a switched-off module's commands vanish. Each command has an id
(`<module>.<verb>`), a label, a one-sentence description written for a model, typed arguments, a permission from
`relay-auth` and a risk:

| Risk | Meaning |
| --- | --- |
| `Safe` | Reads, or is easily undone without the room noticing. |
| `Confirm` | The room, a stream or a recording sees or hears it: ask a person first. |
| `Blocked` | Never run from here: accounts, keys, config import, anything that sends credentials or cannot be undone. |

- **Point it at the route you have** (`Command::post` / `put` / `delete`): the route keeps its permission check,
  validation and audit entry. `{name}` in the path takes that argument; `.with(..)` fixes a value; the rest go in the
  body. The permission on the command must be the route's own.
- **`Command::call`** is for something with no route; it gets one text argument.
- `.when(..)` says whether it can run now; `Arg::choices(..)` lists the values to offer (`commands::saved` reads them
  from settings).
- Settings screens (adding and removing devices, keys, tests and scans) are not commands.

`commands::run` checks the permission, the arguments and the risk, then runs it; `GET /api/admin/commands` lists what
is offered now and which the caller may run. `tests/test_commands.py` checks that every command is described, has a
permission and a risk, and that its route refuses the roles the list says it refuses; add a new module's command there.

### Every command is a Command Center tool

Command Center (`native/modules/mcp`, #494) serves this list, to its chat and to MCP clients, at `/api/mcp`. **Adding a
tool is adding a command**: nothing in the `mcp` module changes. The command `lighting.blackout` is served as the tool
`lighting-blackout` with its label, description, typed arguments, permission and risk; a `Blocked` one is never served,
and a switched-off module's tools are gone.

A tool says how things stand after it runs, so give it something to read:

```rust
// A read: a GET command. Its answer is what the tool returns.
on("lighting.status", Command::get("Lighting status", "Each console and its cue lists.", "lighting.view", "/api/admin/lighting"));
// A change: read the state back from a route…
on("lighting.press", Command::post(…).reads("/api/admin/lighting"));
```

or have the route answer `{"ok": true, "state": …}` with exactly what it left behind (as OBS's source and volume routes
do). Write the description for a model that has never seen the gear: what it does, and what the room sees. Do not offer
a read of words spoken or typed by the audience (captions text, talkback): they must never reach the model. If a
command's route also answers with such words, name those fields with `.heard(&["lines"])`: they are removed, at any
depth, from everything the command hands back.

The tests that fail when this is skipped: `tests/test_commands.py` (description, risk, permission, argument types) and
`tests/test_mcp.py` (the served tools).

## Rules

1. **Dependencies go one way, and never sideways.** A module crate may depend on `relay-core`, `relay-bus` and
   `relay-ndi`. Core never names a module: it reaches modules only through the registry and what modules provide by
   name. If core needs to call into a module, the module provides a capability (`provide` in `start()`), or it is a
   method on `Module` that the registry calls for every module that is on. No module depends on another.
2. **A module that works with another names it in `uses`** and copes with it being off (`using()` gives None).
3. **Its routes are under its `route_prefixes`.** Core templates and scripts never name them; the way in
   is the module's own admin pages.
4. **Settings stay under its own config key**, cleaned by `clean()`, with secrets stripped by `public()`.
5. **No background work outside `start()`**, and `stop()` undoes all of it, so switching off at run time
   leaves nothing running.
6. **Modules ship inside Relay itself** (the desktop app, or the checkout a headless service runs). Their code is
   never downloaded at run time; a module updates when Relay does. Bump the module's `version` when it changes.
   A module may fetch a third-party program it supervises (intercom's `livekit-server`) once, on first switch-on,
   pinned to one release and checked against a SHA-256 in the module's source before it is unpacked; after that
   it runs with no internet.
7. **Tests**: in the crate's `tests/`, against a fake of the other product. A module opens connections only through
   `Host::net()`.

## What the test checks

`tests/test_rust_modules.py` fails when:

- a crate in `native/modules/` is not `relay-module-<id>` in a folder `<id>`;
- any crate except `relay-server` depends on a module crate;
- a module depends on anything in the workspace except `relay-core`, `relay-bus` and `relay-ndi`;
- the server's dependencies on module crates and `relay-server/src/modules.rs` disagree;
- core's sources name a module crate, or a core template or script names a module's route;
- a module opens a socket itself instead of through `Host::net()` (a line that is right is marked
  `// allow-socket: <reason>`).

The registry's behaviour (routes 404 while off, permissions, what a module adds only while on) is tested in `native/`.

## Renaming a module

A module that changes its id sets `Manifest.renamed_from` to the old one (`renamed_from="atem"` on `blackmagic`, #432). When
config loads, the registry moves what was saved under the old id to the new one, once: the module's settings key, its
on/off switch, and any network route or policy for its traffic classes (`atem` and `atem.x` become `blackmagic` and
`blackmagic.x`). Nothing under the new id is overwritten. The module also renames its permissions (`atem.view` is
`blackmagic.view`) and its routes; roles come from each permission's `min_role`, so no stored grant has to move, but an API
token or script that called the old routes needs the new address.

## Upgrades

A module with no switch saved yet starts **on** if its integration was already set up (`configured()`),
and **off** otherwise. The switch is written to config.json at startup, so setting the integration up later
never turns the module on by itself.
