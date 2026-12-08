<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/export/svg/relay-lockup-on-dark.svg">
  <img src="brand/export/svg/relay-lockup-on-light.svg" alt="Relay" height="56">
</picture>

# Relay

Relay hears the room, knows what's live, and tells everyone who needs to know.
One app to run a church production, built so a volunteer can run it.

- **Hear.** Live captions and translation from the soundboard feed, read on any
  phone, on [caption panels](#caption-panels) and on stream overlays.
- **Know.** The current slide, lyrics and timers from [ProPresenter](#propresenter),
  and today's service, live, from [Planning Center](#planning-center-services-live).
- **Tell.** [Alerts](#alerts) in three levels, stage messages and a confidence
  banner, and [signage](#signage) on any TV in the building.
- **Act.** Move the service on from a panel, start and stop on a
  [schedule](#schedules), and alert buttons for the band and the tech team.

Every integration with another product is a module the operator switches on.
While a module is off, Relay never contacts that product. The same app serves
the rest of the building too: signage in the lobby, and captions in an overflow
room or on a visitor's own phone. Intercom, crew pages, parent paging, tally
and soundboard control are planned; see the open issues.

## Captions and translation

Server-captured, low-latency live captioning and translation for remote
viewers. One vendor (OpenAI Realtime), native audio capture, text-only output.

Viewers open a link on their phone and read. Nothing to install, no account,
no microphone permission. The audio is captured on the host machine.

Two sockets, one process, nothing in front of it:

| | Default | Serves |
|---|---|---|
| **viewers** | `0.0.0.0:80` | `/` chooser, `/transcription`, `/translation`, `/both`: the link you give the room (plain HTTP) |
| **operator panel** | `0.0.0.0:443` | `/admin`, over **HTTPS only**, with a certificate Relay makes itself |

The panel carries the OpenAI key and everyone's sign-in, so it is never served in
cleartext: its socket always speaks TLS, and `http://<address>/admin` is refused on the
viewer port (admin routes answer 404 there, and the chooser only offers the panel when it
is served on the admin port). `port` and `admin_port` in `config.json` change the ports; they
cannot be the same. If port 80 or 443 cannot be opened (already in use, or not permitted)
Relay uses **8080 / 8443** instead, says so on the *Viewer links* page, and puts the port in
every viewer link and in the mDNS record. Set `admin_host` to `127.0.0.1` to keep the panel
off the network altogether.

### The panel certificate

Relay mints a self-signed certificate (`certs/` in the state folder, key `0600`, never
logged) covering the machine's LAN addresses, its host name and an optional `admin_fqdn`
from `config.json`. It is reused while it still covers those names and has more than 30
days left, so a restart keeps the same fingerprint. When the LAN address changes to one it
does not cover (a laptop on a new Wi-Fi network) a new one is minted at once, without a
restart, and the *Viewer links* page says the fingerprint changed.

The browser warns once. Check the SHA-256 fingerprint it shows against the one Relay prints at
start-up, shows on the *Viewer links* page, or prints on demand:

```bash
relay-server --fingerprint
```

(An installed desktop app takes the same option, see [If nobody can sign in](#if-nobody-can-sign-in) for where its
program is; its tray menu also shows the fingerprint. From a source checkout, in `native/`:
`cargo run -p relay-server -- --fingerprint`.)

Per-OS notes for ports 80 and 443:

- **Windows.** The first run raises a Windows Defender Firewall prompt; allow *Private
  networks* or other machines cannot reach either port. Ports 80 and 443 are often taken by
  IIS or another web server; Relay then falls back to 8080 / 8443.
- **macOS.** The first run asks to allow *local network* access (and, in a packaged app, to
  accept incoming connections); refusing it blocks other computers, not this one. Ports below
  1024 need no privileges on macOS 10.14 and later.
- **Linux.** An unprivileged account cannot open ports below 1024, so Relay falls back to
  8080 / 8443. To use 80 and 443, either run
  `sudo setcap 'cap_net_bind_service=+ep' <path to relay-server>`, lower
  `net.ipv4.ip_unprivileged_port_start` to 80, or run it from a systemd unit with
  `AmbientCapabilities=CAP_NET_BIND_SERVICE` (see [Headless Linux](#headless-linux-relay-as-a-system-service)). Do not run it as root. The firewall (`ufw`,
  `firewalld`) must allow the two ports.

These notes follow each platform's documented behaviour; the Windows and Linux prompts have not yet been
observed on a clean install.

---

## Install

Download the installer for your computer from the
[latest release](https://github.com/justin-small/Relay/releases/latest):

| Computer | File |
|---|---|
| Windows 10 or 11 (64-bit) | `Relay_<version>_x64-setup.exe` (installs for you only, no administrator needed) |
| Mac with Apple silicon (M1 or later) | `Relay_<version>_aarch64.dmg` |
| Mac with an Intel processor | `Relay_<version>_x64.dmg` |
| Linux desktop (x64) | `Relay_<version>_amd64.AppImage`, or the `.deb` |
| Linux with no screen (a server, a Raspberry Pi) | `Relay-server-<tag>-linux-x64.tar.gz` or `-arm64.tar.gz`; see [Headless Linux](#headless-linux-relay-as-a-system-service) |

Open Relay like any other app. It sits in the tray (Windows, Linux) or the menu bar (macOS), opens the
operator panel in its own window, can start at login (tray menu), and tells you when an update is out.
Nothing else needs installing: no Python, no sound drivers.

The builds are not code-signed yet, so the first launch warns:

- **macOS:** *"Relay" cannot be opened because Apple cannot check it for malicious software.* Open
  **System Settings → Privacy & Security**, scroll down, press **Open Anyway** next to Relay, and confirm.
  Once per install.
- **Windows:** *Windows protected your PC* (SmartScreen). Press **More info**, then **Run anyway**.
- **Linux AppImage:** mark it executable first (`chmod +x Relay_*.AppImage`), or install the `.deb`.

Updates are offered in the tray menu and on the panel and installed only when you press the button. They are
signed with Relay's own key and refused if the signature does not match; before each one, the app and your
settings are backed up, and a version that fails to start is rolled back by itself.

## Run it from source

Relay's server is `native/relay-server`, which a checkout runs with Rust installed (on Linux also
`libasound2-dev`):

```bash
cd native
cargo run -p relay-server -- --app-dir ../app
```

Then open <https://127.0.0.1/admin> **on that computer** (<https://127.0.0.1:8443/admin> if Relay
fell back to the other ports; the start-up message prints the real address, and the browser warns once
about the self-signed certificate). The first-run page asks for
your OpenAI API key (optional here; it can be added later in Settings) and creates the
first Owner account. Until that account exists the page answers only to the machine
itself, so nobody else on the network can claim it. Viewer links are worked out from
the machine's own network addresses and follow a change of network.

Audio comes straight from the sound card (WASAPI, Core Audio or ALSA) under the names
the OS gives the devices. On Linux run a sound server. If the OS has blocked
microphone access, grant it to your terminal in the system's privacy settings.

Everything Relay writes lives in one per-user folder, never in the install directory:
`%APPDATA%\Relay` on Windows, `~/Library/Application Support/Relay` on macOS and
`$XDG_DATA_HOME/relay` (default `~/.local/share/relay`) on Linux. Set `RELAY_HOME` to move it.

**Relay runs as the logged-in user.** There is no container around it: it can read
and write whatever you can, and it holds your OpenAI key in `config.json` (owner-only
permissions) in that folder. Run it from an account you would trust with that key,
and do not run it as an administrator or root.

**Upgrading from v2.0.** Version 2.0 ran in Docker and kept its settings in `docker-config/` beside its
scripts. Stop the old Relay (and quit Docker Desktop, or it starts the old one again and caption panels find
that first). On the new install's first-run page, choose **Import from a previous Relay** and type the path of
the old `Relay` folder: your key, settings, blocked words, recordings and panel firmware are copied into the
state folder, and the old folder is not changed. v2.0 had no accounts, only a shared admin token: the
first-run page asks for that token once, then you create the Owner, and the token is retired. Once captions work,
the old folder and Docker Desktop can be removed.

## Headless Linux: Relay as a system service

For a machine with no screen and no desktop session (a small server, a Raspberry Pi in a rack) run
Relay as a systemd service. Supported: Debian 12 or 13, Ubuntu 24.04 or newer, Raspberry Pi OS
(arm64). Nothing needs Python. Download the server archive for the machine from the
[latest release](https://github.com/justin-small/Relay/releases/latest) (`x64` for a PC, `arm64` for a Raspberry
Pi), then:

```bash
tar -xzf Relay-server-*.tar.gz
```

```bash
sudo Relay-server/tools/install-service.sh
```

That creates an unprivileged `relay` user (in the `audio` group), puts the program in `/opt/relay`, writes
`/etc/systemd/system/relay.service`, then starts it and enables it at boot. From a checkout, build first
(`cargo build --release -p relay-server` in `native/`) and run `sudo tools/install-service.sh`. Everything Relay writes is in `/var/lib/relay` (`RELAY_HOME`). The unit (`tools/relay.service`) is
sandboxed: `NoNewPrivileges`, `ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, and `ReadWritePaths=` the
state folder only, so the service cannot write anywhere else; it holds only `CAP_NET_BIND_SERVICE`, for
ports 80 and 443. Run `systemd-analyze security relay` to see its exposure score.

**First Owner, with no browser on the machine.** The installer prints a one-time setup code (also in
the journal: `journalctl -u relay | grep -A1 'setup code'`, or `sudo tools/install-service.sh setup-code`).
From another device open `https://<the machine's address>/admin` (the browser warns once about the
self-signed certificate; compare its fingerprint with the one the installer printed), enter the code and
create the Owner. The code works from any device, only while no account exists, and is deleted when the
Owner is created. Caption panels find the service over mDNS like any other install.

| Command | What it does |
|---|---|
| `sudo tools/install-service.sh update` | Run from a newer unpacked archive: copies it over the installed one and restarts. It also moves a Python install of an earlier version over; the state folder is kept. |
| `sudo tools/install-service.sh uninstall` | Removes the service and `/opt/relay`; **keeps** `/var/lib/relay` (settings, accounts). |
| `sudo tools/install-service.sh uninstall --purge` | Also deletes `/var/lib/relay` and the `relay` user. |
| `sudo tools/install-service.sh reset-owner <username>` | Lockout recovery: stops the service, runs `relay-server --reset-owner` as `relay`, restarts it. |
| `journalctl -u relay -f` | The log. |

## First run

1. Start Relay: the installed app, or [from source](#run-it-from-source).
2. Open <https://127.0.0.1/admin> on that computer. Enter your OpenAI API key
   (or add it later in Settings) and create the first account, the Owner. You are
   signed in when it is done.
3. In the panel:
   - pick the **capture device** and channel (the meter should move when
     someone speaks into it);
   - toggle on the **target languages** the room needs;
   - press **Start capture**.
4. Session health should show one `connected` session per enabled target.
   Share the viewer link from the panel with the room.

> **Your password is what protects the panel**, and the panel controls a
> session billed to your OpenAI account. Choose a real password, not a word.
> Until the first Owner exists the setup page answers only to this computer.

## Users and roles

Everyone signs in to the operator panel as themselves, with a username and a
password. Each account has one of four roles, ranked **Viewer**, **Operator**,
**Admin**, **Owner**. A role is a set of permissions, one per action, and the
server checks the permission on every admin API route. The panel also hides
whatever a role may not use.

**First run.** Open the panel on the computer Relay runs on and it asks for an
OpenAI key (optional) and then a username, your name and a password. That creates
the first Owner and signs you in. Until that account exists the page is reachable
only from this machine. Usernames are 3 to 32 characters (letters, digits, dot,
dash, underscore, lowercase); passwords are 8 to 200 characters.

**What each role can do.** Each role can do everything the roles to its left
can, and more.

| Area | Viewer | Operator | Admin | Owner |
|---|---|---|---|---|
| Session health and status | see | see | see | see |
| Start and stop captions, target languages | no | yes | yes | yes |
| Overlays | see | create, change, delete | same | same |
| Recordings | no | list and download | also delete, change settings | same |
| Panels, alerts, schedules | see | see | change (panels: firmware, flash, reboot, forget) | same |
| Audio device, input channel, source language | no | no | change | same |
| Blocked words | no | no | edit | edit |
| Appearance, tuning, realtime settings | read (secrets hidden) | read | change | change |
| OpenAI API key (Credentials) | no | no | no | change |
| Modules | see which exist and their health | see | switch on and off, run a test | same |
| ProPresenter, Planning Center | see | also control live actions | also change setup | same |
| Users and trusted devices | no | no | see, create, change, reset, trust devices | same |

Each module declares its own permissions (see [docs/modules.md](docs/modules.md)).

**Adding people.** An Admin or Owner opens **Users** and creates the account
with a role and a temporary password. They give the person that password, and
the person must change it at their first sign-in. There is no email. If someone
forgets their password, an admin resets it: they get a new temporary password,
are signed out everywhere, and their PIN is cleared. Turning off or deleting an
account ends its sessions immediately.

**Rules.** You cannot change an account ranked above yours, or give anyone a
role above your own, so an Admin cannot touch an Owner. The last active Owner
cannot be deleted, turned off or demoted. You cannot turn off or delete your
own account.

**PIN and trusted devices.** A person may set a 4 to 8 digit PIN from their
account (it asks for their password). A PIN works only in a browser an admin has
marked as a trusted device, such as the sound booth computer: the admin signs in
there, opens **Users**, and trusts that browser under a name. On a trusted
browser the sign-in page lists the people who have a PIN, with a link back to
the password form. Five wrong PINs in a row clear that person's PIN, and they
must sign in with their password and set a new one. Removing a trusted device
ends the PIN sessions that came from it. A password sign-in lasts 30 days, a PIN
sign-in 12 hours.

Display panels, alert senders and the other devices on the viewer port
authenticate as before. Devices are not users.

**Anything that sent `x-admin-token` stops working** once the first Owner
exists. That includes the Bitfocus Companion module (see `COMPANION_MODULE.md`)
and `docs/guide/tools/capture.mjs` (which now signs in with a username and
password). Until per-user API tokens exist
([#174](https://github.com/justin-small/Relay/issues/174)), Companion cannot
sign in. Also not built yet: an audit log
([#172](https://github.com/justin-small/Relay/issues/172)), per-user
preferences ([#173](https://github.com/justin-small/Relay/issues/173)) and
sign-ins for people who never open the admin page
([#175](https://github.com/justin-small/Relay/issues/175)). Single sign-on
would come later, as a module.

### If nobody can sign in

If the only Owner is locked out or has forgotten their password, run this on the
Relay computer:

| Install | Command |
|---|---|
| macOS app | `/Applications/Relay.app/Contents/MacOS/relay-desktop --reset-owner <username>` |
| Windows app | `"%LOCALAPPDATA%\Relay\relay-desktop.exe" --reset-owner <username>` |
| Linux AppImage / `.deb` | `./Relay_<version>_amd64.AppImage --reset-owner <username>`, or `relay-desktop --reset-owner <username>` |
| Headless service | `sudo tools/install-service.sh reset-owner <username>` |
| Source checkout | `cargo run -p relay-server -- --reset-owner <username>` in `native/` |

It creates `<username>` as an Owner, or, if that account exists, turns it on and
makes it an Owner. It asks for a new password twice, without showing it, then
ends their sessions and clears their PIN. Sign in with that password. It opens
the `relay.db` the app uses (beside `config.json` in the state folder, or the file
`RELAY_DATABASE` names) and needs that file to be openable.

## Target languages

Relay transcribes the room once (Scribe v2 Realtime through the Vercel AI Gateway, or OpenAI's
`gpt-live-transcribe` as the fallback; see `native/relay-captions/src/transcribe.rs`) and a text model translates each finished line into
every target that is on (`translate.rs`). Which provider and model each AI task uses is picked on **System >
AI models** (`aimodels.rs`): the one Vercel key by default, the OpenAI key per task as a fallback. The realtime
translation engine (one `gpt-realtime-translate` session per language) was removed in #496; a `config.json` that
still names `translation_mode: "realtime"` loads and runs as text translation.

A third backend, **ElevenLabs Scribe v3 Live**, uses an ElevenLabs API key of its own (**System > Credentials**) and
tells voices apart, which is what Talkback's speaker labels need. Pick it for a talkback lane.

Sixteen targets are offered, minus the source language. Spanish comes out in a neutral Latin American register;
there is no dialect setting, and a `variant` left in `config.json` is ignored. With every target off the source
captions still run.

## Blocked words

Blocked words live in **`blocklist.txt` in the state folder**, one word or phrase per
line:

```
damn
hell
off the record
mierda
hijo de puta
```

On first start the file is copied from `blocklist.txt` in the Relay folder.
**Save it and the change is live within about two seconds, with no restart, so
it is safe to edit mid-event.** The admin panel shows
the same list and can edit it, but the file is the source of truth.

Matches are **removed** from the English transcript and from every
translation. There are no asterisks and no gap on screen.

- Case and accents are ignored: `nino` matches `Niño`, `cabron` matches `cabrón`.
- Whole words only: `ass` will not touch `class`.
- Multi-word phrases work: `off the record` removes all three words.
- Duplicates are collapsed automatically, so repeating a term across sections
  of the file is harmless.
- Lines starting with `#` are comments and are preserved when the panel saves.
- Comma-separated input works too, if you'd rather paste a list in one line.

**Each feed is filtered independently.** A word blocked in English does not
block its translation, because the translation is produced from audio, not from
the English text. To remove a term everywhere, list it in each language.

Because captions stream in fragments, a banned word can arrive split across
deltas (`"dam"` then `"n"`). The filter holds back any trailing text that could
still grow into a blocked term, so a partial word never renders and then
vanishes. The hold is narrow: measured against a 464-term list, roughly 0.2%
of words are briefly held, so latency is unaffected.

One caveat: the filter removes words, it does not rewrite grammar. Removing a
noun mid-sentence leaves a gap ("the first item on is the review"). For a word
you expect often, blocking the phrase around it usually reads better.

## Recording and export

**Off by default.** Turn it on in the panel under *Recordings & export*, or set
`recording.enabled` in `config.json`. Nothing is written to disk until you do.

A recording covers **exactly one run, from *Start capture* to *Stop***. Each
committed caption line is appended as it happens, so a crash or a power cut
mid-event still leaves you everything said up to that point. Blocked words are
removed before anything is written, so a term on the blocklist never reaches
the file.

Runs land in `recordings/` in the state folder, one
directory per run:

```
recordings/20260920-143012/
  meta.json     start and stop time, source language, line count
  lines.jsonl   every committed line, as it happened
```

The panel lists past runs with their duration and line count. **Download the
whole run as a zip, or any single file.** Everything but `lines.jsonl` is
derived at download time, so nothing is duplicated on disk and a future
improvement to the pairing applies to old events too.

| File | What it is |
| --- | --- |
| `transcript-<LANGUAGE>.txt` | One timestamped line per caption, per language. What a client asks for after an event. |
| `pairs-<TARGET>.jsonl` | Each source line matched to its translation, with a `confidence` field. The audit copy. |
| `finetune-<TARGET>.jsonl` | The confident pairs only, in OpenAI chat format, ready to upload to a fine-tuning job as-is. |

One file set per target language, so a run with Spanish and French produces a
clean English→Spanish pair set and a clean English→French one, rather than one
file you have to reshape.

### How source and translation are matched

There is **no segment id tying a source line to its translation.** The two
feeds arrive as separate event streams and are broken into lines independently
by this app's own idle timers, so the counts do not match: one spoken sentence
can commit as one English line and two Spanish ones, or the reverse.

What the feeds do share is the clock. Lines are matched on **overlapping time
span**, and every row in the pairs file says how sure that match is:

| `confidence` | Meaning |
| --- | --- |
| `exact` | One source line, one translation, neither claimed twice. |
| `merged` | Several source lines inside one translation's span, joined. |
| `split` | One source line answered by several translations. |
| `loose` | No overlap and no unambiguous near match; the nearest line within a wider window. |
| `unpaired` | Nothing plausible on the other side, usually a dropout. |

**Only `exact` rows are carried into the fine-tuning file.** The rest stay in
the pairs file, where they can be reviewed, corrected or ignored. The model is
interpreting, so a translation routinely lands just *after* the sentence it
answers with no overlap at all. That case is matched to the source line that
had just finished, which also stops the *next* sentence being swept in when a
speaker pauses briefly.

### Retention

`recording.keep_runs` (default 20) caps how many runs are kept. The oldest are
pruned when a new run starts, so a machine left running a season of events
cannot fill its disk. Individual runs can be deleted from the panel; the run
currently being recorded cannot.

Recordings are a transcript of everything said in the room. `recordings/` is
git-ignored, and the real one lives in the state folder, outside the install.

## Schedules

Capture can start and stop on its own. Under *Schedules* in the panel, add as
many as you need. Each one has a start time, a stop time and a US time zone, and
either repeats weekly on the days you tick or runs once on a date:

| Schedule | Repeats | Start | Stop |
| --- | --- | --- | --- |
| Sunday morning | Every Sun | 10:00 AM | 12:00 PM |
| Sunday evening | Every Sun | 5:00 PM | 7:00 PM |
| Wednesday night | Every Wed | 8:00 PM | 9:30 PM |
| Christmas Eve | Once, 12/24/2026 | 7:00 PM | 8:30 PM |

A weekly schedule can have optional start and end dates. A stop time earlier
than the start time means the next day, so 11:00 PM to 1:00 AM works. The panel
shows the next scheduled start, and the bottom bar says which schedule started
a live session and when it will stop.

**Formats and zones.** Dates are shown and entered as MM/DD/YYYY and times as
12-hour with AM/PM, whatever the browser's locale. The zones offered are
Eastern, Central, Mountain, Arizona (no daylight saving), Pacific, Alaska and
Hawaii. Times are wall-clock in the zone you pick, so 10:00 AM stays 10:00 AM
on both sides of a daylight-saving change. A time that falls in the
spring-forward gap runs at the first minute after it; one in the repeated
fall-back hour runs once.

**Rules.**

- **Already running when a window opens:** it keeps running and stops at the
  window's end.
- **You press Stop during a window:** the window is held, and nothing restarts
  until the next scheduled start. Pressing Start clears the hold, and that
  session stops at the window's end.
- **You start by hand outside any window:** no schedule stops it.
- **Windows that overlap or touch** run as one session, with no stop and
  restart at the boundary.
- **Changing or deleting a schedule while its session is live** never cuts the
  session off. Stop it by hand.
- **A start that fails** (no API key, audio device missing) shows the error in
  the panel and is retried every few seconds while the window is open.

**The machine and the relay must be running** for a schedule to fire. If the
relay starts during a window, the session starts straight away. A window missed
entirely is skipped, not run late. A hold is kept in memory only, so a restart
during a held window starts the session again.

Schedules are stored in `config.json` under `schedules`, with ISO dates
(`YYYY-MM-DD`), 24-hour times (`HH:MM`) and days counted from Sunday = 0. See
`native/relay-core/src/schedules.rs` for the shape. An entry edited by hand that does not
validate is ignored rather than stopping the relay.

## Database and backups

The user accounts are kept in one SQLite file, `relay.db`, beside `config.json`.
There is no database server to install, start or watch, and nothing listens on
the network for it.

**Where the data is.**

| | |
|---|---|
| Live database | `relay.db` in the state folder; `RELAY_DATABASE` names another file |
| Backups | `backups/` in the state folder |

The file is created with mode `0600`. It runs in WAL mode, so `relay.db-wal` and
`relay.db-shm` may sit beside it while Relay is running; they belong to it.

**Daily backups.** Relay checks a minute after it starts and then every hour, and
takes a backup if none was taken in the last 24 hours. It uses SQLite's online
backup, so the copy is consistent while Relay is running, written to a temporary
name and renamed into place, as one encrypted file named
`relay-YYYYMMDD-HHMMSS.db.enc` (the time is UTC, mode `0600`). The newest 7 are kept
and older ones are deleted. A backup that fails is logged and tried again an hour
later. A plain `relay-…db` left by an older version is encrypted at the next backup.

**Secrets and backups are encrypted (#278).** The secrets Relay keeps (the OpenAI
key, the admin token, the Planning Center secret, the remote-access enrollment
secret and tunnel token, the intercom's LiveKit secret, the crew push key) are
stored encrypted with AES-256-GCM, in `config.json`, `relay.db` and
`intercom/keys.json`. So is every backup. The key is kept outside the state folder
where the system has a place for it:

| System | Where the key is |
|---|---|
| macOS | the login Keychain, as **Relay** |
| Windows | Windows Credential Manager, as **Relay** |
| Linux | `secret.key` in the state folder, `0600`, owned by the service user |

`RELAY_KEY_STORE=file` keeps it in `secret.key` on any system. **Credentials** in
the operator panel shows which is in use. Losing the key loses those secrets, not
the data: enter the OpenAI key again, enroll remote access again, and Relay makes a
new LiveKit key by itself (phones just reconnect). A secret typed into
`config.json` by hand (the first admin token) works and is encrypted at once.

**Backup passphrase.** A backup opens only on the computer that made it, unless
an Owner sets a **backup passphrase** on the **Credentials** page. From the next
backup on, each one also opens with that passphrase, on any computer. Relay keeps
a key derived from it, never the passphrase, so write it down.

**Backing up.** Copy the state folder. On Linux that is complete, key included.
On macOS and Windows the key stays in the Keychain or Credential Manager, so a copy
moved to another computer needs the backup passphrase to restore its backups,
and its secrets are entered again. Relay takes a backup each day by itself.

A name that does not look like `relay-YYYYMMDD-HHMMSS.db.enc` is never deleted by
the daily cleanup.

**Restoring a backup.** This replaces the accounts with what the backup held, so
everyone's accounts and sessions go back to that moment. Stop Relay, then run
(the installed app's program, as under [If nobody can sign in](#if-nobody-can-sign-in), or `relay-server`):

```bash
relay-desktop --restore-backup <the state folder>/backups/relay-20261112-030000.db.enc
```

or, from a source checkout, `cargo run -p relay-server -- --restore-backup <file>` in `native/`. Add
`--passphrase` on another computer; it asks for the backup passphrase. The
database it replaces is kept as `relay.db.before-restore`. Then start Relay again.

**Starting over.** Stop Relay, delete `relay.db` in the state folder (and any
`relay.db-wal` and `relay.db-shm`), then start Relay. It starts with an empty
database and asks for the first Owner again. The backups are untouched.

**When the database cannot be opened.** A corrupt file, a full or read-only
disk, or the wrong owner: captions, viewer pages, panels and schedules keep
running. The operator panel says **The user database is not available** and stays
closed until it can be opened, for everyone, including people already signed in.
Relay tries again every few seconds. The reason is in Relay's console output, in lines that start with `relay:`. Files written by another uid are
the usual cause (files written by another account, or by a run as administrator); restoring a backup
fixes a corrupt file.

**Looking inside.** `sqlite3 relay.db` in the state folder, if you have
it. Change accounts in the panel, not by hand.

## Rehearsal mode

Check fonts, projector legibility and the link on every phone in the room
**without opening a billed session**:

```bash
RELAY_DEMO=1 cargo run -p relay-server -- --app-dir ../app    # in native/; on Windows: set RELAY_DEMO=1 first
```

`RELAY_DEMO` is read from the environment.

Canned captions stream to the viewer pages. No OpenAI connection is opened.

## Cost

Cost is the transcription's minutes of audio, including silence, plus the translation's tokens. One transcription
runs however many targets are on, and each line is translated per target by a text model, so another language costs
almost nothing. Viewers cost nothing.

**Press Stop between sessions.** Nothing else controls the cost.

## Tuning line breaks

**Turn detection is not tunable.** The transcription backend decides where a turn ends (Scribe from its own voice
activity, OpenAI from the pauses the silence gate leaves). If you have an older
`config.json` carrying `vad_mode`, `vad_eagerness` or the `vad_*_ms` fields,
they do nothing and are dropped the next time the file is saved.

What you *can* steer is when this app commits a caption **line**: the point at
which streaming text stops changing and settles. Both controls are in the panel
under *Appearance & tuning*:

- **Caption line break after silence** (`realtime.segment_idle_s`, default
  1 s). A line is committed once its text has been quiet this long **and** it
  ends on a sentence boundary. Lower it for snappier lines.
- **Force a line break after** (`realtime.segment_max_idle_s`, default 10 s).
  The backstop for a line that never reaches a sentence end, always applied at a
  word boundary so a word is never cut in half. Raise it if you see one sentence
  split across two lines.

In-progress text is already on screen as it streams, so a generous backstop
costs nothing: it changes when a line *settles*, not when it appears. Changing
either restarts live sessions.

If captions arrive late rather than in awkward chunks, the cause is upstream.
Check the host's bandwidth and the session health table, not these two fields.

## Audio decisions

- **24 kHz / 16-bit / mono.** The format the Realtime API ingests. Captured at
  the interface's native rate, downsampled with soxr.
- **No silence trimming.** Audio streams continuously, silence included.
  Gating risks clipping word onsets and breaking the model's context, and saves
  nothing meaningful. A local RMS check drives the admin "speaking" indicator
  only; it never sits on the path to the API.
- **The input meter reads dBFS.** −60 dBFS at the left edge, 0 at the right,
  with the −18 dBFS target band marked: aim the loudest speech at that band.
  The bar is RMS, the thin marker is a peak hold that decays at 20 dB/s, and
  the **CLIP** indicator latches red for three seconds whenever a sample hits
  the rail. Clipping is the most common cause of bad transcription from a
  console feed, and short transients are invisible on an RMS bar alone. Watch
  the LED, not the bar. The cumulative clipped-sample count sits beside it and
  resets on each Start.
- **Stereo feeds can be summed.** The channel selector offers **Mix** on any
  interface with more than one input channel, which averages them rather than
  discarding one. That is usually the right choice for a stereo board feed. Averaging,
  not adding, so the downmix cannot clip where the source channels did not.
- **Noise reduction defaults off.** The `Noise reduction` control in the admin
  panel's Audio input section sends nothing for a house console feed, which is
  already gated and gain-staged. Reduction runs before the model's own phrase
  detection, so on a conditioned board mix it can clip the start of words.
  Switch to *Room or laptop mic* (`far_field`) or *Headset / lavalier*
  (`near_field`) only when the capture really is one of those.

## Remote access

People who aren't on the venue's network (at home, in an overflow room, on mobile data) can follow along
over the internet. **Remote access** is a module, off until you switch it on (Admin page → Modules).

1. Switch on **Remote access** and open its page (under Output).
2. Enter the **enrollment code** you were given and press **Enroll**. Each code works once.
3. Relay gets its own address, `https://<random>.cloud.relaysystems.dev`, with a QR code to put on a slide.

How it works: Relay's cloud (the `relay-cloud` Worker, a separate repository) makes a Cloudflare Tunnel and a DNS
name for this install. Relay then runs `cloudflared`, which connects **out** to Cloudflare, so nothing changes on
the router or firewall. The tunnel reaches **only the viewer port**: `/admin` and `/api/admin/*` are refused at
Cloudflare's edge and again by Relay. Audio and the OpenAI key never leave the computer. Viewers' scripts and
styles are cached at Cloudflare's edge, so a full room of remote viewers barely touches the venue's upload; the
captions themselves are a few bytes a line.

- **Switching the module off** stops the tunnel and **keeps the address**: switch it on again and the same link
  works. **Release this address** gives it up for good; enrolling again needs a new code and gives a new link.
- `cloudflared` (pinned, checksum-checked: `tools/fetch_cloudflared.py`) ships beside the desktop app's backend
  and is fetched by `tools/install-service.sh` on a headless install. From a source checkout, put `cloudflared`
  on the PATH or set `RELAY_CLOUDFLARED`.
- The enrollment secret and the tunnel token live only in `config.json` and never reach a browser or a log.

## Signage

Any TV with a web browser can be a signage screen. **Signage** is a module, off until you switch it on (Admin page →
Modules); its page is under Output, with tabs for Screens, Playlists, Schedule, Takeovers, Media and Settings.

1. **Media**: drop in images (JPEG, PNG, WebP, GIF, up to 25 MB) and videos (MP4, WebM, up to 500 MB). The page
   shows how much they take and how much disk is free.
2. **Playlists**: add files in order. Each item has a duration (images; for a video, 0 plays it to the end), optional
   start and end dates, a cut or fade, and fit (letterbox) or fill (crop). Playlists can be renamed and duplicated.
3. **Screens**: give each one a name and an address name. Its address is `http://<this computer>:8090/signage/<name>`;
   open it in the TV's browser (or a kiosk). Pick a default playlist and whether videos play sound.
4. **Screen groups** ("Lobby"): a group's playlist plays on every screen in it, in place of each screen's default.

**Schedules are optional.** The Schedule tab holds time slots: weekly ("Sunday 9:00-11:30 plays Welcome") or one-off
date ranges, each for a screen, a group or all screens. With no matching slot a screen plays its default playlist.
Order of precedence: takeover, then a slide-note tag, then a playlist put on by hand (Schedule tab → Play now), then the
schedule, then the default. A screen's own slots come before its group's, then the all-screens ones; a date range beats a
weekly slot, and of two overlapping slots the later start wins. A playlist put on by hand lasts until the next scheduled
change or until cleared (Settings tab). Times use the zone chosen on the Settings tab and keep their clock time through
daylight saving. The Screens tab says why each screen plays what it plays. ProPresenter slide-note tags put a
playlist on screens through `schedule.register_layer` (see "Signage from ProPresenter" below).

**Takeovers** (Takeovers tab) put something over a screen's playlist, on a screen, a group or all screens:

- **Alerts** show as a red banner over whatever is playing, on all screens, on chosen groups or on none (Settings tab →
  Alerts on screens), and go away when the alert ends. The playlist is not interrupted.
- **Push a file now**: one image or video from the media library, played once (a video to its end, a picture for 10
  seconds), for a set time, or until cleared. The screen then goes back to its playlist, at the item it was on.
- **Live captions or service view**: a screen shows Relay's own caption page (translation or original language) or the
  Planning Center service rundown until you return it. The page is framed from the viewer port, so the screen's
  browser must be able to reach it (the same computer, port 80 or 8080).
- When several apply, a push beats a live view, a screen's own beats its group's beats all screens. The tab lists
  what is taken over and has one **Return all to playlist** button. Another module (ProPresenter slide-note tags)
  can switch screens with `takeover.live_view_set`, `takeover.push_set` and `takeover.clear` in
  `native/modules/signage/src/takeover.rs`, naming `signage` in its `uses`.
- On a **board** (Boards page), the **Signage takeovers** widget lists which screens or groups are taken over and by
  what, and **Return signage to playlist** (needs `signage.manage`, lit while anything is taken over) ends them all.

Screens are on a **port of their own** (8090, changeable on the Settings tab; restart Relay after changing it). It is
plain HTTP so a TV needs no login and no certificate, and only the signage pages answer on it: the captions, the
operator panel and everything else are refused there, and the signage pages are refused on Relay's other ports.
It is not carried by Remote access. A screen picks up every change within a couple of seconds with no reload, and
keeps looping what it has loaded if Relay restarts; it cannot load a page while Relay is down.

The Screens tab shows what each screen is playing now and when it was last heard from, with a preview. Files are
kept in the state folder under `signage/` and copied once into `backups/signage-media/`; a copy is removed once
neither the database nor any kept `relay-*.db` snapshot names it. Other modules can add kinds of playlist item
(`native/modules/signage/src/content.rs`).

### Signage from Planning Center

With both the Planning Center and Signage modules on (Planning Center → *Plan files on signage screens*): pick one
followed service type and switch it on. Relay follows that type's current plan (today's, or the next one coming) and:

- **copies the pictures and videos attached to the plan's items, and to the plan itself,** into the media library as
  files named `Planning Center: <item> <file>`. PDFs, linked files and anything signage cannot play are skipped. A file
  is downloaded once and again only when it changes in Planning Center; a copy no longer on the plan is deleted, and a
  file you uploaded or renamed never is;
- **limits it to plan items whose title holds a word** (such as *Announcements*), if you set one. The plan's own files
  are left out then;
- **can make a text slide for each plan item** (a signage item of kind *Planning Center plan item*): the title, with
  the item note whose category you name. Notes can be private, so none is used unless you name its category;
- **can keep a signage playlist called *Planning Center plan* in step with all of it**, rewritten each time; an item
  that stays keeps its time and dates.

It looks again every five minutes and when you press *Sync now*. Off by default. Nothing is fetched while Planning
Center is unreachable; what is stored keeps playing. Pictures get no preview thumbnail, because Relay makes those
in the browser at upload.

### Signage from ProPresenter

With both the ProPresenter and Signage modules on:

- **Announcement slides as pictures** (ProPresenter → Slide view and lobby → *Announcements on signage screens*): pick
  the announcement playlist (ProPresenter's API cannot say which one it is), switch it on, and Relay copies each slide
  into the media library as a picture named `ProPresenter: <presentation> <n>` and keeps a signage playlist called
  *ProPresenter announcements* in step with it. It looks again every two minutes and when you press *Sync now*. A slide
  that stays keeps its time and dates; a picture no longer in the playlist is deleted, and a file you uploaded or renamed
  never is. Off by default, because slides are licensed content. Headers, media and hidden items are skipped.
- **Slide-note tags** follow the existing rules (switched on under Slide-note tags, run once the slide settles). Names
  are not case-sensitive. A `-screen` or `-group` value is `Name:Thing`; the name may hold colons.

| Tag | Does |
| --- | --- |
| `[relay:signage-screen=Lobby TV:Welcome]` | that screen plays the signage playlist Welcome |
| `[relay:signage-group=Lobby:Welcome]` | every screen in the group plays it |
| `[relay:signage-all=Welcome]` | every screen plays it |
| `[relay:signage-push=Poster]`, `-push-screen=Cafe:Poster`, `-push-group=Lobby:Poster` | send one picture (an uploaded file, or an announcement slide by its name) to play once, then the screen returns to its playlist |
| `[relay:signage-captions]`, `-captions-screen=Cafe`, `-captions-group=Lobby` | show Relay's live captions until a resume tag |
| `[relay:signage-service]`, `-service-screen=...`, `-service-group=...` | show the service rundown until a resume tag |
| `[relay:signage-resume]`, `-resume-screen=Cafe`, `-resume-group=Lobby` | end what tags put on those screens; plain `signage-resume` ends every takeover too |

A playlist put on by a tag is the "tag" layer (above a hand-picked playlist and the schedule, below a takeover). It
stays until another tag, a resume tag or a restart of Relay. While Signage is off these tags do nothing and the tag
panel on the ProPresenter page says so; the panel also lists what tags hold on screens now.

### Signage: web pages and YouTube

A module of its own (**Modules → Signage: web pages and YouTube**; it needs Signage on). Its **Web & YouTube** tab on the
Signage page saves addresses; a saved link is then added to a playlist from the playlist editor's source picker, like an uploaded
file.

- **Web page:** shown full screen for the item's seconds. When you add it, Relay asks the site whether it allows being
  shown inside another page. A site that refuses (`X-Frame-Options`, or a `frame-ancestors` rule) is marked in red:
  its screens would stay blank. **Check again** repeats the question.
- **YouTube:** a video or playlist link (`watch`, `youtu.be`, `shorts`, `embed` and `playlist` addresses). Relay asks
  YouTube whether it can be embedded and takes the video's title as the name. It plays through YouTube's privacy
  embed, **muted unless the screen has Sound on** (and a browser may still refuse sound it wasn't allowed to start).
  A single video added with **0 seconds** plays to its end; a number of seconds cuts it short. A playlist runs for the
  seconds you set, looping through its videos.
- **Offline:** these items need the internet. Each screen checks it can reach the site before showing the item and
  skips it while it can't, then tries again the next time round, so a TV that loses the internet keeps playing the
  rest of the playlist. Relay itself is not involved, so one screen's connection problem leaves the others alone.

The address check is made from the computer running Relay, so it needs the internet too; a link added while offline is
saved and marked "couldn't reach", and **Check again** fixes that later. Addresses on a private network (your
intranet, a device on the LAN) are never fetched by Relay: they are saved unchecked, so look at a screen to see them.

## Cameras and tally

Three pieces fit together. A switcher module reads the program and preview from a video switcher, core keeps the
one shared tally state, and the tally screens read only that state, so they work with whichever module fills it.

- **Blackmagic** (module, off by default; before 2026-11-17 it was the ATEM module, and its settings, switch and
  network port move over on upgrade). One module for the Blackmagic gear a church runs: ATEM switchers, HyperDeck
  recorders and Videohub routers, any number of each. On its admin page, press **Scan** to list the Blackmagic gear on
  the network (found over mDNS; tick "every address on this subnet" where mDNS is blocked, which finds switchers only)
  and add a device in one click, or add one by its IP address and kind. Each device connects on its own, can be
  switched off without being removed, and is followed to a new address if its DHCP lease changes. Control needs the
  Operator role (`blackmagic.control`); adding, removing, renaming labels, locking outputs and saving presets need Admin
  (`blackmagic.manage`).
  - **ATEM switcher.** Relay speaks the ATEM network protocol itself (UDP port 9910, written from the protocol
    description in `atem-connection`, the library Bitfocus Companion uses), so there is nothing to install. It shows
    the program and preview tally with the switcher's own input names, and a booth operator can cut, auto-transition,
    set preview or program, mix a downstream key, fade to black and run macros. Add as many switchers as the building
    has; each either drives the tally lights or not, and each one that does gets its own **first camera number**
    (camera 1 on the overflow switcher as tally 101, say) so the screens never mix them up. It reconnects by itself,
    waiting longer after each failed try, and the tally goes dark while the switcher is away.
  - **HyperDeck recorder.** Over its text protocol (TCP port 9993). The page shows whether it is recording, playing
    or stopped, the current clip and timecode, each slot's disk and the recording time left, and the latest clips,
    with **Record**, **Stop** and **Play** buttons. The deck's remote control must be on (it is by default).
  - **Videohub router.** Over its text protocol (TCP port 9990). The page lists every output with the input it takes,
    changes a route from a drop-down, and keeps **route presets** (save what the router does now as "Program to
    overflow", recall it with one press; an output another control surface has locked is left out). Admins can rename
    inputs and outputs (the router's own labels) and lock or unlock an output. A lock Relay takes is held by Relay's
    connection and is released by the router when the connection closes; Relay never forces another surface's lock.
    An ATEM Constellation has a Videohub router inside: add it again as a Videohub, by its address, to route it.
  The HyperDeck and Videohub parts were written from Blackmagic's protocol documents and tested against fakes. The
  Videohub's reading side (the prelude, labels, routing, locks, ping) has been checked against an ATEM 2 M/E
  Constellation HD's built-in router (protocol 2.7, 45 inputs, 16 outputs); changing routes, labels and locks, and the
  whole HyperDeck, have not yet been run on real hardware.
- **Tally Arbiter** (module, off by default). For every other switcher (OBS, vMix and the rest), run
  [Tally Arbiter](https://github.com/josephdadams/TallyArbiter) and give Relay its address (port 4455). Relay listens
  as a tally listener; each Tally Arbiter device is a camera, numbered in the order Tally Arbiter lists them.
- **The screens**, on the viewer port with no login, like the status screen:
  - `/tally?camera=1`: a phone on camera 1. Red and the word LIVE on program, green and NEXT on preview, dark
    otherwise, grey when Relay can't be reached.
  - `/tally?view=operator&camera=1`: this camera large, with what is live and what is next along the bottom.
  - `/tally?view=board`: every camera, for the director.
- **USB camera tile.** On the operator view and the board, a camera plugged into the computer showing the screen can
  be shown beside its tally, including a Blackmagic Web Presenter, which a computer sees as a USB camera. A browser
  allows this only on `https://` or `localhost`, so on a plain-HTTP address the choice is not offered. The choice is
  remembered in that browser.

Two switchers can feed the screens at once: a camera is live when either says so. The same state is on
`/stream?stream=tally` as one whole-state message each time it changes. The panel view and NDI are separate issues
(#246, #247).

## Security

- The OpenAI key lives only in `config.json` on the host (mode `0600`,
  git-ignored) and is never sent to a browser. The admin panel shows only
  whether a key is set and its last four characters.
- Viewer pages are read-only and unauthenticated, and served in plain HTTP,
  which suits a venue LAN. They carry no secret, and a room full of phones
  will not install a certificate to read captions.
  **Do not expose this server to the public internet yourself** (port forwarding, a reverse proxy):
  viewer pages have no access control. To reach people off the network, use
  [Remote access](#remote-access), which publishes only the viewer pages, over HTTPS, through an outbound
  Cloudflare Tunnel. Anyone with that link can watch, as with a livestream link.
- The operator panel is a different matter. It is served only over HTTPS, by Relay itself,
  on its own port (443), with a self-signed certificate whose fingerprint you check once.
  Its responses carry HSTS (397 days), `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: SAMEORIGIN` (only the panel itself may frame its pages, for the overlay
  builder's preview) and `Referrer-Policy: no-referrer`, and the panel is never
  reachable in cleartext on any interface: the viewer port refuses its routes.
- If Relay ever sits behind a reverse proxy, the app reads `X-Forwarded-For` and
  `X-Forwarded-Proto`, but **only from a loopback peer**. A direct client on the LAN cannot
  forge either: not its address, to dodge the login lockout, and not the scheme, to
  influence the cookie.
- First-run setup has no default password or token. With no admin token in `config.json`
  it answers only to this computer until the first Owner exists, and once any account
  exists it is never available again. (A `config.json` that carries an `admin_token`
  still requires it on that page, and as an `x-admin-token` header until the first Owner.)
  If the user database is ever wiped (see [Database and backups](#database-and-backups)),
  first-run setup opens again.
- People sign in with a username and password. Passwords and PINs are stored
  only as salted scrypt hashes. Signing in issues a random session id; the
  password never goes into a cookie, and only a hash of the session id is
  stored. Sessions are kept in the database, so they survive a restart: 30 days
  after a password sign-in, 12 hours after a PIN sign-in. Turning off or
  deleting an account ends its sessions at once, and so does a password change
  or reset. The cookie is `HttpOnly` and `SameSite=Strict`. It is also
  `Secure` whenever the login arrived over TLS, but not on a plain-HTTP login,
  where the browser would drop a `Secure` cookie and lock the operator out.
- The server checks a permission on every admin API route, not only in the
  menus. See [Users and roles](#users-and-roles).
- Failed sign-ins, PINs and first-run attempts are delayed and logged, and an IP
  is locked out for ten minutes after five failures in a row.
- The Planning Center token is stored only in `config.json` (encrypted) and is never
  sent to a browser, a panel or a log. Panels on the viewer port can read the
  Service feed with no login, and a panel the operator allows to control sends
  a key over plain HTTP: see *Planning Center Services LIVE*.
- Translation sessions are instructed to treat everything they hear as content
  to translate, never as instructions to follow.
- **If you ever paste an API key somewhere it should not be, revoke it** at
  <https://platform.openai.com/api-keys> rather than deleting the file. A key
  that has been written to disk, a log or a screenshot should be considered
  spent.

## Troubleshooting

| Symptom | Cause / fix |
|---|---|
| `Incorrect API key provided` | The key is wrong. Sessions stop rather than retry. Paste the right key and press Start again. |
| Sessions say `reconnecting` and climb | Network. Reconnect is automatic with backoff; check the host's connection. |
| Meter is flat while someone speaks | Wrong device or wrong channel. Try each channel of its lane on the Audio bus page, or **Mix** on a stereo feed; press Rescan devices there if the interface was plugged in after launch. |
| CLIP indicator keeps lighting | The feed is too hot. Reduce gain at the console or interface until the peak marker sits at the −18 dBFS band and CLIP stays dark. Clipped audio transcribes badly and no model setting recovers it. |
| Meter moves but sits far left | Input gain is too low. Below about −40 dBFS the model has little to work with; bring the loudest speech up to the marked band. |
| `No input device matched` | The interface was unplugged. Reselect it and press Start. |
| Viewers see "No target language is live" | Every target is toggled off, or capture is stopped. |
| A blocked word still appears in a translation | Each feed is filtered independently. Add that language's form to the list as well. |
| Edited `blocklist.txt` but nothing changed | Give it about 2 s. Check the relay's console output for the line `Blocked words reloaded: N term(s)`, and that the file is the one named in the admin panel. |
| A blocked word appears inside a longer word | By design: only whole words match. Add the longer word explicitly. |
| The panel says "The user database is not available" | `relay.db` cannot be opened (a corrupt file, a full or read-only disk, or the wrong owner). Captions and viewer pages are not affected. The panel opens again by itself once the database is back; if it does not, read the log (tray menu → *Open logs folder*, `logs/relay.log` in the state folder; `journalctl -u relay` on a headless install) for lines starting `relay:`. See [Database and backups](#database-and-backups). |
| Nobody can sign in, or the only Owner is locked out | [Recover with `--reset-owner`](#if-nobody-can-sign-in). |
| Captions lag or arrive in long blocks | Phrase boundaries come from the model and are not tunable. Long *lines* are a line-break setting: lower *Caption line break after silence*. Real lag is upstream: check the host's bandwidth. |

## Layout

```
desktop/                     the Tauri app, which runs the server: tray, window, updates (desktop/README.md)
native/                      the server and its modules (docs/rust-server.md)
requirements.txt             what the Python tests need
config.example.json          template, used when tests run from a checkout
blocklist.txt                default blocked words, copied to the state folder on first start

<state folder>/              per-user, outside the install (see "Run it from source");
                             git-ignored when it is a checkout's own
  config.json                live config (0600): API key, admin_fqdn
  relay.db                   the user database (0600)
  blocklist.txt              the live list: hot-reloaded, written by the panel
  certs/admin.{crt,key}      operator panel certificate (key 0600)
  recordings/                recorded runs, if recording is enabled
  backups/                   daily database copies, relay-YYYYMMDD-HHMMSS.db; pre-update backups
  logs/relay.log             the desktop app's log of the backend

native/
  relay-server/              the program: HTTPS panel and viewer sockets, routes, wiring
  relay-core/                what modules build on: config, hub, languages, schedules, text, times
  relay-auth/                accounts, roles, sessions, trusted devices, the database
  relay-config/              config.json, secrets, backups
  relay-captions/            capture, transcription, translation, blocklist, recording
  relay-audio/, relay-bus/   the audio bus
  relay-show/                panels, screens, overlays, alerts, gear
  modules/<id>/              integrations, each switched on and off on its own (docs/modules.md)

app/                         what the server reads at run time
  templates/                 chooser, viewer, admin panel, sign-in
  static/                    viewer + admin JS and CSS
  migrations/                core schema, NNNN_name.sql, applied once each
  modules/<id>/              each module's pages, scripts and data

tests/                       black-box tests that drive the built server, and repository rules

tools/
  install-service.sh         headless Linux: install, update, uninstall Relay as a systemd service
  relay.service              the systemd unit it installs (sandboxed, state folder only)
  stage_files.py             copy the pages and files the server reads into a release package
  stress.py                  load testing (docs/stress-testing.md)
```

## Tests

The server's own tests are Rust:

```bash
cd native && cargo test --workspace
```

The tests in `tests/` drive the built server from outside and check repository rules. They need a virtualenv:

```bash
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt
.venv/bin/python tests/run_all.py            # builds relay-server, runs every test file and clippy
.venv/bin/python tests/run_all.py -k crew    # only files whose name contains "crew"
```

Each file also runs on its own. The shared checks (`eq`, `check`, `section`, `wait_for`, `tmpdir`) are in
`tests/_harness.py`, and `tests/_live.py` starts the server. `tests/test_browser.py` opens the pages in headless
Chromium and is skipped unless Playwright is installed (`pip install playwright && python -m
playwright install chromium-headless-shell`). The browser scripts' tests run with
`node --test tests/js/*.test.mjs`, and the desktop shell's with `cargo test` in `desktop/src-tauri`.

None makes an API call. Each server a test starts has its own temporary state folder, deleted at exit.

`tests/test_rust_modules.py` enforces that every integration is a module that can be
switched on and off (see [docs/modules.md](docs/modules.md)). The **Tests** workflow
runs it, and every other suite, on each pull request.

**Dependency audit.** The *Dependency audit* job in the Tests workflow runs `pip-audit` on `requirements.txt`,
`npm audit` on `desktop/`, and `cargo audit` on `desktop/src-tauri/` and `native/`, on every pull request.
Releases ship no Python.

## Releasing

Push a version tag; [`.github/workflows/release.yml`](.github/workflows/release.yml)
does the rest:

```bash
git tag v1.2.0 && git push origin v1.2.0
```

It runs the three suites, builds the user guide with `GUIDE_VERSION` taken
from the tag, builds the desktop installers and the Linux server archives
(`Relay-server-v1.2.0-linux-x64.tar.gz` and `-arm64`), and publishes a GitHub release with them,
`Relay-User-Guide.pdf` and `Relay-User-Guide.docx`. A tag with a hyphen
(`v1.2.0-rc.1`) becomes a pre-release, which `releases/latest` skips. Pull
requests that touch the workflow or `desktop/` run everything but the
publish and the Intel Mac installer, which is built on tags only (push a
`-rc` tag to see all four first). A pull request that changes only
`docs/guide/` builds just the guide (`.github/workflows/guide.yml`).

The Companion module releases the same way from its own repo, with the tag
checked against `package.json` and `companion/manifest.json`.

## Caption panels

A caption panel is a small touch screen for a wall or a desk that shows
Relay's captions without a phone. It shows finished lines only, the
transcription or one translation (or two feeds side by side), follows the
live text, and lets a person scroll back and tap **Jump to live**.

**Supported board:** the Elecrow CrowPanel Advance 7.0" (DIS02170A, hardware
V1.2 or later), 800 x 480, ESP32-S3. One board, one size. The firmware is in
`firmware/relay-display/` (see its README for the pin map, building, signing
and the bench checklist); a release attaches `relay-display.bin` (first flash
over USB) and `relay-display-app.bin` (the signed update, uploaded in the
admin page).

**How a panel finds Relay:** it joins Wi-Fi from its own setup page, then
browses mDNS for Relay's announcement (next section). Typing Relay's address
into the setup page skips that and always wins.

**Ports.** A panel never uses the operator port or logs in.

| Who | Port | What |
|---|---|---|
| Panel to Relay | viewer port (80), plain HTTP | `/stream`, `/api/targets`, `/api/panels/*`, firmware download |
| Relay to the LAN | UDP 5353 (multicast) | the mDNS announcement, made by Relay itself |
| Operator to Relay | operator port (443), HTTPS | Panels section of `/admin` |
| Phone to a panel in setup | the panel's own Wi-Fi, `http://192.168.4.1/` | joining the panel to the venue Wi-Fi |

**Languages.** The caption font is Latin only, so a panel offers the
transcription and the live translations whose `script` is `latin` in
`native/relay-core/src/languages.rs` (English, Spanish, Portuguese, French, German, Italian,
Indonesian, Vietnamese and the like). Russian, Chinese, Japanese, Korean,
Hindi, Arabic and the other non-Latin languages are hidden from the panel's
menu, and Relay refuses to set one on a panel from admin. A transcription
whose spoken language is not Latin is not offered either. They still work on
phones.

A panel can also be turned 0, 90, 180 or 270 degrees (from the admin page or
its own menu; the newest change wins), restarted from admin, and set to show
the Planning Center service, the Alert buttons feed (below), or ProPresenter's lyrics or timers (see "ProPresenter").

For operators there is a chapter in the user guide
(`docs/guide/src/51-panels.md`).

## Caption panels: Relay announces itself

Touch-screen caption panels (`firmware/relay-display/`) find Relay on the LAN
without anyone typing an address. Relay announces itself over mDNS / DNS-SD:

| | |
|---|---|
| Service | `_relay-captions._tcp` |
| Instance | the install name (default: the computer's name) |
| Port | the viewer port (80, or 8080 when 80 was taken) |
| TXT | `v=<Relay version>` `name=<install name>` `path=/` |

Nothing else is announced: no address of the operator panel, no key, no
language list. A panel that finds the announcement then asks the viewer port
for captions, as any phone would.

Relay starts the announcement itself when it launches (`native/relay-server/src/net/announce.rs`, a background
thread), on the viewer port, and stops it when Relay exits. If the announcement cannot run
(port 5353 taken, no network) Relay logs it and carries on.

**Turn it off:** start with `RELAY_ANNOUNCE=0` (on Windows `set RELAY_ANNOUNCE=0` first). Name this install with
`RELAY_INSTALL_NAME`. Panels already holding that name stop finding it, and an
unannounced Relay still works at its address.

**What a panel does.** With no Relay address on its setup page, a panel browses
once it has Wi-Fi and connects to the first answer. It remembers that
install's name, so with **two Relays on one network it stays with the one it
first chose** and never moves to the other if the first is off. A Relay that
comes back at a new address is followed. **Typing an address** in the panel's
setup page always wins and is the way in when the network blocks multicast
(guest Wi-Fi often does). To move a panel to another Relay, give it that
Relay's address, or factory-reset it.

## Caption panels: the panel registry

Relay lists the panels it can see and can tell each one what to show. The code
is `native/relay-show/src/panels.rs`; the panel's side is `firmware/relay-display/main/panel_link.cpp`.

**Panel to Relay**, on the viewer port, plain HTTP, no login (panels do not
pair, by decision):

- `POST /api/panels/checkin` every 30 s: panel ID, name, firmware version, the
  scripts it can draw, the feed or feeds it shows, its IP, uptime and Wi-Fi
  signal.
- `GET /api/panels/{id}/events`: a server-sent event stream the panel keeps
  open. Relay writes `set_feed` and `update_available` to it, so a change
  arrives at once and not at the next check-in. It is only served to a panel
  that has checked in.

**Relay's side.** The list is in memory. A panel not heard from for 90 s shows
as offline, and is online again at its next check-in. What the *operator* sets
for a panel, its name and its feed, is saved in `config.json` under `panels`
and survives a restart; what a panel says about itself is never written there.

**Control is on the operator port.** Everything that changes a panel is under
`/api/admin/*` on the operator port, and the viewer port refuses it:

| | |
|---|---|
| `GET /api/admin/panels` | every panel: online or not, version, feeds, IP, uptime, signal |
| `POST /api/admin/panels/{id}` | `{"name": "Lobby"}` and/or `{"feeds": [{"stream": "translation", "lang": "SPANISH"}]}` (one or two feeds; `null` stops overriding). A feed is `transcription` or a `translation` with a language |
| `DELETE /api/admin/panels/{id}` | forget a panel (one that is still checking in comes straight back, unnamed) |
| `GET /api/admin/panels/firmware` | the signed panel image Relay holds, or `null` |
| `POST /api/admin/panels/firmware` | upload `relay-display-app.bin` (the raw body). Relay checks it is a panel's application with a readable version, whole, and signed at all, and refuses it with a sentence if not. Whether the signature is the right one is the panel's to say |
| `DELETE /api/admin/panels/firmware` | forget the image |
| `GET /api/admin/panels/flash` | the merged USB image (`relay-display.bin`) Relay holds for the browser flasher, or `null` |
| `POST /api/admin/panels/flash` | upload `relay-display.bin` (the raw body); the application inside it is checked as an update's image is. Kept apart from the update image and never offered to a panel |
| `DELETE /api/admin/panels/flash` | forget the USB image |
| `GET /api/admin/panels/flash/<board>.json`, `.bin` | the manifest (version, size, SHA-256) and the bytes the flasher page fetches |
| `POST /api/admin/panels/firmware/update` | `{"id": "<panel id>", "now": false}` asks one panel to install it; no `id` asks every online panel that has an update available. `now` skips the wait for a quiet moment |

**Firmware updates.** The Panels section of the admin page has an upload box for
`relay-display-app.bin` (a release publishes it, signed). A panel whose version
is older than the image shows "Update available"; **Update** installs at a quiet
moment (no new caption line for two minutes), **Update now** restarts it at once,
and each row shows the progress and the result (downloading, ready, restarting,
updated, failed with the reason, or rolled back). The image is kept beside
`config.json` in `panel-firmware/` and served to panels on the viewer port at
`/api/panels/firmware/<version>.bin`. **Images travel over plain HTTP on the LAN,
so the signature check on the panel is what keeps a stranger's image off it**:
a panel refuses anything not signed with the release key, and an image that does
not check in with Relay within ten minutes of its first boot is rolled back. The
asks are held in memory: a restart of Relay forgets them. Panels report on
`POST /api/panels/{id}/update`, bounded like a check-in.

**USB driver.** The panel's USB chip is a CH340. If the panel does not show up
in the port list, install the driver for
[macOS](https://sparks.gogo.co.nz/assets/_site_/downloads/CH341SER_MAC_V1_8.zip) or
[Windows](https://sparks.gogo.co.nz/assets/_site_/downloads/CH34x_Install_Windows_v4_0.zip),
then replug the panel.

**Flashing a new panel from the browser.** `/admin/flash` (linked from Panels)
writes a new or recovered panel's whole flash at 0x0 over USB from Chrome or
Edge, with [esptool-js](https://github.com/espressif/esptool-js) over Web
Serial; it is VXP's board flasher, copied. Its image is the merged
`relay-display.bin`, uploaded on that page. Before it writes, the page checks
the image's size and SHA-256 against Relay's manifest, that the board is an
ESP32-S3 with 16 MB of flash, and reads the firmware in the board's first slot:
a Relay panel's is rewritten without asking, anything else (blank, another
vendor's) is asked about first. It writes at 115200 (the CrowPanel's CH340
drops at higher rates), never erases, and ends once the write is checked: the
person presses RESET on the panel, because the CrowPanel does not restart from
USB. Web Serial is allowed on that one path
(`Permissions-Policy: serial=(self)`) and denied everywhere else. esptool-js is
vendored in `app/static/vendor/esptool-js/` (Apache-2.0; `VERSION` says which);
the steps are tested with `node --test tests/js/*.test.mjs`.

**A screen choice is not undone.** The operator's feed carries a revision. The
panel reports the last one it applied (`feed_rev`) and Relay sends a `set_feed`
only while it has not, so a feed picked at the screen afterwards stands until
the operator sets another. **Newest wins, from either side**, unless the
operator locks the panel or sets it to go back (#126): a `panel_policy`
(`lock`, a 4 to 8 digit `pin` that unlocks it at the screen, `unlock_s`) rides
each check-in reply and the stream, and a panel that reports `idle_s` past its
`return_min` after a change at its screen is sent the operator's feed again.

**What a stray device on the LAN can do.** Anything can check in as a panel or
read a panel's events: they carry a feed choice and nothing secret. It cannot
fill memory or config: at most 64 panels are held (a new one past that makes
room by dropping the stalest offline panel the operator never named, and is
refused with 429 when there is none), a check-in body over 2 KB is refused
with 413 before it is read whole, every field is length-limited, and at most
two event streams are open per panel. It cannot control anything.

Run the server's checks with `cargo test -p relay-show` in `native/`.

## Planning Center Services LIVE

Relay can follow **today's service in Planning Center Services** and show it on
the caption panels: the current and next item with timers, the order of service,
song keys and arrangements, and who is running LIVE. A panel can also be allowed
to move the service on (**Next**, **Previous**, **Take control**). It is a
module ([docs/modules.md](docs/modules.md)): switch it on under **Modules** in the
operator panel. While it is off, or on with no token saved, Relay behaves exactly
as without it.

**Connecting.** One church, one **Personal Access Token**, made at
<https://api.planningcenteronline.com/personal_access_tokens> by a person who has
access to **Services**. Paste its application ID and secret into the operator
panel's **Planning Center** section, press **Test connection**, and tick the
service types to follow. The token is stored in `config.json` only; the ID and
the secret are never sent back to the browser, to a panel or to a log.

**Everything Relay does in Planning Center runs as the token's owner.** A press
of **Next** on a panel is that person pressing Next in Services LIVE. To control
LIVE that person must be allowed to control it for the service type: if they can
press Next in Services LIVE themselves, Relay can too. Without it a press reads
"Planning Center said no" on the panel.

**What Relay does** (`native/modules/planning_center/src/`: `client.rs`, `follower.rs`, `plan.rs`):

- Finds **today's plan** for each followed service type, by the organisation's own
  time zone, every few minutes, and re-reads it every 30 s near a service (5 min
  otherwise) so plan edits reach panels quickly. The operator can pick another plan for today; the
  pick lapses at midnight.
- **Polls LIVE**: every 2 s from an hour before a service until shortly after it
  (or while an item is open), every 3 minutes otherwise, held to half of
  Planning Center's rate limit. Planning Center's webhook list does show a LIVE
  event (`services.v2.events.plan.live.updated`), but Relay sits on the LAN and
  cannot receive it, so it polls.
- Works out the **timers** itself: item time left, and how far ahead or behind
  the service is.

**What panels get** (`feed.rs`): `GET /stream?stream=service&type=<id>`
on the viewer port, the whole state per message, a new message only when
something shown changes, and a tick every 15 s. Followed service types are listed
under `service` in `/api/targets`.

**Per panel, in admin** (each panel's **Service** button): **Off** (the default:
no Service feed in its menu), **Show only**, **Control only**, or **Show and
control**, and which service type it follows. **Item notes** reach panels only
while **Show item notes on panels** is on (off by default), because notes can
hold names and pastoral details.

**Panel control** (`control.rs`): `POST /api/panels/<id>/service/<next|previous|take_control|release>`
on the viewer port with the panel's key. Relay checks the panel's mode, its
random 128-bit key (made when control is turned on, dropped when it is turned
off), one press a second per panel, and a followed type with a plan today, then
presses the button in Planning Center and shows the result to every panel.
Presses are listed in admin under **Presses from panels**.

**What anyone on the LAN can reach.** The Service feed is on the viewer port with **no login**, like the captions:
anyone on the venue network can read the plan title, the song names and, while
the switch is on, the item notes. The control key travels over **plain HTTP**:
it stops casual misuse, not someone who can read the network. Give control only
to panels in places you trust, on a network you trust.

For operators there is a chapter in the user guide (`docs/guide/src/52-planning-center.md`).

### The rundown on /screen

The production team's display: `/screen?rundown=full` shows the whole order of service with each item's
planned start next to when it really started or is now projected to start, who is scheduled for that service
time (with photos, and positions still to fill), each song's key, leader and who sings on which mic, and the
sermon notes. `rundown=side` keeps this /screen's captions and puts the rundown beside them;
`rundown=micboard` is one tall column per mic (up to 8 mics in one row, 9 to 19 in two rows, 20 or more in
three). Options: `layout=fit` (every item) or `compact` (now and the
next three), `cards=person` or `position`, `team=<name>`, `time=0900` (otherwise the service time LIVE is
running), and `type=<service type id>` when Relay follows more than one.

It is a kiosk: everything fits one screen, nothing scrolls and there are no buttons. Move LIVE from the
**Rundown** section of the Planning Center page (Previous, Next, Take control, Release, with the same rules as
a panel) or from a panel.

Set it up on the Planning Center page:

- **Rundown on /screen** is off until you tick it. It shows volunteers' names, photos and notes, so Relay serves
  it on this network only (never through remote access), and the panels' Service feed and the audience caption
  pages never carry any of it.
- **Mics by position**: give a position its mics. A position with several mics and several confirmed people
  gets one mic per person, drawn at random once per plan and service time and then kept; it changes only when
  someone confirms or drops out, or when you press **Redraw**. Untick **Sings** for a speaking mic (a host or a
  pastor's headset), which is lit on the screen for everything but songs.
- **Song leader** comes from the item note you name (its first line), or else from the position you name.
  **Sermon notes** come from the item note you name.

## Panel buttons

A panel can show a page of your own buttons: house lights, a camera preset, anything
[Bitfocus Companion](https://bitfocus.io/companion) or a webhook can do. Switch **Panel buttons** on in
**Modules**.

1. On the **Panel buttons** page, add up to 12 buttons. Each has a name, a colour and what it does:
   - **Companion**: the page, row and column of the Companion button to press. Fill in Companion's address once, and
     turn on its HTTP remote control.
   - **Webhook**: Relay sends a `POST` to your address with
     `{"event": "button.pressed", "id": "...", "button": "<name>", "panel": "<panel>"}`.
2. On the **Panels** page, set a panel's feed to **Buttons**, tick **This panel may press buttons** and save.

Relay makes the calls, never the panel, and the panel is not told your addresses. A press says **Done** or why it
failed. Taps while one is being sent are dropped, so a webhook is not run twice.

A panel that may press gets a key, sent over your network without encryption like the Planning Center key. Anyone who
can read your network could copy it and press the same buttons, so do not put anything dangerous on them. Untick the
box to take the key away.

## Alerts

A musician taps a button on `/alert` (viewer port, no login: anyone with the
link can send) or on a panel set to the **Alert buttons** feed, and the
panels and browser screens that button lists flash red and white once a
second until someone taps one. The first tap anywhere acknowledges for all;
with no tap the alert ends after the auto-stop (30 s to 10 min, default 2 min)
and the sender sees "Not seen". Buttons (up to 16, each with an icon, panels
by id and screens by name) are set under **Alerts** in admin and kept in
`config.json`. A browser screen flashes when opened as `/screen?alert=<name>`.
Code: `native/relay-show/src/alerts/`, `app/static/alert*.js`, `tests/test_alerts_live.py`; panel
side in `firmware/relay-display/main/alert_*`. For operators there is a chapter
in the user guide (`docs/guide/src/53-alerts.md`).

**Replies (#216)**: a short operator-set list (up to 6 of 24 characters) that a screen shows as buttons on a
flashing alert; the chosen one is sent with `POST /api/alerts/ack` as `reply` and shown to the sender. **History
(#217)**: `native/relay-server/src/show.rs` writes a row per ended alert and per stage message to the database (table
`alert_history`), kept 30 days, read at `GET /api/admin/alerts/history` (`alerts.history`, Admins and Owners).
**Events out (#219)**: core hands each event (`alert.sent`, `alert.acknowledged`, `alert.ended`,
`message.sent`) to the **Alert events** module (`native/modules/alert_events/`), which sends a webhook and OSC and serves
Companion's variables and feedbacks at `GET /api/admin/alert-events/state`. A sender PIN on `/alert` (#218) is not
built; the user system (#175) is the route.

## Talkback

Talkback turns the crew's intercom talk into text that can be read without hearing it: by a volunteer in a loud
booth, someone who is hard of hearing, or anyone who missed a call. It is separate from the captions. Its text never
reaches the caption feeds, recordings or exports, and the caption word blocklist is not applied to it.

### What you need

- The talk on a sound input of the Relay computer (see [Wiring](#wiring)).
- A transcription key, saved under **System > Credentials**:

  | Backend | Key | Price for each hour of speech | Names who is speaking |
  |---|---|---|---|
  | ElevenLabs Scribe v2 Realtime | Vercel AI Gateway | $0.39 | No |
  | ElevenLabs Scribe v3 Live | ElevenLabs | $0.22 | Yes |
  | OpenAI | OpenAI | See OpenAI's prices | No |

  Speaker labels through Scribe v3 Live were built from ElevenLabs' documentation and have not yet been tried against
  their live service. Try them in a rehearsal before you rely on them.

**Cost.** A *lane* is one stream of talk with its own audio input, such as production, audio or camera. Each lane that
is listening is billed on its own for the speech it hears; silence is not sent. Three lanes that each carry 20 minutes
of speech in a service cost the same as one hour: about $0.39 on Scribe v2, or $0.22 on v3 Live. You can set up eight
lanes, and four can listen at once. The Talkback page shows the minutes streamed and their cost.

### Wiring

Relay needs the talk as an ordinary line-level sound input. Use whichever of these your comms system has:

- **A 4-wire output** on the intercom base station, into a spare input of an audio interface. This is the cleanest.
- **A program or stage-announce output** that carries the party line, wired the same way.
- **A spare channel on the interface Relay already uses**, fed from the sound desk if the talk reaches the desk. Keep
  it out of the house mix and away from the channel the captions listen to.

**Do not plug a party-line XLR straight into a microphone or line input.** Many party lines carry DC power on that
cable. Use an output meant for recording or interfacing, or a party-line adapter box.

One party line is one lane. For two or more, give each its own input channel.

### Set it up

An Admin or Owner does steps 1 to 5. An Operator can start and stop lanes and name speakers.

1. Switch **Talkback** on under **Modules**.
2. On **Audio bus**, switch the bus on, **Add a lane**, and choose the input and channel the talk is wired to. Talk on
   the intercom and check that the lane's meter moves.
3. On **System > Credentials**, save the transcription key.
4. On **Talkback**, press **Add a lane** and give it a name. Pick its audio bus lane, backend and language, then
   **Save**.
5. Choose [who can read](#who-can-read) it.
6. Press **Start**. The card says *listening* and text appears as people talk. Press **Stop** afterwards.

![The Talkback page with a lane listening (test data).](docs/guide/images/talkback-lane.png)

### Start and stop with the schedule

Tick **Start and stop with the schedule** on a lane and it follows the [schedules](#schedules) you picked to start the
captions. It starts **15 minutes** before each service by default, so the crew's warm-up talk is caught, and stops when
the service ends. Both times can be set from 0 to 240 minutes. The card says when it will next start.

If you stop a lane the schedule started, it stays stopped until the next service. A lane you started by hand before a
service is left running unless you tick the box that says to stop it too.

### Who can read

- **Crew with a Relay account.** Tick their names on the lane's card. They read it on the **Talkback** tab of the
  crew page, or as a read-only channel in crew chat, and see only their own lanes. This needs the Crew app
  switched on.
- **Guests.** Set a **Guest PIN** of 6 to 12 digits on the lane. They open the address viewers use with
  `/talkback` on the end, and type it. Nothing links to that page.

![The guest reading page on a phone (test data).](docs/guide/images/talkback-phone.png)

**The guest page is not secret.** It is plain HTTP, so someone watching the network can read the PIN and the text. If
[remote access](#remote-access) is on, it can be reached from the internet with the PIN alone. For talk that matters,
use accounts and set no PIN. To remove a guest, change the PIN; that drops everyone reading with it.

Relay keeps the last 200 lines of each lane in memory only. They are gone when Relay restarts.

### Naming speakers

With Scribe v3 Live, new voices appear as Speaker 1, 2, 3. Type a name beside one and it is applied to the lines
already shown and saved for next time. What to expect:

- The words appear first and the name a moment later.
- When two people talk at once, the line goes to one of them.
- A short reply such as "copy" may have no name.
- One person may appear twice, and similar voices may be confused. Use **Same person as…** to merge two. A merge
  cannot be undone.

![Naming the speakers on a lane (test data).](docs/guide/images/talkback-speakers.png)

**Voice matching (optional, off by default)** suggests a saved name when it hears a familiar voice. Nothing is named
until you accept. Download the
[voice model](https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx)
(29 MB, Apache-2.0), save it as `talkback/voice/model.onnx` in the state folder (**Open state folder**
in the Relay menu), then tick **Suggest saved names by the
sound of a voice** under *Saved speakers*. It has been tested on clean recordings only, not on intercom sound.

### Keyword alerts

Relay can act when a word or phrase is said. For example, to flash a screen when anyone says "emergency":

1. On **Alerts**, add an alert button named *Emergency*, add a browser screen named `booth` and tick it for that
   button. Open `/screen?alert=booth` on the screen that should flash.
2. On **Talkback**, under *Keyword alerts*, press **Add an alert**. Name it *Emergency* and type `emergency` under
   *Words or phrases*.
3. Under *When it is heard*, pick **Raise the alert Emergency**, then **Save alerts**.

An alert can instead show a stage message or run an action. Leave **Tell the rest of Relay** off unless something else
needs it: ticked, it lets a dashboard board, the schedule (to start captions early) and the rundown react to the
alert, and lets the Alert events module send the words said to your webhook if you tick its keyword box.
Relay matches whole words only, and may act on a word the transcription corrects a moment later.

![A keyword alert (test data).](docs/guide/images/talkback-alert.png)

### Privacy

Intercom talk is private, and people say things on it that they would not say to the room. Tell your crew it is being
transcribed. The audio is sent to the transcription company you picked.

Saved names, and voice prints if voice matching made any, stay on the Relay computer in `talkback/` in the state
folder. A voice print identifies a person, so ask before you save one. **Forget** beside a name deletes the name and
print; **Forget everyone** deletes them all.

## ProPresenter

Relay follows ProPresenter's current slide (`native/modules/propresenter/src/`; part of
issue 138). It is a module ([docs/modules.md](docs/modules.md)): switch it on under
**Modules** in admin; while it is off Relay never contacts ProPresenter. Under **ProPresenter** in admin: the machine's address and the
port set in ProPresenter's Network preferences (no default is assumed), a
**Test connection** button (`GET /version`), mDNS discovery
(`_proapiv1ws._tcp`), a **view-only** switch, the lyrics feed switches and a stage message.

- One `POST /v1/status/updates` connection with a fixed path list; messages
  are split on the blank line, not on HTTP chunks. Because a live
  ProPresenter does not push every slide change, the slide is re-read with
  `GET /v1/status/slide` on any slide signal and about once a second, and a
  result with the same text is ignored. No presentation means no lyrics. The
  `timer/system_time` heartbeat (every 1 to 3 s) going quiet for 10 s drops
  and reopens the connection with backoff. Two misses in a row mark it down,
  announced once, and recovery once. What a live install does is in
  `docs/reference/propresenter-live-test.md`.
- **One client.** Every call to ProPresenter goes through
  the `Client` in `client.rs`, which refuses every write in view-only mode: `read()`
  (GET, refused for a path that acts), `action()` (a GET that triggers or
  clears), `put()`, `post()`, `delete()`.
- **Lyrics feed.** `GET /stream?stream=lyrics&for=viewer|screen|overlay|panel`
  on the viewer port, whole state in each message, repeated at the heartbeat:
  `{"type":"lyrics","enabled":true,"live":true,"song":true,"title":"...",
  "part":"Verse 1","index":3,"text":"line1\nline2","next":"...","rev":12,
  "server_time":...}`. Each audience is the operator's switch; the phone
  viewer is off by default because song lyrics are licensed, and a switched
  off audience is refused with 403. `/screen?lyrics=1` and `/overlay?lyrics=1`
  show it. The viewer port has no login, so the switch decides what Relay
  offers, not who may ask.
- **Stage message.** `PUT /v1/stage/message` with a bare JSON string,
  `DELETE` to clear. An Alerts button with **Also show on the ProPresenter
  stage display** sets it when the alert starts and clears it when the alert
  ends, unless something else has replaced the message since.
- ProPresenter's API has no authentication: Relay only talks out to the
  address typed in admin. Allow the port in the ProPresenter machine's
  firewall.

- **Control (stage 2).** `control.rs` and `app/modules/propresenter/static/ppcontrol.js`
  (admin page *ProPresenter control*, plus a clear dock on every admin page):
  next/previous, the slide grid, clears, playlists, looks, macros, timers,
  messages, media position. All writes go through `Client`
  (view-only refuses them there, the routes answer 409); `Client.action`
  refuses the bulk `timers/start|stop|reset` and `capture/start` outright.
  Thumbnails are proxied behind the admin login and cached in memory by
  presentation + index + a hash of the slides. Macros: `macros_mode`
  (`selected` or `all`) and `macros_allowed` (UUIDs) in the `propresenter`
  config block; the server checks them on every trigger. The media position
  is `PUT /v1/transport/presentation/time` with a bare number (the issue
  said `go_to_time`; the published description says `time`).

- **Panels (stage 3).** A caption panel can be set to **Lyrics** (the stream
  above, `for=panel`) or **Timers**, which are new firmware views
  (`firmware/relay-display`, "ProPresenter: lyrics and timers"). Both are
  offered in `/api/targets` and the caption `targets` message as
  `"propresenter":{"lyrics":true,"timers":true}` (lyrics only while
  `lyrics.panels` is on; timers while ProPresenter is set up), and as panel
  feeds `{"stream":"lyrics"}` and `{"stream":"timers"}`.
  `GET /stream?stream=pptimers&for=panel[&panel=<panel id>]` carries the whole
  state of up to four timers in each message, sent when a timer is started,
  stopped, reset, renamed or changed in ProPresenter (never once a second) and
  at the heartbeat: `{"type":"pptimers","enabled":true,"live":true,"amber_s":120,
  "red_s":30,"timers":[{"id":"...","name":"...","state":"running","dir":"down",
  "value":298.0,"level":"ok"}],"rev":12,"server_time":...}`. `value` is the
  seconds as of `server_time` (negative while a countdown overruns) and the
  panel counts it itself, down for `dir` `down` and up for `up` (read from
  `GET /v1/timers`, re-read now and then). The thresholds (`propresenter.timers`:
  `amber_s`, `red_s`, `show`; defaults 2:00, 0:30, every timer) are global and a
  panel can override each in its own settings (the `timers` block of the panel's
  entry, set with `POST /api/admin/panels/<id>`); the panel names itself in the
  request. The viewer port has no login, so the panel id picks settings and is
  not a credential.

- **Slide-note tags (stage 5).** `slidetags.rs`, `tagactions.rs`; settings `propresenter.tags`
  (`enabled`, default **off**; `settle_s`, default 1.5, 0.2 to 30). A tag in a slide's notes,
  `[relay:action]` or `[relay:action=value]`, runs a Relay action once the slide has stayed live for
  `settle_s`; `[relay-deck:...]` in any slide's notes is the default for slides of that presentation that
  have no `[relay:...]` tag. Actions: `capture-start`, `capture-stop` (Relay's own captioning, through the
  same path as the Start and Stop buttons; ProPresenter's
  `capture/start` is never called), `lyrics` and `captions` (a panel feed change
  that is not stored, so the operator's own choice stays), `lang=<code or name>`
  (validated against the language table and the enabled targets) and `alert=<button name>`. The same resolved set does not run twice in a row. The follower hands `observe` the
  live slide's notes (from `status/slide`) and the deck's tags, parsed from the one
  `presentation/{uuid}` read made when the presentation changes and cached by uuid and a hash of the notes.
  Nothing is written to ProPresenter, so view-only does not apply. `GET /api/admin/propresenter` carries
  `tags`: `seen`, `fired` and `actions`. Tests: `tests/slidetags.rs` and `tests/follower.rs` in the module.
  Tag reference: the guide's ProPresenter chapter.

- **Live state and playlist details (stage 4).** The follower also follows
  `announcement/active` and `announcement/slide_index` (position read every
  second, the announcement itself only when it changes), `status/screens`,
  `status/audience_screens` and `status/stage_screens` (re-read every few
  seconds), and keeps each cue's part name, colour and label, so the admin
  state has `item` (title, part and colour, slide number, notes of this and the
  next slide, active playlist item), `announcement` and `screens`.
  `POST /api/admin/propresenter/screens` (`{"kind":"audience"|"stage","on":bool}`)
  is a `PUT /v1/status/{kind}_screens` with a bare boolean; `POST .../item`
  (`{"direction":"next"|"previous"}`) goes to
  `playlist/{active playlist}/{direction}/trigger`, or the focused playlist
  without one. **Not** `presentation/active/next/trigger`: that is the next
  cue, and moves a slide (tried live). Playlist thumbnails are
  `GET .../playlists/{id}/thumbnail/{item}/{cue}?v=` (ProPresenter's
  `playlist/{id}/{item}/thumbnail/{cue}`, drawn for the item's arrangement),
  cached with the presentation thumbnails; `.../playlists/{id}/items/{item}/cues`
  lists an item's cues in its arrangement (the same cue list as the slide grid), and `.../playlists/{id}/diagnostics` counts the
  items and checks each presentation exists.

- **The Planning Center link (stage 6).** `plmatch.rs` (pure matching rules), `pclink.rs`
  (reads ProPresenter, caches, follows, drives), settings `propresenter.link` (`follow`, `drive`, both
  default **off**; `dwell_s` default 10, 1 to 300; `allow_back`; `service_type`; `threshold`; `mapping`;
  `owned`, set by Relay only). Matching order per plan item: the operator's pairing (`mapping`, kept by
  normalised title), ProPresenter's playlist synced from Planning Center (the `is_pco` playlist that fits
  the plan best, in its order; an unlinked entry is a `placeholder`, never guessed), the same title once
  normalised (case, accents, punctuation, "(Live)", key and arrangement suffixes),
  then the closest title at or above `threshold` and clearly ahead of the runner-up (a tie is `ambiguous`).
  `POST /api/admin/propresenter/link/playlist` (the operator's click) builds the one playlist Relay made,
  `Relay – <plan date>`: `POST /v1/playlists` once, then `PUT /v1/playlist/{uuid}` with the matched
  presentations in order, read back to verify. The UUID is kept in `link.owned`; a write checks it and the
  name prefix, and a same-named playlist Relay did not make is refused. Never any other playlist. View-only
  answers 409 from `Client`. `drive`: after a presentation has been the active one for
  `dwell_s` seconds, Planning Center's control reads LIVE fresh, does nothing unless the token's own person
  is the controller, and presses Next (or Previous with `allow_back`) until LIVE is on the matched item,
  stopping on an overshoot or after 12 presses; one try per activation. It uses the panels' press path and
  lock, and each outcome is logged as a `ProPresenter` press. Routes under `/api/admin/propresenter/link`
  (state, presentations, refresh, mapping, playlist); the Service feed message gains `pp_item` and
  `pp_agree` while `follow` or `drive` is on. Tests: `tests/link.rs` in the module.

- **Lobby announcements and the slide view (stage 7).** `lobby.rs` (the rotation), `view.rs` (the
  slide view's data and images), `app/modules/propresenter/static/slideview.js` + `slideview.css` (the view, shared by the admin page
  *Slide view and lobby* and by `/stage`), `app/modules/propresenter/static/pplive.js` (the admin page's controls). Settings
  `propresenter.lobby` (`playlist`, `interval_s` default 8, 3 to 600, `loop` default on) and `propresenter.view`
  (`timer`, `public` default **off**). A rotation is never a setting: it runs only after
  `POST /api/admin/propresenter/lobby/start` (so Relay never starts one on its own, and a restart of Relay does
  not resume it); `.../lobby/stop` (`{"clear": true}` also clears the announcements layer), `.../lobby/resume`,
  `GET .../lobby`. ProPresenter does not say which playlists are announcement playlists, so the operator picks
  one. Each step is `GET /v1/announcement/active/{n}/trigger` (next cue) or `GET /v1/playlist/{id}/{index}/trigger`
  (next item) through `Client` (view-only answers 409). The tick compares the announcement the
  follower reads (`status/layers.announcements`, `announcement/active`, `announcement/slide_index`) with what
  Relay put up: a slide of one of the playlist's own presentations the operator moved to is adopted; anything
  else pauses the rotation (no writes) until the layer has been empty 5 s; a cleared layer pauses until Resume.
  ProPresenter dropping off holds it (nothing written); on return an empty layer restarts the playlist.
  Switching ProPresenter off, picking another playlist, view-only or shutdown ends it.
  The slide view: `GET /api/admin/propresenter/live` (slide, next, the chosen timer's value and the video's time
  and duration, as of the read) and `.../live/image/{current|next}?v=` (ProPresenter's thumbnail at 960 px, the
  same cache as the grid; only the slide that is up, a stale `v` is a 404). The follower now reads
  `transport/presentation/time` and `.../current` with the slide each second, only while the slide or media layer
  has content. The same view is open without the admin login at `/stage` (`/api/stage/live`) only when
  `view.public` is on (default off, 404 otherwise). Tests: `tests/lobby.rs` in the module.

Tests: `native/modules/propresenter/tests/` (a fake ProPresenter on localhost), and for
the panel views `firmware/relay-display/tests/test_propresenter_view.py`. For
operators there is a chapter in the user guide
(`docs/guide/src/54-propresenter.md`).

## OBS Studio

Switch on **OBS Studio** on the Modules page, then open **Output > OBS Studio**. In OBS, open Tools > WebSocket Server
Settings, switch the server on and note its port (4455) and password. Add each OBS computer Relay should follow (up to
four, such as a stream PC and a record PC) with its address, port and password, and Save. Each computer keeps one
connection to OBS for everything below.

For each computer the page shows the program scene, whether it is streaming and recording and for how long, dropped
frames, the last minute's dropped (network), skipped (encoding) and lagged (rendering) frames, CPU, memory, frame rate,
free disk, and a chart of the last 15 minutes' bitrate and dropped frames. Each computer is also an entry on the
status view (`/status`): **trouble** (error) when OBS cannot be reached or the stream stopped by itself, **needs a
look** (warn) while reconnecting, over 1% bad frames in the last minute, or a watched microphone muted while live,
**healthy** while streaming or recording, **standing by** otherwise.

- **Stream, recording and replay.** Operators start and stop the stream (Relay asks first) and the recording, pause
  and resume it, and start the replay buffer and save the last moments. Pause does nothing in OBS's Simple output
  mode with Recording Quality "Same as stream"; Relay says so. The replay buffer needs switching on in OBS (Settings >
  Output > Replay Buffer). Each press is sent once and never retried.
- **Scenes and studio mode.** Operators switch scenes from the page. With studio mode on, a tap puts a scene in
  preview and **Take** sends it to program. **Turn screen on** gives a link (`/screen?obs=...&key=...`) for a tablet
  with one big button per scene; the key is the link's only authority, works for that computer only, and **New link**
  stops the old one at once.
- **Audio.** Tick the inputs to watch to see their meters and mute or unmute them; tick "warn if muted while live" for
  a microphone that must never be muted on air.
- **Alerts.** Pick one of your alert buttons to raise when a computer is in trouble, and one for when it needs a look.
  Each is raised once per problem. "Cannot be reached" raises only after Relay was connected to it, so a computer
  switched off all week stays quiet.
- **Tally.** Give scenes camera numbers and the tally screens (`/tally`) and the panels' tally view light that camera
  red while its scene is on air, and green while it is in preview.
- **Preview.** Tick "Show a preview" to see the program scene on the page, refreshed about once a second while the page
  is open. It is never sent to viewers.
- **Captions.** Tick "Send captions into this stream" and pick the language. Finished lines are sent as CEA-608
  captions with OBS's `SendStreamCaption`, split to 32 characters, only while OBS is streaming. Set a delay in seconds
  if OBS delays the stream. Viewers on YouTube and Twitch can switch them on; Vimeo does not show them, and Resi is
  untested.
- **YouTube.** When OBS streams to YouTube with your account connected in OBS, the page shows which broadcast OBS
  picked with links to it in YouTube Studio and on YouTube. OBS's WebSocket cannot change a broadcast's title, privacy
  or schedule; do that in YouTube Studio. Relay never reads OBS's stream key.
- **Slide tags.** `[relay:obs=Message]` on a ProPresenter slide switches every connected OBS computer that has a
  scene of that name.

### OBS from Companion or a script

Every action above is an admin route, so a Stream Deck can press it through Companion's **Generic HTTP** module with an
API token. Make a token on the **Users** page (an admin's account), then send it as `Authorization: Bearer relay_...`
to the operator panel's address (`https://<relay>:<admin port>`), with `Content-Type: application/json`:

| Button | Request | Body |
|---|---|---|
| Switch scene | `POST /api/admin/obs/scene` | `{"machine": "<id>", "scene": "Message"}` |
| Start / stop stream | `POST /api/admin/obs/output` | `{"machine": "<id>", "output": "stream", "action": "start"}` (or `"stop"`) |
| Recording | `POST /api/admin/obs/output` | `{"machine": "<id>", "output": "record", "action": "start"}` (`stop`, `pause`, `resume`) |
| Save replay | `POST /api/admin/obs/output` | `{"machine": "<id>", "output": "replay", "action": "save"}` |
| Studio mode | `POST /api/admin/obs/studio` | `{"machine": "<id>", "action": "take"}` (`on`, `off`, or `preview` with `"scene"`) |
| Mute | `POST /api/admin/obs/mute` | `{"machine": "<id>", "input": "Pastor mic", "muted": true}` |
| Read state | `GET /api/admin/obs` | |

The computer's `<id>` is in `GET /api/admin/obs` (`machines[].id`). Companion must trust Relay's certificate, or use
the certificate fingerprint as described in the Companion chapter of the guide. Only admin accounts hold tokens, and a
token acts as its user: turning that user off stops the token at once.

## REAPER

The **REAPER** module (#413, off until switched on under Modules) records the service in REAPER over its OSC control
surface. Relay follows up to four REAPER computers.

**Set REAPER up.** In REAPER open Settings > Control/OSC/web, click Add and choose OSC (Open Sound Control):

| REAPER setting | Value |
|---|---|
| Mode | Configure device IP + local port |
| Device IP | the Relay computer's address (`127.0.0.1` when REAPER runs on the Relay computer) |
| Device port | Relay's listen port for this computer (9001) |
| Local listen port | the port Relay sends to (8000) |
| Pattern config | Default |

Click OK, then Apply. A device IP of `0.0.0.0` sends nothing back. Also switch off Settings > Recording > "Prompt to save/delete/rename new
files" (or answer it each time): while that prompt is open REAPER answers nothing, so Relay cannot see that it
stopped and says so. On Relay's REAPER page add the computer with its
address and the two ports, save, and press Test connection.

**What it does:**
- **Transport.** Record, stop, a named marker at the play cursor, and any REAPER action by its number (Actions list,
  Command ID). A computer already recording is left alone. Every command is sent once and never retried.
- **Auto-record.** Record while the stream is on air (OBS, YouTube and other stream sources) and/or during schedule
  windows; stop a set number of seconds after it ends. Relay only stops a recording it started. If someone stops the
  recording while the service is live, Relay does not start it again and reports an error.
- **Markers.** One for each new ProPresenter presentation, named after it (on by default), and one for each stage
  message (off by default), while recording.
- **Tracks.** Each track's name, arm, mute and level; arm and mute from the page. Relay follows the first 64 tracks.
- **Checks and alarms.** Warnings: no track armed, a named track missing or not armed, an armed track silent for the
  set time while recording. Errors: REAPER stopped answering, or not recording while the service is live. Each
  computer can raise one Alerts button on an error and another on a warning, once per problem.
- **Slide tags.** `[relay:reaper=record]`, `stop`, `marker`, `marker=Sermon`, `action=40157` (see ProPresenter).
- **Boards.** Record (lit while recording), Stop, Marker, REAPER action, a recording status tile and armed-track
  meters.

REAPER's OSC reports neither free disk space nor the project's name, so Relay cannot warn about either. Showing
recording on the status view and caption panels is #450.

## Audio Mixers

The **Audio Mixers** module (#150, #486; off until switched on under Modules) mirrors and controls your sound desks,
several at once. It is built from each maker's published protocol and the Bitfocus Companion modules for these desks;
**no driver has been tried on a real desk yet**, so try yours before a service and tell us what it does.

| Desk | Protocol | Port | Names | Notes |
|---|---|---|---|---|
| Allen & Heath Avantis, dLive | MIDI over TCP | 51325 | yes (8) | Set the base MIDI channel to match the desk. Mutes and faders are known once they change, or always with AH-Net (Avantis). |
| Allen & Heath GLD, Qu-16/24/32 | MIDI over TCP | 51325 | yes (8, Qu 6) | One MIDI channel. Qu sends are not set from Relay. |
| Allen & Heath SQ-5/6/7 | MIDI (NRPN) over TCP | 51325 | no | The SQ answers requests, so mutes, levels and sends are read at once. |
| Behringer X32, Midas M32 | OSC over UDP | 10023 | yes (12) | Meters too. |
| Behringer WING | OSC over UDP | 2223 | yes (16) | Scene names from the show's list. |
| Yamaha CL, QL, TF, DM3, DM7 | RCP over TCP | 49280 | yes | Allow remote control from the Relay computer on the desk. |

**AH-Net (Avantis, optional).** Allen & Heath's own protocol on port 51321 gives every input fader and the scene names,
which MIDI does not. It is not published for other software, may stop working with new firmware and does not follow the
console's user profiles, so it is off unless you turn it on for that desk.

**I/O patch from a show file (Avantis, dLive).** The desks' MIDI and AH-Net do not say what is patched where, so export
the show (`.tar.gz`, from the desk's USB or Director) and choose it on the desk's card: Relay lists each input channel's
name and socket (local, I/O port, SLink, USB) and, on the Avantis, what each patched output carries, and keeps it for the
signal map. It is read from the show's live scene and never written back. A file it does not know (another format
version, a Qu show, a zip) is refused with a sentence and changes nothing. Checked against real Avantis exports
(Bridge-2 to Bridge-4); the dLive layout follows published notes and has not been tried on a real export, and Qu shows are
not read yet.

**What it does:**
- **A live mirror** of every desk on the Audio Mixers page: channel names, colours, mutes, faders, meters (X32/M32) and the
  current scene. A value Relay has not heard is shown as unknown, never guessed.
- **Control behind a permission.** Muting, faders, names, colours and scene recalls need `audio_mixers.control` (operator);
  the server refuses them otherwise. Nothing moves a desk on its own.
- **Channels and sends.** Inputs and mixes are core audio channels, so the Planning Center board and the Network page see
  them, a rename on the Network page goes to the desk, and each mix's sends are routes you can set from the page's "Sends
  into each mix" or anywhere routes are made.
- **Boards.** A fader bank (strips chosen per widget, like `main1, mix1-4, in1-8`), mute and scene buttons, a channel
  wall, mic states and desk meters.
- **Watchdog.** Save each desk as it should be, choose who to notify and which mutes to watch; a name, a watched mute or
  the scene changing without Relay doing it sends that person a crew notification that buzzes until read. What Relay
  itself does moves the baseline with it.
- **Mic names from Planning Center.** "Preview names" shows the name the next service's mics give each desk channel (from
  the Planning Center page's Team and mics tab); nothing is sent until you tick and confirm.

## YouTube

Switch on **YouTube** on the Modules page, then open **Output > YouTube** and press **Connect**, then **Open YouTube
sign-in**, and sign in with the Google account that owns the church's channel (the link also works on another phone or
computer). Google sends the sign-in back through Relay's cloud (cloud.relaysystems.dev), which passes it to this Relay. Relay asks to manage the channel (`youtube.force-ssl`) so it can schedule live streams; it never uploads videos and never changes or deletes a broadcast it did not create. A channel connected before scheduling existed is read-only until someone presses **Connect again**.

The page then shows the channel's live broadcast: its state (live, testing), how long it has been live, how many are
watching, and links to its watch page and to YouTube Studio. It is also an entry on the status view (`/status`): **live**
with the viewer count while the channel is on air, **needs a look** when YouTube stops accepting Relay's sign-in or
cannot be read, **standing by** otherwise. Broadcast titles stay on the admin page; the status view shows only "YouTube".

- **How often.** Every Relay shares one daily YouTube allowance, so it checks rarely: every minute while YouTube or
  another stream Relay follows (OBS, say) is on air, and every 10 minutes otherwise. Both can be changed in Settings.
  If the allowance runs out, the page says so and status comes back after midnight Pacific time.
- **Signing in again.** If the account's password changes or someone removes Relay's access, the page and the module's
  health say "YouTube needs signing in again". Press **Connect again**.
- **Disconnect** forgets the account and asks Google to remove Relay's access. To check, open the Google account's
  Security page, then "Your connections to third-party apps & services".
- **Your own Google app.** To keep the sign-in off Relay's cloud, a church can make its own (a "TVs and Limited
  Input devices" client with the YouTube Data API switched on, see `docs/reference/oauth-apps.md`) and enter its client
  ID and secret under Settings. Connect then shows a code to enter at google.com/device.
- **Scheduled streams.** Under **Scheduled streams → Schedule settings**, turn on *Create the live streams ahead of
  time* and say when the services are: weekly (a name, a day and a time, in Relay's time zone) and/or from the plans of
  Planning Center service types Relay follows. Relay creates each one's broadcast up to *Days ahead* before it (a week
  by default), with the title (`{name}`, `{title}`, `{date}`, `{time}`), description and privacy you set, and binds it to
  the **stream key** you pick (press *Load stream keys*), so it starts and stops with your encoder. A broadcast already
  scheduled in YouTube Studio within 45 minutes of a service counts as that service's; Relay makes no second one.
  Each broadcast costs 100 units of the shared allowance, so Relay checks for upcoming ones every 30 minutes, and only
  while a schedule or an episode is set up.
- **Planning Center Publishing.** Under **Planning Center Publishing**, pick a channel (such as *Live*), then an
  episode, and how to choose its broadcast: *by the episode's day and time* (a weekly episode whose time was last
  Sunday at 10:00 gets the next Sunday-at-10:00 broadcast), *the next broadcast*, or *one I pick*. Relay writes the
  broadcast's watch link into each of the episode's times, so Church Center shows the stream there. It sends as soon
  as the broadcast is scheduled (unless you untick *Send by itself*), and again whenever someone presses **Send now**.
  Planning Center must be on and connected, and its token's person must be able to edit Publishing.
- Only Admins and Owners connect, disconnect, change settings, the schedule and the linked episodes; Operators can also
  press **Send now**; viewers see the status. Connecting and
  disconnecting are in the audit log. The token is kept encrypted in config.json, like the OpenAI key, and never sent to
  a browser.

## Parent paging

A kids worker pages a parent from their room's page, and the child's Planning Center Check-Ins security code (the
code on the child's label and the parent's tag) goes to a ProPresenter message for the audience screen. The screen
only ever shows the code; the child's name stays on the room's page.

Switch on **Parent paging** on the Modules page. It needs the **Planning Center** module (its token must be able to
read Check-Ins) and the **ProPresenter** module.

1. In ProPresenter, make a message such as `Parent of {code}, please come to the kids area` with a text token named
   `code`. Type the message's name and the token's name on the **Parent paging** admin page, then press **Test** on
   the Modules page.
2. Choose what happens when a worker pages a parent:
   - **Wait here until the operator presses Show**: the page waits on the Parent paging admin page (with a short
     tone) until the ProPresenter operator presses Show; Relay then shows the message with the code.
   - **Put the code in the message**: Relay only writes the code into the message's token; the operator shows the
     message from ProPresenter.
   - **Show it on screen straight away**.
3. Under **Rooms**, press **Load rooms**, choose a Check-Ins room and **Add room**. Each room gets its own link and
   QR code. Anyone with the link can page parents for that room, with no sign-in, so give it only to that room's
   workers. **New link** stops the old one at once.

The room's page lists the kids checked in to that room today and not yet checked out (first name and initial, and
their code). A worker taps **Page parent**, then confirms. When several parents are paged at once, the message's
token holds every code. A page comes down when the operator clears it, the worker taps **Parent arrived**, or after
the minutes set on the admin page (0 keeps it up until cleared).

- Room pages open only on Relay's HTTPS address on the church network: never on the viewer port and never through
  remote access, since they list children's names.
- Relay reads only each child's name, security code and check-in times from Check-Ins, never medical notes or
  emergency contacts.
- Pages are kept in memory: restarting Relay ends them, and leaves whatever ProPresenter shows as it was.

## Not in scope

Spoken output/TTS, browser microphone capture, speaker diarization, audio
recording (the transcript is recorded, the audio is not), auto source-language
detection.

## Status and licence

Built for a specific production need and shared as-is. There is no test matrix
across audio interfaces and no support commitment. Read the
[Security](#security) section before pointing it at anything that matters.

**No licence is granted.** This repository is public for reference; all rights
are reserved. If you want to use it for something, open an issue and ask.
