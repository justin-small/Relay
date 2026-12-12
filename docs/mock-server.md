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
| `--no-mixers` | Leave out the desks. Their ports are the makers' own (51325, 49280, 10023, 2223) because the settings have no port field. |
| `--osm <port>` | Where Relay listens for Open Sound Meter (default 9999). |

## What is covered

OBS, ProPresenter, REAPER, Blackmagic (ATEM, HyperDeck, Videohub), UniFi, Dante, audio mixers (Allen & Heath, Yamaha, X32,
WING), lighting (TheLightingController, QLC+, Lightkey, Vista), wireless mics (Shure), Tally Arbiter, ProdMesh RTA, Open Sound
Meter, Alert events out (a webhook receiver), Planning Center, YouTube and cameras (RTSP video, ONVIF PTZ, VISCA over IP).
The cameras module's other inputs (RTMP, SRT, RTP, MPEG-TS, WebRTC) and NDI PTZ have fakes only in its tests
(`native/modules/cameras/tests/`).

Not covered, because they are not a device Relay speaks a protocol to or need the real thing: NDI, Talkback and the RF dongle
(video and audio hardware), Intercom (it runs LiveKit itself), Remote access and Intercom remote (Cloudflare), and Crew's push
notifications. Wireless mics other than Shure have no fake.

## What a fake is and is not

A fake says what we believe the device says. Passing against it shows Relay agrees with that belief, not with the device: check
on real gear before relying on a change to a protocol. Planning Center's and YouTube's stand-ins answer only the reading calls a
service needs; they do not keep what Relay writes.

Known gaps:

- Changing a Videohub route from Relay is refused with "No module that is on can apply this": core lists the router's ports as
  channels but nothing offers to apply them. Labels, locks and reading the routing work. This is Relay's behaviour with the
  fake, not a limit of the fake.
- The ATEM, desk and WING cards show what Relay sent, not a changed value, because those fakes keep no program or fader state.
- Lightkey, Vista and Open Sound Meter have no offline button (they only receive or send UDP), and REAPER's feedback goes
  straight to Relay, so taking it offline does not stop that.
- The Alert events out webhook is typed against an alert button, so the end-to-end test does not exercise it.

## Adding one

The fakes for OBS, ProPresenter, REAPER, Blackmagic, UniFi, Dante and the desks are the ones the modules' tests drive
(`native/modules/<id>/tests/fake*`), included by path, so a protocol is written once. The rest are in
`native/relay-server/examples/relay-mock/others.rs`. A new one is a function returning `Device`s, added to `start` in `main.rs`;
`tests/test_mock_devices_live.py` starts the mock with a real Relay and should gain a check that the module reads it.
