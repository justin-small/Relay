# Running without hardware

`relay-mock` stands in for the gear and services Relay talks to, on this computer. It is a development tool: it is an example
target of `relay-server`, so no build of Relay contains it.

```bash
cd native
cargo run -p relay-server --example relay-mock
```

It prints what to enter for each module and serves a control page at <http://127.0.0.1:47000/>. The page shows what each fake
holds, changes it (switch an OBS scene, drain a mic battery, go live on YouTube) and takes a device offline and back.

Then start Relay as usual, switch on the modules you want, and enter what the mock lists. Planning Center, YouTube and Dante
cannot be pointed anywhere in their settings, so a **debug** build reads these variables (the mock prints them ready to paste):

```bash
RELAY_FAKE_PLANNING_CENTER=http://127.0.0.1:47050 RELAY_FAKE_GOOGLE=http://127.0.0.1:47051 RELAY_FAKE_DANTE_MDNS=127.0.0.1:47060 cargo run -p relay-server
```

A release build does not contain that code, and a debug build accepts only an address on this computer, so credentials cannot
be sent elsewhere by it.

## Options

| Option | |
| --- | --- |
| `--base <port>` | The first of the ports (default 47000). `0` takes any free ones. |
| `--sq` | The Allen & Heath desk is an SQ rather than an Avantis. |
| `--no-mixers` | Leave out the desks. Their ports are the makers' own (51325, 49280, 10023, 2223, and 2222 for the WING's meters), so none has to be typed. When 51325 or 49280 cannot be used (Windows can reserve them for its virtual networks), that desk takes another port: enter the one the mock shows. |
| `--osm <port>` | Where Relay listens for Open Sound Meter (default 9999). |
| `--church` | Hold a whole made-up service (plan, team, slides, scenes) in place of the one-song one, as the visual tests do ([visual-testing.md](visual-testing.md)). |

## What is covered

OBS, ProPresenter, REAPER, Blackmagic (ATEM, HyperDeck, Videohub), UniFi, Dante, audio mixers (Allen & Heath, Yamaha, X32,
WING), lighting (TheLightingController, QLC+, Lightkey, Vista), wireless mics (Shure), Tally Arbiter, ProdMesh RTA, Open Sound
Meter, Alert events out (a webhook receiver), Planning Center, YouTube, cameras (RTSP video, ONVIF PTZ, VISCA over IP), UPS
monitoring (an SNMP UPS) and Network discovery (an SNMP switch).

The UPS answers the standard UPS-MIB on the port the mock lists, with the community `public`; APC's own variables are not
faked. Its power source, charge and "battery low" are set on the control page. The switch has two ports in its MAC address
table and hears one LLDP neighbour, `mock-camera`, which does not answer itself. Search `127.0.0.1` to find it. Discovery
asks port 161 only, so the mock tries to take that port on this computer: macOS and Linux usually refuse it to an ordinary
user, and then the mock says so and discovery cannot find the switch.
The cameras module's other inputs (RTMP, SRT, RTP, MPEG-TS, WebRTC) and NDI PTZ have fakes only in its tests
(`native/modules/cameras/tests/`).

Not covered, because they are not a device Relay speaks a protocol to or need the real thing: NDI, Talkback and the RF dongle
(video and audio hardware), Intercom (it runs LiveKit itself), Remote access and Intercom remote (Cloudflare), and Crew's push
notifications. Wireless mics other than Shure have no fake.

## What a fake is and is not

A fake says what we believe the device says. Passing against it shows Relay agrees with that belief, not with the device: check
on real gear before relying on a change to a protocol. Planning Center's and YouTube's stand-ins answer only the reading calls a
service needs; they do not keep what Relay writes.

For parent paging the Planning Center fake holds Check-Ins events, rooms and check-ins (made-up names). The control page adds
events and rooms, checks someone in or out and removes them; every request and change is printed, and writes over HTTP are
answered 403. Parent paging reads a room's list at most every 20 seconds, so a change takes that long to show. In Relay, set
Parent paging's message to `MSG1` and its token to `room`: the ProPresenter fake lists what it was told under `messages`.

What Relay changes, the fakes hold: the ATEM's program and preview, and the desks' mutes and faders. An Avantis cannot be
asked for either (its protocol only answers names and colours), so only the control page shows what it was told. The ATEM fake
keeps one mix effect; keyers, macros and fade to black are listed as heard but change nothing.

## Testing against real gear

**Test against my gear**, on the Audio mixers page (under each desk) and the Wireless mics page (under Receivers), checks one
device step by step on a connection of its own: connect, model, names, mutes and faders, meters, scene, and whether a change
made on the device is heard. A desk's test mutes a channel only when one is picked and confirmed, and puts it back. **Download
report** saves the results, with the protocol trace when asked for; names, host names and addresses are left out of it, so it
can be attached to an issue. It runs against relay-mock too. A desk that accepts only one control connection fails at
*Connect* while Relay holds the other: not yet tried on real hardware.

## Emulators other people wrote

A fake of ours repeats what we believe. `tools/emulators.py` fetches emulators written by others, each pinned to a commit,
into the ignored folder `.emulators/`, and starts one:

```bash
python3 tools/emulators.py list
python3 tools/emulators.py start x32
```

Read an emulator before starting it: it is other people's code, and it runs as you. `fetch` only downloads. None runs in
CI: they are other people's code, and some do not behave as their device does. For each, enter in Relay
what `list` says, try the reading and control actions, file a bug for every difference, and fix our fake if it was wrong.
WING, Allen & Heath, Yamaha, Shure, UniFi, Planning Center, YouTube, ProPresenter, TheLightingController, Lightkey, Vista
and Open Sound Meter have no such emulator: check those on real gear.

Tried against Relay on 21 December 2026, on a Mac:

| Emulator | Result |
| --- | --- |
| `x32` | Names, mutes, faders, meters, scene, mute and level writes, and "Test against my gear" work. |
| `bmd` | ATEM program and Videohub routing work. |
| `videohub` | Routing works. Its `config.json` ports need a privileged user, so the tool names others. |
| `hyperdeck` | Record and transport state work once our launcher gives the library one command at a time. The library otherwise waits for a blank line that a HyperDeck does not need. |
| `vircam` | ONVIF adding, preset store, recall and import work. Video fails: it sends an RTP sequence number twice and its H.264 does not decode cleanly in ffmpeg. It also listens on every interface. |
| `tabula` | Names, mutes, faders, meters, mute and level writes, and "Test against my gear" work. No current scene is reported. |
| `mediamtx` | RTSP video works. |
| `onvif` | ONVIF adding and video work once Relay takes the media service's address rather than the first one listed. It has no PTZ. |
| `inferno` | Not run: Linux only. |

On a Mac, `sandbox-exec` can keep one away from your files and the internet while it runs. It cannot keep other computers
on your network from one that listens on every interface (`vircam`, `onvif`): run those on a network you trust.

## Adding one

The fakes for OBS, ProPresenter, REAPER, Blackmagic, UniFi, Dante and the desks are the ones the modules' tests drive
(`native/modules/<id>/tests/fake*`), included by path, so a protocol is written once. The rest are in
`native/relay-server/examples/relay-mock/others.rs`. A new one is a function returning `Device`s, added to `start` in `main.rs`;
`tests/test_mock_devices_live.py` starts the mock with a real Relay and should gain a check that the module reads it.
