# Relay Helper

A small program that runs on a show computer (Mac or Windows) and does things Relay cannot do from another machine.
It is generic: it holds one connection to Relay and runs **capabilities**. The first is ProPresenter; later ones (a
camera, a lighting desk's local app, a file drop) are added as new capabilities without a new connection or install.

Source: `native/relay-helper/` (Rust, one binary, no runtime to install). Tests: `cargo test -p relay-helper` in `native/`, the Cargo workspace (a fake Relay and a
fake ProPresenter run on the same machine). CI runs them on Linux, macOS and Windows.

## Why it exists

ProPresenter 22 keeps its library in a database that only the program writes: a song gets in by opening the file with
ProPresenter, and its network API listens on its own computer. When Relay runs on another machine neither is
reachable. The helper sits next to ProPresenter, dials out to Relay (so no firewall or port-forward is needed) and
does both on Relay's behalf.

## Using it

```bash
relay-helper pair ws://192.168.1.20:8080 ABC-123 "FOH Mac"   # once; the code comes from Relay's admin page
relay-helper port 50402                                      # ProPresenter's Network port, from its settings
relay-helper run                                             # leave running; it reconnects by itself
```

### Installing it

Each release carries an installer for the show computer, linked from Relay's Helpers page: `Relay-Helper-windows-x64.exe`,
`Relay-Helper-macos-arm64.pkg` (Apple silicon) and `Relay-Helper-macos-x64.pkg` (Intel). Each puts the program in place
and runs `relay-helper install`, so the helper starts now and at every login. Until it is paired it waits; running
`relay-helper pair` (the Helpers page prints the whole command) is the one step left. The installers are unsigned until
a signing certificate exists, so the computer warns once.

| Command | Does |
| --- | --- |
| `relay-helper install` | macOS: a launchd agent (`~/Library/LaunchAgents/org.relay.helper.plist`, restarted if it exits, log in `~/Library/Logs/Relay Helper.log`). Windows: a value in the user's `Run` key. Then starts the helper |
| `relay-helper uninstall` | Removes that, and stops the running helper |

It runs as the signed-in user on purpose: ProPresenter's window lives in that session, so a Windows service (which runs
apart from the desktop) could not open a `.pro` file. Release binaries are built by the `helper` job in
`.github/workflows/release.yml`; the Windows installer is `native/relay-helper/packaging/windows/relay-helper.nsi`, the
macOS one a `pkgbuild` package whose `packaging/macos/postinstall` registers the launch agent for the signed-in user.

### A Relay with its own certificate

Relay serves its operator panel over HTTPS with a self-signed certificate, so no public authority vouches
for it. Pair with `wss://` and the certificate's SHA-256 fingerprint, which the Helpers page prints in the command:

```bash
relay-helper pair wss://192.168.1.20 ABC-123 "FOH Mac" --pin 3F:9A:...
```

The pin is saved in the settings (`tls_pin`); from then on the helper accepts that certificate and no other, before it
sends anything, even if the name differs. Pairing again without `--pin` clears it. Once connected, Relay tells the helper the
SHA-256 of its public key, which the helper saves (`tls_key`) and trusts from then on. A new certificate, and a spare
Relay's (`docs/spare-server.md`), keep that key, so they need no new pairing. A helper that has not connected since it learned
to do this must be paired again when the certificate changes.
With no pin, `wss://` uses the public root certificates, which suits a Relay behind a proxy with a real certificate.

### A Relay with a spare

A Relay that has a spare tells its helpers where else it may answer. A helper paired with `wss://` and a pin keeps up to eight of
those addresses in its settings (`others`). When the address it was paired with does not answer within 5 seconds, it tries the
others all at once and takes the first that shows the pinned certificate or key; the token is sent only after that check. The
address it was paired with is always tried first. Pairing again clears the list. Any other helper ignores the addresses, because
nothing would vouch for who answers there: pair it with the shared address instead.

### Sleep and flaky networks

The helper pings Relay every 20 seconds and drops the connection when nothing at all has arrived for 50, then dials
again (1 s, doubling to 30 s). A laptop that sleeps or loses Wi-Fi comes back without anyone touching it.

A running helper reads its settings again when the file changes, so pairing again, `port` and `reaper` need no restart.
Only one helper runs per settings file: a second `run` says so and leaves. A helper started at login that Relay refuses
waits to be paired again (one run by hand stops).

Settings are one JSON file (`~/Library/Application Support/Relay Helper/helper.json`, or `%APPDATA%\Relay Helper\` on
Windows, mode 0600 where the OS has modes). `RELAY_HELPER_CONFIG` points elsewhere.

## The connection

The helper opens `ws(s)://<relay>/ws/helper` and sends JSON text frames (at most 24 MB each).

| Helper to Relay | Meaning |
| --- | --- |
| `pair {code, name, os, version}` | First frame of a new helper: trade the one-use code for a token |
| `hello {helper_id, name, os, version, capabilities, token}` | First frame of a paired helper; `capabilities` is `[{id, version, ops, label}]`. The token is in the frame, never in the address |
| `result {id, ok, data?, error?}` | Answer to a `call`; `error` is a sentence the operator may see |
| `pong`, `event {cap, name, data}` | Heartbeat, and things a capability noticed |

| Relay to helper | Meaning |
| --- | --- |
| `paired {helper_id, token}` | Keep the token |
| `welcome {relay_version, key_pin?}` | Hello accepted. `key_pin` is the SHA-256 of the operator panel's public key, in hex |
| `addresses {addresses}` | Where else this Relay may answer, as `IP:port`. Sent after `welcome` when there is a spare, and again when the list changes. An older helper ignores it |
| `call {id, cap, op, args}` | Run an operation; answer with the same `id` |
| `ping` | Heartbeat |
| `refused {reason}` | Bad token or removed helper: the helper stops until paired again |

The helper reconnects after 1 s, doubling to 30 s. Calls run concurrently.

## Capabilities

### `propresenter` (version 3)

Relay uses it for songs, and, when a ProPresenter computer's **Reach it** setting names a helper, for everything else
the ProPresenter module does: each request goes through `api` and the live status stream through `listen` and `next`, so
Relay needs no address for that computer. The module's view-only mode and its refusal of acting GETs apply before the
helper is asked.

| Operation | Arguments | Result |
| --- | --- | --- |
| `status` | none | `{api_configured, api_reachable, version?}`: shown under the computer on ProPresenter's settings page |
| `open_files` | `{files: [{name, data_b64}]}` | `{opened: n}`: writes each `.pro` to a scratch folder and opens it with ProPresenter, which imports it (macOS `open -a ProPresenter`, Windows `start`) |
| `ccli_log` | none | `{entries: [{title, ccli, at}]}`, newest first, at most 5000: ProPresenter's own CCLI log, read and never changed (macOS `~/Library/Application Support/RenewedVision/ProPresenter/CCLIData.json`; Windows `%LOCALAPPDATA%\RenewedVision\ProPresenter\Logs\CCLIData.txt`, so far only seen empty, so read as the macOS format) |
| `quit` | none | `{closed: true}`: Windows only. Closes ProPresenter and clicks **OK** on its quit popup with the real mouse (`src/quit_propresenter.ps1`); Relay's Songs page asks first |
| `api` | `{method, path, body?}` | `{status, content_type, body_b64}`: a call to ProPresenter's own API on this computer. The answer (at most 8 MB) is carried as bytes, since it may be a picture |
| `listen` | `{paths}` | `{status, stream?}`: opens ProPresenter's status stream. One per computer; opening another closes it |
| `next` | `{stream}` | `{data_b64, ended}`: what the stream has said since the last `next`, waiting up to 5 s. A stream nobody asks about is closed |

Limits that keep the helper from becoming a way into the computer: `open_files` takes plain `.pro` names only (no
folders, no hidden names) of at most 16 MB, 200 at a time; `api` takes GET, POST, PUT or DELETE on a plain `/v1/...`
path of the configured host and port only, and `GET /version`. Files are deleted ten minutes after they are opened.

ProPresenter for Windows asks which library an import goes to, and may follow with an import warning. After opening
files the helper presses **OK** on those two windows only (`src/answer_import.ps1`, UI Automation), keeping the library
ProPresenter offers. It watches for up to 90 seconds for the first window, stops 20 seconds after the last one, and
matches the English window titles.

### `reaper` (version 1)

Offered once a project folder is chosen on the computer that runs REAPER (a running helper picks it up by itself):

```
relay-helper reaper --projects "D:\Services" --template "D:\Services\Template.RPP"
```

| Operation | Arguments | Result |
| --- | --- | --- |
| `create` | `{name, replace?}` | `{created, exists}`: makes `<folder>/<name>/<name>.RPP` from the template, or an empty project. An existing one is left alone unless `replace`, which renames the old file beside the new one |
| `list` | none | `{projects: [name]}`: the names that have a project |
| `open` | `{name}` | `{opened: true}`: opens it in REAPER (`--program` if it is not installed in the usual place) |

Relay sends a name only, never a path: a name with a separator, a leading dot or a reserved Windows word is refused, as
is a project folder that is a link out of the chosen one. The template and program are set on this computer only.

### `ableton` (version 1)

Offered once the computer is told it runs Live (a running helper picks it up by itself):

```
relay-helper ableton --sets "~/Music/Sets" [--program "/Applications/Ableton Live 12 Suite.app"] [--port 39200]
relay-helper ableton --off
```

Live has no network API. It loads Python control scripts into its own process, and Relay's script
(the `RelaySpike` folder in
[`Relay-Ableton-Script.zip`](https://github.com/justin-small/Relay/releases/latest/download/Relay-Ableton-Script.zip);
unzip it, copy the folder to Live's *User Library > Remote Scripts* and choose it once under Settings, Tempo & MIDI,
Control Surface; Live reads the list at launch) listens on this computer's loopback only (`127.0.0.1:39200`,
newline-delimited JSON). The helper is the only thing that speaks to it. What Live exposes: `docs/ableton-spike.md`.

| Operation | Arguments | Result |
| --- | --- | --- |
| `status` | none | `{running, bridge, live?, set?, sets_folder}`: whether Live is open, whether its script answers, the Live version and Set name (never a path) |
| `launch` | none | `{opened: true}`: starts Live (macOS `open -a`, Windows the newest `Ableton Live*.exe`) |
| `open` | `{name}` | `{opened: true}`: opens a Set from the chosen folder by its name under it, like `Sunday Project/Sunday.als`; Live asks on its own screen about unsaved work |
| `quit` | none | `{closed, running}`: asks Live to quit the way its menu does, never forcing it, and answers once it has closed (up to 15 seconds); if it is still open, says Live is asking about saving |
| `list` | none | `{sets: [name]}`: the `.als` files under the folder, three folders deep, skipping `Backup` and links |
| `bridge` | `{op, args}` | what Live's script answered, for `op` in `ping`, `info`, `song`, `tracks`, `scenes`, `cues`, `snapshot`, `play`, `stop`, `stop_all`, `set_tempo`, `fire_scene`, `set_mixer`, `add_cue`, `jump_to_cue`, `show_message` |

The helper rebuilds each `bridge` call's arguments from known keys of the right kind and range (tempo 20 to 999, mixer
volume 0 to 1, a marker name of at most 60 characters with no control characters), so only those reach Live. A Set is
named, never pathed: a name with a separator, a leading dot or a link out of the folder is refused. The script's own
checks come back as a sentence (`Live: no such scene.`); anything else it raises is only "Live could not do that.".

### `music` (version 1)

Spotify and Apple Music, on a Mac only, once the computer is told it plays the music (a running helper picks it up):

```
relay-helper music on
relay-helper music off
```

The helper drives the two apps with fixed AppleScript (no account, web API or keys). The first time, macOS asks on that
computer whether the helper may control each app (System Settings, Privacy & Security, Automation).

| Operation | Arguments | Result |
| --- | --- | --- |
| `status` | none | `{players: [{player, state, volume, track, artist, album, error?}]}`; `state` is `playing`, `paused`, `stopped`, `closed` or `unavailable`. Never opens an app |
| `play` | `{player}` | `{done}`: starts or resumes, opening the app if needed. `player` is `spotify` or `music` |
| `pause`, `next`, `previous` | `{player}` | `{done}`: `false` when the app is closed |
| `volume` | `{player, level}` | `{done}`: the app's own volume, 0 to 100 (Spotify may read back one lower) |
| `playlists` | none | `{playlists: [name]}`: Apple Music's own playlists (opens Music) |
| `open` | `{player, playlist}` | `{done}`: an Apple Music playlist by name, or a Spotify link or URI of a playlist, album, track or artist |

On a touch panel, **Spotify** and **Apple Music** are pages of the Buttons view while the module is on: the song playing
(lit while it plays), Play or Pause, Previous, Next and the volume in steps of 10. As for any page of buttons, the
panel shows one once an operator sets it to, and presses only while that panel is allowed to.

### Adding a capability

Any module may use a helper (ProPresenter and REAPER do): it asks the hub for a capability (`call`), or lists the helpers
that offer it and asks one by id (`list`, `call_on`) when the operator has tied a computer to it. Implement `Capability` (`id`, `version`, `label`, `ops`, `call`) in `native/relay-helper/src/` and register it in
`client::registry_for`. Keep each operation's arguments validated in the capability, and its errors fixed sentences.

## Relay's side

A core hub (`native/relay-server/src/helperhub.rs`) makes pairing codes, accepts `/ws/helper`, and lets
modules call a helper by capability. Modules never import the helper; they ask the hub.
