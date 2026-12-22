# Ableton Live spike: what Relay can send and receive

Status: the spike is done and a first version is built: the `ableton` helper capability (`docs/helper.md`), the
`ableton` module (`native/modules/ableton`, page `app/modules/ableton`) and the control script
(`tools/ableton-spike/RelaySpike`). Checked on a Mac running Live 12.4.16 Suite (macOS arm64) with Max for Live present.
Not yet done: Windows, pushing changes instead of asking every few seconds (Live can notify on any property), a
release-ready script name and installer step, and the `Relay Helper` installers copying the script into place.

## Answer

**Full control cannot be done remotely, so it goes in the helper.** Live has no network API of its own. Everything that
reaches inside a Set (tracks, clips, devices, meters, change notifications) goes through a *MIDI Remote Script*: Python
that Live loads inside its own process and that opens a socket. That socket is local to the show computer, so Relay
needs something beside Live to reach it. Relay already has that: the helper (`docs/helper.md`), which holds a
connection out to Relay and already does the same job for ProPresenter (`api`, `listen`, `next`) and REAPER.

Plan: a `relay-module-ableton` crate in `native/modules/ableton/` (pages in `app/modules/ableton/`) plus an `ableton`
capability in `native/relay-helper/`, modelled on `reaper`. Relay sends `call {cap:"ableton", op, args}`; the helper
talks to Live's bridge on loopback, and launches, opens and quits Live itself.

## What can be reached, by route

| Route | Where it runs | Gives | Limits |
| --- | --- | --- | --- |
| **Remote Script** (Python, `Live` API) | Inside Live | Nearly the whole Live Object Model: read, write and subscribe | Needs a one-time enable in Preferences > Link/Tempo/MIDI. The API is unofficial and unsupported by Ableton; it can shift between Live versions. Runs on Live's main thread, so slow handlers stall Live |
| **Helper process control** | Helper on the show computer | Start Live, open a `.als` Set, quit, detect running, version, CPU | macOS: `open -a`, Apple Events quit. Live has no AppleScript dictionary (`sdef` fails, error -192), so no scripting of Live beyond open and quit. Windows: process start and `taskkill` |
| **.als files** (gzip XML) | Helper reads disk | Set contents with Live closed: tempo, tracks, scenes, clips, locators, devices | Parsed one here (`Demo Project.als`: 3 MIDI tracks, 40 scenes, 58 clips, tempo 120). Writing is possible but unsupported and risky; an edited file can fail to open |
| **MIDI** (virtual port, IAC or loopMIDI, or network MIDI) | Live's MIDI inputs | Notes and CC mapped to any control (MIDI Map mode); Live 12 *Instant Mappings* (`UserConfiguration.txt`) maps pads, encoders, transport, bank buttons without code | Mapping is set up once by hand in Live. Live does not take MMC |
| **MIDI out and sync** | Live's outputs | MIDI clock, MTC, notes and CC from tracks to Relay or gear | One way |
| **Ableton Link** (UDP on the LAN) | Link SDK (C++), MIT/GPL dual | Tempo, beat and phase, and start/stop, shared between Live and Relay across the network | Only those. Link is off in this Live (`Link: Disabled` in `Log.txt`) and must be switched on in Live |
| **Audio** | Live's audio device | Live's output as audio into Relay's NDI, Dante or audio modules | Not a control path; it is just audio |
| **Max for Live device** (Max, UDP/TCP, `node.script`) | A separate Max process | Same LOM, plus audio-rate analysis on a track (meters, spectrum, loudness), and Live 12.4 additions | Needs a device placed in the Set, which is not suitable as the only route. Max.app is bundled in `App-Resources/Max` |

## Remote Script surface (the useful part)

All of this comes from reading the open projects below; nothing here was run against Live yet.

**Application and Song**
- Read and set: tempo, time signature, is_playing, loop (start, length), metronome, punch in/out, record mode,
  arrangement overdub, session record, back_to_arranger, swing and groove amount, clip trigger quantization, MIDI
  recording quantization, scale and root note, current_song_time, Link enable and start/stop sync, tempo follower.
- Methods: start, stop, continue, stop all clips, jump by, jump to next/prev cue, tap tempo, undo, redo, capture MIDI,
  create/duplicate/delete audio, MIDI and return tracks and scenes, add or delete cue points.
- Read: song length, file path, name, cue points, `can_undo`, `can_redo`, counting-in state.

**Tracks (including returns and master)**
- Read and set: name, colour, mute, solo, arm, volume, pan, sends, fold, monitoring state, input and output routing
  (type and channel, with the available lists).
- Read: output meter level (left, right, combined), playing and fired slot index, has audio/MIDI in/out, device list.

**Clips and clip slots**
- Fire, stop, create, delete, duplicate. Read and set: name, colour, gain, loop start/end, start and end markers,
  warping and warp mode, pitch, launch mode and quantization, muted, legato, velocity amount.
- Notes: read, add, remove (edit a MIDI clip's content). Read: length, file path, is playing/recording,
  **playing position** (subscribable).
- Arrangement clips per track: names, lengths, start times.

**Scenes**: fire, fire selected, name, colour, tempo and time signature overrides.

**Devices and parameters**: list devices and parameters with name, value, min, max, quantized flag and display string;
set any parameter; racks, chains, drum pads, looper device, plugin device; **map a MIDI CC to a parameter**.

**Browser**: walk categories and items, load an instrument or effect onto a track (`ableton-mcp`).

**View**: read and set the selected track, scene, clip and device; switch Session/Arrangement.

**Listeners (Live pushes changes, no polling)**: `is_playing`, `tempo`, beat, selected track and scene, any track or
clip property, device parameter changes, clip playing position. `ableton-js` exposes listeners for every property.

**What the script cannot do**: audio-rate data (use Max for Live or take the audio), anything in the menus or dialogs
(save, export, preferences), loading a Set (use the helper's `open`), or quitting Live.

## Existing projects (starting points)

| Project | Stars | Transport | Notes |
| --- | --- | --- | --- |
| [leolabs/ableton-js](https://github.com/leolabs/ableton-js) | 538 | **WebSocket**, `127.0.0.1:39031`, optional HMAC password | MIT. Broadest coverage: a namespace file for Song, Track, Clip, ClipSlot, Scene, Device, DeviceParameter, Rack, Chain, DrumPad, Browser, Application, ApplicationView, Groove, TakeLane, TuningSystem, Envelope. Listeners on every property. Sends small frames on Live's thread, with a 3 s socket timeout so a stalled client cannot freeze Live. Best base for a Rust client |
| [ideoforms/AbletonOSC](https://github.com/ideoforms/AbletonOSC) | 868 | **OSC/UDP**, listens on 11000, replies on 11001 | MIT, beta. About 190 documented addresses mirroring the LOM (`/live/song/set/tempo`), with `start_listen` for tempo, beat, selected track and scene, clip position, device parameters. Simple, but UDP only, no auth, and replies go to port 11001 |
| [ahujasid/ableton-mcp](https://github.com/ahujasid/ableton-mcp) | 3.6k | JSON over TCP, port 9877 | Remote script (4,100 lines) with a safety filter that classes commands as mutating or not. Good reference for browser loading, arrangement clips and structured errors. Several forks (`ableton-mcp-extended`, `livebridge`, `ableton-copilot-mcp` on ableton-js) show the same API driven by an LLM |
| [bitfocus/companion-module-ableton-osc](https://github.com/bitfocus/companion-module-ableton-osc) | 4 | AbletonOSC | Shows which controls operators want on a button page |
| [Ableton/link](https://github.com/Ableton/link) | 1.4k | UDP multicast on the LAN | The official Link SDK |
| [cylab/AbletonLive-API-Stub](https://github.com/cylab/AbletonLive-API-Stub) | 23 | n/a | `Live.xml` of every class and member, for reference |

No Rust Ableton client exists; Relay would write a small one.

## Recommended build

1. **Bridge script** `RelayAbleton`, shipped in the helper installer and copied to Live's *User Remote Scripts*
   folder. **Code scripts go in `~/Music/Ableton/User Library/Remote Scripts`** (Windows: `Documents\Ableton\User
   Library\Remote Scripts`). Live 12's `Preferences/.../User Remote Scripts` folder is only for Instant Mappings text
   configs: a script put there was not listed. Live builds the list at launch, so a first install needs a restart. Written for Relay, with the
   `ableton-js` design (MIT) as the model: loopback WebSocket, a per-pairing token, bounded frames, listener pushes,
   allow-list of operations. Not AbletonOSC's UDP: Relay wants authentication and ordered replies.
2. **Helper capability `ableton`**: ops `status` (running, version, bridge reachable), `open {name}`, `quit`, `launch`,
   `list` (Sets in the chosen folder), `call {op,args}` (allow-listed bridge ops), `listen`/`next` (as ProPresenter),
   `read_set {name}` (offline `.als` summary). Names only, never paths, as `reaper` does.
3. **Module `ableton`**: settings page, transport and tempo, scene and clip launcher grid, mixer with meters, device
   macros, a setlist from Sets and Locators, and events into the alert and show crates. Operator can switch it off.
4. **Optional later**: Link in the helper for tempo sync with Relay's stage timer; a Max for Live meter device for
   loudness.

## Proven on this Mac (Live 12.4.16)

`tools/ableton-spike/RelaySpike` (read-only, `127.0.0.1:39200`, JSON lines) was installed, selected in Settings > Tempo
& MIDI, and answered `ping`, `info`, `song` (tempo 120, 4 tracks, 2 returns, 8 scenes) and `scenes`. `tracks` failed
on MIDI tracks, which have no meters (fixed in source: meters only when `has_audio_output`). The script runs on Live's
own thread through `update_display` (about every 100 ms), so replies can take that long.

### Markers (Live calls them locators or cue points)

Added "Bridge" (beat 16), "Chorus" (32) and "Interlude" (48) through the bridge, read them back by name and time
(`song.cue_points`, each with `name` and `time` in beats), and jumped the playhead to "Chorus" by name. Findings:
- Names are readable and settable. The current section during playback is the last cue at or before `current_song_time`;
  `cue_points` can also be listened to for adds, renames and deletes.
- A cue can only be made at the playhead (`set_or_delete_cue`), and a playhead move lands a tick later. Toggling in
  the same tick put each cue at the *previous* position with a default name ("1", "2", "3"). The working order is:
  move the playhead, wait two ticks (`schedule_message`), toggle, name, move back.
- Deleting is the same toggle at the cue's time. There is no rename-by-time API beyond setting `name` on the object.

## Risks and open points

- Unsupported API: Ableton says it gives no support for third-party remote scripts, and Live updates can break them.
  Pin a tested range of Live versions and show the Live version on the page.
- The bridge must be turned on once per Live install, in Preferences. Relay can copy the script and tell the operator;
  it cannot click it for them. Live also needs a restart after the first copy.
- Quitting Live with unsaved changes opens a save dialog; the helper must not force-kill, and should report that a
  dialog is waiting.
- Windows paths (`%APPDATA%\Ableton\Live <v>\Preferences`, the EXE under `C:\ProgramData\Ableton`) are untested.
- Live's main thread is shared with audio-adjacent work: cap the listener rate and batch meters (about 10 per second).
- Not checked: whether AbletonOSC binds to loopback only (so a LAN-direct route might exist), and Link round-trip with
  Relay. Neither changes the plan.
- A live trial needs the bridge enabled in the running Live on this Mac. Not done without your say-so.

## Sources

- Ableton, [Installing third-party remote scripts](https://help.ableton.com/hc/en-us/articles/209072009-Installing-third-party-remote-scripts)
- Ableton, [Live 12 release notes](https://www.ableton.com/en/release-notes/live-12) (12.4: Max for Live API additions,
  controller mapping changes)
- The projects above; AbletonOSC README read in full, `ableton-js` and `ableton-mcp` sources read in part
