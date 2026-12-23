# Relay desktop app (Tauri 2)

It runs Relay's Rust server (`native/relay-server`) in its own process, sits in the tray, shows the panel and
starts at login. Nothing in it needs Python.

- **Server**: `src-tauri/src/backend.rs` starts `relay_server::launch` on a thread and Tokio runtime of its own,
  with `RELAY_HOME` set to the per-user state folder. A failed start is retried with backoff; *Restart* stops it
  and starts a new runtime. Its log is `logs/relay.log` in the state folder.
- **Notifications**: with the window hidden or minimized, one native notification when the server goes down
  (once per crash loop) or captions stop without being asked to (`notify.rs`). Stop, Restart, Quit and a scheduled
  stop say nothing.
- **Links**: `relay://<page>` (for example `relay://alerts`) opens or focuses Relay on that panel page; the page
  names are the panel's `#` addresses. Only the pages listed in `deeplink.rs` count, and a link with anything else
  (a path, query or fragment) is ignored. A link never performs an action, and sign-in and permissions still apply.
  A new panel page goes in that list (`tests/test_deep_links.py`). The installers register the scheme (an AppImage
  registers itself on launch); on macOS it works only from a bundled app, not `cargo run`.
- **Window**: the main window's size, position and maximized state are kept across restarts (`geometry.rs`).
- **Files**: the pages the server reads and `cloudflared` are bundled as the `relay-files/` resource
  (`tools/stage_files.py`, `tools/fetch_cloudflared.py`).
- **Panel**: the window loads `/admin` through a loopback proxy (`proxy.rs`) that pins the panel certificate's
  SHA-256 fingerprint. Certificate checks are never disabled.
- **Security**: `capabilities/default.json` grants the webview nothing; remote content gets no IPC.
- **Keyboard commands**: `relay-desktop --reset-owner <username>`, `--restore-backup <file>`, `--fingerprint`.

## Build

```bash
python tools/stage_files.py --dest desktop/src-tauri/relay-files
```

```bash
python tools/fetch_cloudflared.py --dest desktop/src-tauri/relay-files
```

```bash
cd desktop && npm install && npx tauri build
```

Add `--debug --bundles app` for a quick local bundle. On Linux, libwebrtc needs clang 21 and the GLib headers
(`tools/ci_webrtc_linux.sh`). `cargo run` in `src-tauri/` reads the checkout's `app/` when no files are bundled.
Set `RELAY_HOME` to use a throwaway state folder.

## Releases and updates (#184)

Tagging `vX.Y.Z` runs `.github/workflows/release.yml`: tests, guide, panel firmware, then the four desktop
builds (Windows x64, macOS arm64, macOS Intel, Linux x64), then the GitHub release with every installer,
`latest.json` and the source zip. The tag is the only place a version is written (`tools/release_tools.py`
copies it into `tauri.conf.json` and `Cargo.toml`; the shell passes it on as `RELAY_VERSION`). A tag with a
hyphen is a pre-release and is not offered to stable installs. Pull requests that touch `desktop/` build the
installers without signing or publishing, and skip the macOS Intel build (the slowest runner) until a tag.

**Updater key.** Updates are verified with a minisign key pair that is separate from OS code signing. The
public half is `plugins.updater.pubkey` in `tauri.conf.json`; the private half is the repository secret
`TAURI_SIGNING_PRIVATE_KEY` (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, empty if the key has none). A tag
without the secret fails. To rotate: `npx tauri signer generate -w relay-updater.key`, replace the pubkey,
set the secret. Installs holding the old public key cannot verify the new one, so ship one release signed
with the old key that carries the new pubkey first.

**Where installs look** (`src-tauri/src/updater.rs`), first match wins:

1. the `RELAY_UPDATE_URL` environment variable,
2. `"update_url"` in `shell.json` in the state folder,
3. the built-in default, `https://relaychurchsystems.com/updates/latest.json`.

Either of the first two takes a full URL to a `latest.json` or just `owner/repo`. The default is a 302
redirect on the marketing site (`site/public/_redirects`) to
`https://github.com/justin-small/Relay/releases/latest/download/latest.json`. **If the repository moves**,
change the target in `site/public/_redirects` and run `cf deploy public` from `site/`; every install
follows on its next check, with no rebuild and nothing done on the machines. The download links inside
`latest.json` already name the repository that built the release (`tools/release_tools.py`). The
redirect only steers where to look: an update is still refused unless it is signed with the updater key.
If the domain lapses, installs stop finding updates until it is back or each one is re-pointed.

**Flow.** Checks 20 s after start and daily; the tray's *Check for updates* item turns into *Install Relay
X and restart* and the panel shows a banner with the same button. Installing is always the operator's click,
with one more question if captions are running. The backend is stopped gracefully, the files are replaced,
Relay restarts. Installing leaves the state folder as it is; a rollback (below) puts the copy taken before the
install back. A download whose signature does not verify is refused.

**To test by hand** (nothing here has run on real machines yet): install the build for N, serve a `latest.json`
for N+1 from a local HTTPS-capable host or a draft release, point `RELAY_UPDATE_URL` at it, and check the
tray. Also reinstall the same version over itself on Windows to check the NSIS installer replaces the
bundled backend (tauri-apps/tauri#15134), and edit one byte of the update file to see it refused.

**Backup and automatic rollback** (`src-tauri/src/rollback.rs`). Just before the installer runs, the installed
app (macOS bundle, Windows install folder, Linux AppImage) and the state folder (not recordings or logs) are
copied to `backups/` in the state folder; if either copy fails, nothing is installed. The new version is on
trial until its backend reports ready. If the backend is still in error 30 s after failing, or the new version
has been launched three times without ever getting ready, Relay restarts and the next launch puts the settings
and the old app back (on Windows through a detached PowerShell script, since the running program's files are
in use) and says so once. The first install of a build that has this code cannot protect itself; the next
update can. Untested on real machines, like the rest: to try it, build an update whose backend exits at start.
