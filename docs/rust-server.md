# The Rust server: design (#652, part of #650)

This settled the shape before anything was ported, so each later issue (#653 to #665) fit it instead of inventing its own.

**The port is finished (#665): `relay-server` serves everything, and the Python app, the front door (`relay-front`), the
forwarding to Python and the Python wheels are removed** (git tag `python-final` holds the last version with them). The
sections below are the record of how it was ported. Where one compares with Python (`app/*.py`, `run.py`), names a
removed tool or test, or says something is "still the app's", it describes that time, not the tree now.

## Decisions

| Topic | Decision |
|---|---|
| Workspace | One Cargo workspace for everything Rust under `native/`: `native/Cargo.toml`, one `Cargo.lock`, one `target/`, one `deny.toml`. `desktop/src-tauri` is its own, and depends on `relay-server` by path (#664) |
| Crates | `relay-core` (library, knows no integration), `relay-server` (the program), `modules/<id>` (one crate per integration, `relay-module-<id>`), beside the existing `relay-bus`, `relay-ndi`, `relay-rf`, `relay-helper`, `relay-front` |
| Modules | One crate each, all compiled into the server, switched on and off at run time like today. Not feature flags and not plugins loaded at run time |
| The rule | Only `relay-server` depends on a module crate, and no module depends on another. `tests/test_rust_modules.py` enforces it in CI |
| Config and data | `config.json` and `relay.db` are read in place. Same path rules, same keys, same sealed secrets, same migrations table. A Python install upgrades by starting the Rust server, and can go back |
| Errors | One `AppError` with a fixed sentence per code. A response is `{"detail": "<sentence>"}`, never an exception's text. The cause goes to the log |
| Logging | `tracing`, filter from `RELAY_LOG` (default `info`), to stderr. A log file and the event feed for #647 and #648 are not part of #656 (settings and streams); they come with the first issue that needs them |
| Shutdown | One `Shutdown` signal. Ctrl-C or SIGTERM sets it, modules stop in reverse order, and the process exits after 10 seconds regardless |

## The workspace

```
native/
  Cargo.toml  Cargo.lock  deny.toml      one workspace, one lockfile, one policy
  relay-core/                            the module trait, registry, errors, config, paths, shutdown
  relay-server/                          main.rs, modules.rs (the only list of modules)
  relay-auth  relay-config  relay-captions  relay-audio  relay-show  relay-links
  modules/<id>/                          relay-module-<id>
  relay-bus/crates/{relay-bus,relay-bus-cpal}
  relay-ndi/crates/relay-ndi
  relay-rf  relay-helper
```

The server links `relay-bus` and `relay-ndi` as ordinary path dependencies (#657, #658).

Profiles are per workspace, so the old per-crate settings moved to the root: the bus, NDI and RF crates and every
dependency build optimised in dev and test (the tests run an hour of audio in seconds); the server's own crates do not.
The helper's size-optimised, abort-on-panic release is the `release-helper` profile:

```bash
cargo build --profile release-helper -p relay-helper --locked --target <triple>   # target/<triple>/release-helper/
```

CI, the release build, `tests/run_all.py` and `tests/run_security.py` run from `native/`.

## Modules

Python's `Module` (`app/modules/__init__.py`, `docs/modules.md`) maps to the `Module` trait in `relay-core/src/module.rs`:

| Python | Rust |
|---|---|
| `Manifest` (id, name, version, summary, settings_key, guide, uses, renamed_from, section) | `Manifest`, a `static` in the module crate |
| `defaults`, `clean`, `secret_settings` | the methods of the same names, on `serde_json::Value` |
| `routers()` mounted behind `require_enabled` | `routes()`; `Registry::routes()` wraps each module's router so it answers 404 while off |
| `listeners` | `listeners()`, opened by the server's listener code (#653, "Listeners and TLS" below); `Listener::traffic` names the class that places it |
| `attach`, `detach`, `provide`, `using`, `withdraw` | `attach`, `detach`, `Host::provide`, `Host::using`, `Host::withdraw_all` (a capability is an `Arc<T>`, found by name and type) |
| `start`, `stop` (async) | `start`, `stop`, boxed futures so the trait can be a `dyn` |
| `health` | `health`, a `Health` whose detail is a `&'static str` |

The registry's life cycle is Python's: `attach` runs at startup for every module, `start` only for a module that is on,
`set_enabled` starts or stops it now and saves `modules.<id>.enabled`, `stop_all` runs in reverse order. A module that
fails to start is logged and left stopped; the others still start.

`test`, `status`, `pills` and `network_changed` are in the trait too ([Parity after the ports](#parity-after-the-ports-764)), as are admin pages, permissions and traffic classes (#719, #655, #653).

### Crew tabs and user pages (#683)

`Module::crew_tabs()` (`CrewTab { id, title, template, permission }`), `crew_scripts()`, `crew_styles()`, `user_pages()`
(`UserPage { title, path, permission, note }`), `panel_prefixes()` and `geolocation_pages()` are Python's fields of the same names.
`Registry::user_nav(can)`, `crew_nav(can)`, `crew_scripts(can)`, `crew_styles(can)`, `panel_prefixes()` and `geolocation_pages()` read
only modules that are on, and a user sees a tab or link only with its permission. The `Directory` capability also answers `teams()`,
`item(ref)` and `match_name(kind, text)` (Python's `directory.teams`, `item` and `match_name`), which the Crew module needs.

### Crew (#683)

`native/modules/crew` is the whole Crew module: the settings (`crew` in config.json, read unchanged), people and roles with the matching to Planning Center
(and accepting its spelling of a name), check-in by network, geofence or Wi-Fi, a person's devices (each a part of a core device), checklists and team leads,
resources (files kept under `crew/resources/` by their content, links and embeds), call times (a pager looks every five seconds; never late, once per
occasion, aimed at the plan's service times, a weekday and clock time or a named schedule), notifications with a confirm link for each person and web push
on the schedule (VAPID and aes128gcm on `ring`, byte for byte what Python sent), team chat over server-sent events with quiet notifications, the activity
trail, the plan, booth-off and "No sound?", the manifest, service worker, offline page, crew page, join page and a notification's own page. Its tables are
Python's migrations, applied under the namespace `crew`.

The server always serves it. The app behind the server starts none of its modules ([Switches](#packaging-what-a-release-runs-664)), so a call time or a push
is never sent twice.

What it needed from core, now there:

| Capability | What for |
|---|---|
| `Module::crew_tabs`, `user_pages`, `crew_scripts`, `crew_styles`, `panel_prefixes`, `geolocation_pages` and the registry's `user_nav`, `crew_nav` | the crew page's tabs and the home page's links |
| `Host::caller`, `user_can`, `rename_user`, `audit_search` (on `Authorizer`) | the account behind a request, another account's permissions, renaming one, the activity trail |
| `core.pages` (`PagesCap`) | the sign-in gate and templates for a page of the module's own, the navs, the admin port and the certificate |
| `core.secrets` (`SecretsCap`) | the notification key, sealed in relay.db for its purpose (`crew:vapid-key`) |
| `users.signed_out` event | an open chat ends when its person signs out everywhere |
| `plan.rundown_now` (`RundownNow`), `LinkTrack.team`, `times`, `zone` | the plan on the page, who serves today, when a call time is due |
| `core.capture` (`CaptureCap`) | whether capture is running and the "No sound?" walk, from the Rust engine when it is in this server, else asked of the app (`GET /api/internal/front/capture`) |
| `unifi.presence` (`PresenceCap`) | who is on the network, for Wi-Fi check-in; offered by a network-controller module once one is in Rust |
| `devices.part.<kind>` (`DevicePart`) | a module's part of a phone, for core's phones list (Crew: Wi-Fi check-in, paging) |
| `crew.notify` (`CrewNotify`) | another module notifies chosen accounts (the audio mixers' watchdog, #150) |

Crew provides its two phone parts (`crew_checkin`, `crew_push`) as `devices.part.<kind>` (`DevicePart`: label, table, `describe`); core's phones list
(`/api/admin/phones`, not yet in Rust) reads them with `using_all`. A named schedule that a plan's service times
add to (`plan_times`) is expanded for call times from the `plan` capability's `times`.

### Intercom (#662, in slices)

`native/modules/intercom` is the data half of the intercom: channels and members (with the version check that refuses a second admin's stale save), each
person's choices, the production label, the connection log with its CSV export and pruning, signed-in phones and their credentials (a SHA-256 of 32 random
bytes, rotated after 30 days with ten minutes of grace, expired after 30 unused days, each a part of a core device and offered to the phones list as
`devices.part.intercom`), the thresholds and the settings. Its tables are Python's migrations, recorded under the namespace `intercom`.

The second slice adds the phone socket and the rooms. `GET /intercom/ws` is the phone's websocket: one task owns each socket and everything else
reaches it through a queue (`presence.rs`), so a sign-out, a replaced phone or a rate limit can close it from anywhere. A phone says hello with its
credential (a bad one, or ten bad ones a minute from one address, is closed 4401 or 4429; a second socket for the same phone closes the first with 4409;
a sign-out closes it 4403), is welcomed with its channels and who is talking, and then sends `ping`, `choice`, `token`, `talk.request`, `talk.release`,
`talk.beat` and `stats`. Talk leases are decided in `arbiter.rs`: one lock around a synchronous decision (Pre-empt, Party line, One at a time; a
heartbeat that stops for 6 s ends a lease; a latch warns 5 s before its limit; 10 requests a second per phone) and the effects (sending to phones,
muting in LiveKit, the log, telling listeners) awaited after it. Rooms are `rooms.rs` and `livekit.rs`: one LiveKit room per channel, a token that cannot
publish at join, a phone with Talk selected is "armed" (it publishes at once, muted) and a lease only unmutes it, and a 0.3 s watch re-mutes any track
that is open without a lease. The API key pair is `state_dir/livekit/keys.json`, its secret sealed with `core.secrets`. LiveKit's room service is
reached through `Host::net()` on 127.0.0.1:7880 under the traffic class `intercom`; **traffic to loopback is never held to a missing network port or
pinned to one** (`relay-server/src/net/netsock.rs`), because no port carries it.

The third slice adds what stands between phones and the media server. `GET /intercom/rtc` (`rtcproxy.rs`) relays a phone's LiveKit signalling to
127.0.0.1 once its join token verifies and that phone is connected on `/intercom/ws`; signing it out cuts the socket (4403).
`POST /intercom/livekit-webhook` (`webhook.rs`) believes an event only with LiveKit's signature over that body, logs ids and hands it to
`Rooms::event`. `supervisor.rs` runs livekit-server (`GET /api/admin/intercom`, `POST /api/admin/intercom/restart`): the config holds no secret,
signalling is bound to loopback, a server that stops answering is restarted and given up on after five restarts in ten minutes. It advertises the
typed `node_ip`, else the intercom class's network port, else `Net::lan_address()`.

Where there is no binary and LiveKit publishes one (Linux, Windows), `download.rs` fetches the pinned release once, checks its SHA-256 and writes only
`livekit-server`, under the traffic class `intercom.download`; `RELAY_LIVEKIT_NO_DOWNLOAD` stops it. On Windows the process is tied to a
kill-on-close job object, so a hard crash of Relay does not leave it holding the ports (`tests/supervisor.rs` checks on Windows that closing the job
ends the process). On a Mac nothing is downloaded: a Homebrew install (`brew install livekit`) is found in `/opt/homebrew/bin` or
`/usr/local/bin`. `RELAY_LIVEKIT` or the `binary_path` setting names another one; no page sets it, so that a signed-in admin cannot make the
server run any program.

The fourth slice is the watchdog (`watchdog.rs`: the app's cards and thresholds, every 5 s, `GET /api/admin/intercom/health`, the health line, the
top bar pills), the live page (`live.rs`: the snapshot, its event stream and the operator's mutes, `/api/admin/intercom/live*`) and the plan label,
from the `plan` capability. The bridge card shows only while a module offers `intercom.bridge`.

The fifth slice is the remote intercom, its own crate `modules/intercom_remote`. Modules do not depend on each other, so it works through core
capabilities (`relay_core::remote`): the intercom offers `intercom.seam` (`seam.rs`: a remote phone's socket is the intercom's own socket, presence and
arbiter with that module's `PhoneHooks`; a remote phone is never given a LiveKit token), Remote access offers `remote_access.cloud` (calls to Relay's
cloud proved with the install's secret), and the remote module offers `intercom.bridge` to the watchdog. Both sides of the audio use the `livekit` crate's
one `libwebrtc`: hidden participants in the rooms, and two connections to Cloudflare Realtime (mixes out, microphones in), TURN relay-only whenever TURN
is offered. Mixes are made by a `relay-bus` engine of their own (`mixbus.rs`); main-bus feeds come from the server's own bus (`LaneBus::engine`). The pages it
serves may use the microphone (`Module::microphone_pages`, which the intercom's `/crew` also needs).

**Building.** `libwebrtc` is prebuilt and downloaded by the `webrtc-sys` build script (about 265 MB on macOS, 110 MB on Windows, 150 MB on Linux);
`LK_CUSTOM_WEBRTC=<folder>` uses a copy already on disk. On macOS the program is linked with `-ObjC` (`relay-server/build.rs`). Because `relay-server`
links every module, every build of the server now needs it. Linux also needs clang 21 or newer (set `CXX`) and the GLib
headers (`tools/ci_webrtc_linux.sh` does both on a CI runner). Windows needs the static C runtime, set with the other linker
flags in `native/.cargo/config.toml`.

`remote_access` landed in #704.

**The phones' own pages are checked by hand.** The tests are `tests/arbiter.rs` (the real arbiter, a clock the test moves), `tests/rooms.rs` (the real `Rooms`
against a stand-in room service that checks each call's signed token and keeps rooms, phones and tracks), `tests/live.rs` (a websocket client over
TCP to the module's router), `tests/signal.rs` (the webhook's signature, and the proxy to a stand-in signalling socket), `tests/download.rs`,
`tests/watchdog.rs` (each card's warn and error states, the live routes and stream) and `tests/supervisor.rs` (the config, and a shell script
standing in for the server; one test, run by hand with `RELAY_LIVEKIT`, drives a real livekit-server).

### Admin pages (#719)

`Module::admin_pages()` returns `AdminPage { id, title, template, icon, permission, tab_of }` (empty `permission` is
`<module id>.view`; `tab_of` is `"network"` or `"signage"` for a tab of a core page), and `admin_scripts()`, `admin_styles()` and
`admin_tabbed()` are Python's fields of the same names. `Registry::admin_view(can)` is `admin_nav`, `admin_tabs`, `admin_scripts`
and `admin_styles` in one call: only modules that are on, only pages `can` allows, one sidebar entry per module under its
`NAV_SECTIONS` heading.

The server serves `GET /admin` itself (`relay-server/src/accounts/page.rs`): `_page_gate`'s sign-in, forced password change and
"members go home" answers, then `admin.html` rendered by minijinja with the same context Python gives it (`me`, `module_nav`,
`module_tabs`, `module_scripts`, `module_styles`, `look`). Templates, scripts and styles are still read from `app/modules/<id>/`,
and `statics.rs` serves them with the caching headers it serves every static file with.

While a module is still only in Python, the page lists it too: the server asks the app for `GET /api/internal/front/admin`
(`ModuleRegistry.admin_listing`: every module that is on, its pages with the permission of each, its scripts and styles) and
cuts it down to the signed-in user the way `admin_view` does. A module the server has is never listed from the app, so a ported
module's page is drawn from the Rust declaration alone and the app's copy is ignored. With no account yet, `/admin` is the
server's own first-run form (#768, below). When #664 removes the app, the listing call goes with it.

### Tests drive the running server (#663)

`tests/_live.py` (`Live`) starts what a user runs, `relay-server`, on free ports in a throwaway home, and gives a test `httpx`
clients through the real sockets and TLS (`owner()`, `user("operator")`, `viewer()`, `anonymous()`; `restart_server()` restarts
it). `tests/test_live_server.py` is the model, and the other `tests/test_*_live.py` files cover the areas their names say. A test
written against `Live` is a black-box HTTP test. CI builds `relay-server` first and runs them in `tests/run_all.py`.

`tests/test_honest_tests.py` holds Rust tests to "no unexplained `sleep(`" (rule `rustsleep`). Module boundaries are
`tests/test_rust_modules.py` (below); the UI and style contracts (`tests/test_ui_contract.py`, `tests/test_style_contract.py`)
read the templates, scripts and styles the server serves.

### How "integrations are modules" is enforced

A crate can only use what its `Cargo.toml` lists. `tests/test_rust_modules.py` reads the Cargo files, the sources and core's
pages and fails when:

- a crate in `native/modules/` is not `relay-module-<id>` in a folder `<id>`;
- any crate except `relay-server` depends on a module crate (core cannot import a module, a module cannot import a module);
- a module depends on anything in the workspace except `relay-core`, `relay-bus` and `relay-ndi`;
- the server's dependencies on module crates and `relay-server/src/modules.rs` disagree (a module that is never compiled
  in, or one that is listed and does not exist);
- the sources of `relay-core`, or of `relay-server` outside `modules.rs`, name a module crate;
- a core template or script names a module's route.

A module opens connections through `Host::net()`, which routes each kind of traffic to its chosen network port, so the same test
also fails when a module's source uses `tokio::net`, `std::net`'s TCP or UDP types or `socket2` itself. A line that is right (an
address type is not a socket) says so with `// allow-socket: <reason>`.
Adding a module is: `cargo new native/modules/<id>` as `relay-module-<id>`, one dependency line and one `Arc::new(...)` in
`relay-server`, and `tests/test_rust_modules.py` passes or says what is wrong.

## Config and database, read unchanged

- **The folder** is found as `app/paths.py` finds it: `RELAY_HOME`, the folder of `RELAY_CONFIG`, a `config.json` in the
  working directory, then the per-user default (Application Support on macOS, `%APPDATA%\Relay`, `$XDG_DATA_HOME/relay`).
- **config.json** is held as a JSON value with key order kept, so a key the Rust server does not know (a newer Python's, a
  module that is not compiled in) is written back as it was. A save is whole-file and atomic: a temp file beside it, owner-only,
  renamed over. A missing file is an empty config; a file that is not a JSON object stops the server rather than being overwritten.
- **Secrets** are `enc:v1:<kid>:<data>` (`app/secretbox.py`: AES-256-GCM, the key in the Keychain or Credential Manager, or
  `secret.key` on Linux). `relay-core` leaves them sealed; `relay-config` (#656, below) opens and seals them.
- **Module switch**: `modules.<id>.enabled`. Both servers write every missing switch at startup, on for a module that was
  already set up (`Module::configured`, `Registry::write_missing_switches`, #768), so a new install starts with every module
  off and an upgraded or imported one keeps what it used. A renamed module keeps the switch saved under its old id.
- **The database** is SQLite in WAL mode, `relay.db` beside config.json, with the `schema_migrations(namespace, version)` table
  recording which numbered `.sql` files of the core and of each module have run. For a new file `relay-auth` (#655) does not
  replay the auth migrations: it gets `native/relay-auth/schema.sql` (those tables as they are after migrations 0001 to 0004,
  0009 and 0010) and those six versions are recorded. Then every file, new or old, gets each core migration in
  `app/migrations` it has not recorded (#664, `relay-auth` `MIGRATIONS`), in one transaction. A file with tables and no
  `schema_migrations` is not Relay's and is refused. The migrations stay in the repository for both servers, and one is never
  edited after it ships. While both servers can open one database, a schema change to an auth table must work for both, and
  `schema.sql` changes with it.

## Errors, logging and shutdown

**Errors** (`relay-core/src/error.rs`). `ErrorCode` has nine codes, each with one status and one fixed sentence (the three Python
already sends keep their wording: "Sign in required", "Your role is not allowed to do that", "Not found"). An
`AppError` carries the code, a sentence (the code's, or a module's own `&'static str`), and a cause kept only for the log.
Because a sentence is a `&'static str`, text built from an error cannot become one; that is the CodeQL rule ("information
exposure through an exception", even through `to_string()` of a fixed sentence) held by the type system. `Internal`,
`Unavailable` and `Upstream` are logged at error level, the rest at debug.

**Logging** is `tracing`, so #647 and #648 can add spans and counters to the same stream. The filter comes from `RELAY_LOG`.

**Shutdown** is one `Shutdown` (a watch channel) cloned into every listener, task and module through `Host`. The server waits
for Ctrl-C or SIGTERM, sets it, and gives `stop_all` 10 seconds. A module's `stop` ends everything its `start` began.

## What this issue ships, and does not

Ships: this document, the workspace, `relay-core`, an empty `relay-server` that reads config.json, starts the modules that are
on (none yet) and waits for a signal, the tests (`native/relay-core/tests/core.rs`, `tests/test_rust_modules.py`), and CI, the
security scans and the release build moved onto the workspace.

Does not ship: a listener, TLS, templates, the database, accounts, or the front door's route list. Those are #653 to #656.

## Listeners and TLS (#653)

`relay-server` is now a library (`src/lib.rs`, so the tests drive it) and the program (`src/main.rs`). It does what `run.py`,
`app/serving.py`, `app/tls.py` and the `_Gate` middleware of `app/main.py` do, with the same sentences and the same rules.

| Python | Rust (`native/relay-server/src/`) |
|---|---|
| `app/serving.py` sockets, fallback, `plan`, `rebind` | `listen.rs` (bind, 80 to 8080 and 443 to 8443, notices), `serve.rs` (one group of sockets per listener, `Server::rebind`) |
| `app/netroute.py` `resolve` | `netroute.rs`, a pure function of the saved routes, the ports and the LAN addresses |
| `app/netinfo.py` ports and ids | `netinfo.rs`, read with `netdev`; the ids (`mac:<mac>`, `name:<name>`) match, because a saved route names one |
| `app/tls.py` | `tls.rs`: `rcgen` mints, `x509-parser` reads, a rustls `ResolvesServerCert` swaps the certificate for new handshakes. Same `certs/admin.crt` and `admin.key`, so either server reads what the other wrote |
| `_Gate` | `gate.rs`: admin routes refused on the viewer port, a module's port answers only its prefixes, the panel's headers, HSTS and the Permissions-Policy |
| `app/announce.py` | `announce.rs`, `mdns-sd`, on the viewer port actually bound |

**The phone app's way in (`outside.rs`).** The viewer port, which the remote access tunnel points at, also answers
`/remote-app/…`: the prefix is taken off around the whole router (a router's own layers run after it has picked a
route), then only the account routes a signed-in phone needs and the routes a module lists for that caller
(`Module::outside_routes`) pass the gate. With no module listing any, sign-in answers like a wrong password and gives
no session. `GET /api/admin/me/outside` tells a phone the address.

TLS is `rustls` over a plain accept loop on hyper, not `axum-server`: `axum-server` serves one bound socket, and the listeners
here must move (a routed port's address changes) and hot-swap a certificate, which is a few lines on a loop of our own.

**The strangler.** Until the last route is ported the Rust server owns the sockets and the Python app runs behind it on one
loopback port (`python run.py --upstream-port N`, with the same `RELAY_FRONT_TOKEN` the server gets). What the server does not
serve goes to the app (`forward.rs`); the client's address and the port it reached travel in `X-Forwarded-For`,
`X-Forwarded-Proto` and `X-Relay-Port`, which the app trusts from a loopback peer and the server always overwrites. Two calls
(`front.rs`, `app/front.py`) carry what each side alone knows: the app tells the server its module listeners and reserved
prefixes, the server tells the app what it bound, so links, notices and the Network page say what is true. Both need the token
and neither is ever answered to a client.

**Rebinding.** Every 5 seconds (Python's `netinfo.POLL_SECONDS`) the server reads config.json and the ports again: a route changed
on the Network page moves a listener (old sockets close first, the port stays), a new LAN address re-mints the certificate if
its names no longer fit, the announcement follows the "discovery" class's address.

Left for later: the module `Permissions-Policy` pages (microphone, geolocation) for routes the
server serves itself, which arrive with the modules that name them (the app still adds its own to what it serves); the
desktop shell's `sidecar` messages (#664). Outbound `netsock` is `relay-server/src/net/netsock.rs`; an unplugged port is named
as its core port is in relay.db (`netroute::remember_names`, filled by the Network page's gear sync).

## Questions for later issues

- **Axum's state**: `Registry::routes()` returns a `Router<()>`; shared state (accounts, the hub) will be a typed `AppState` that
  modules receive through `Host`. Settled in #655 and #656 when there is state to share.
- **Windows config permissions**: Python restricts config.json with an owner-only ACL; `relay-config` makes the same `icacls` call
  (`private.rs`). Not yet run on Windows.

## Static files and pages (#654)

`relay-server` serves `/static` and renders the Jinja templates itself, so a page no longer needs Python.

| Python (`app/main.py`) | Rust (`native/relay-server/src/`) |
|---|---|
| `RevalidatedStaticFiles` on `/static` and `/static/modules/<id>` | `statics.rs`: `tower-http`'s `ServeDir` for the file, then `Cache-Control: no-cache`, an `ETag` and `Last-Modified`, and a 304 on a matching `If-None-Match` |
| `templates.env.globals["static"]` (`_static_url`) | `pages::static_url`: `/static/<path>?v=<mtime in nanoseconds, hex>` |
| `Jinja2Templates` with `ChoiceLoader` + `PrefixLoader` | `pages.rs`: `minijinja` with a loader that reads `app/templates/<name>` and `app/modules/<id>/templates/<file>` (a module's template is `<id>/<file>`) |

The server finds the folder with `--app-dir` or `RELAY_APP_DIR` (default `app`), the one holding `static/`, `templates/` and `modules/`.

Where minijinja differs from Jinja2 and what `pages.rs` does about it:

- `None`, `True` and `False` print as Python prints them (`None`, not `none`).
- Escaping is markupsafe's five characters (`& < > ' "`), not minijinja's, which also writes `/` as `&#x2f;`.
- `tojson` sorts keys, uses `", "` and `": "`, writes non-ASCII as `\uXXXX` and escapes `< > & '`, as Jinja's does.
- Python's `str`, `list` and `dict` methods (`startswith`, `items`) come from `minijinja-contrib`'s `pycompat`.
- minijinja lists cannot be appended to, so `admin.html` builds its two lists without `.append` (an inline `if ... else none`, then `reject('none')`). A template must not mutate a list, in either server.

**The check.** `tools/capture_pages.py` wraps Jinja2's `render` while the Python test scripts run, and `tools/capture_pages_all.py` visits every
page with every module on (and renders the few pages no test server reaches, from contexts shaped like their handlers'). Each render is
saved as `native/relay-server/tests/pages/<template>.<hash>.json`: the template, the context and the HTML. `tests/pages.rs` renders the
same context with minijinja and requires the same bytes, and requires every template (a module's admin page counts when `admin.html`
included it) to be in some capture. `tests/pages_allowed.txt` lists reviewed differences; it is empty. Run
`.venv/bin/python tools/capture_pages.py` again after a template or a handler's context changes.

`crew/offline.html` has no Jinja; Python sends the file as it is.

Not in this issue: routes that render a page. The page handlers (their contexts come from accounts, settings and the modules) arrive with
#655, #656 and #661; each calls `Pages::render` with the context its Python handler builds. Until then the front door forwards those routes.

## Database, accounts and sessions (#655)

`native/relay-auth` is `app/db.py`, `app/users.py`, `app/audit.py` and the sign-in rules of `app/main.py`, on the same `relay.db`.
`sqlx` (SQLite, WAL, owner-only file) is the database layer; the crate is a library, so the tests open a real file.

A transaction that writes starts with `relay_core::db::write(&pool)`, in core and in modules. It holds the write lock from its
start, so it waits behind another writer; one started with `pool.begin()` that reads first is refused with "database is locked"
(#1212). `tests/test_rust_modules.py` fails on any other start; mark one that never writes with `// read-only-tx: <reason>`.

| Python | Rust |
|---|---|
| `db.py` open, pragmas, migrations | `Auth::open`: `schema.sql` for a new file, then the core migrations it has not had (see above) |
| `users.py` accounts, rank rule, last owner | `accounts.rs`: the same rules and the same fixed sentences (`Refusal`) |
| roles, `can`, `TOKEN_BARRED` | `perms.rs`: five roles, the catalogue, `register` for a module's permissions |
| sessions, trusted devices, API tokens | `sessions.rs`, `devices.rs`, `tokens.rs`: only the sha256 is stored, so a session or token made by either server works on the other |
| `audit.py` | `audit.rs`: `record` never fails the caller; 90 days, 200000 rows, sorted-key detail |
| `_LOGIN_FAILS` | `lockout.rs`: 5 failures lock an address for 10 minutes, 0.75 s per failure |

**Hashes.** New password and PIN hashes are argon2id (19 MiB, 2 passes). The scrypt hashes Python wrote still verify, and a user who
signs in with one is rewritten as argon2id. That is one way: Python cannot read argon2id, so going back to the Python server
asks those people for a new password. (The Python server signs sessions in the same way, so a session cookie the Rust server issued
works in Python.)

**Routes** (`relay-server/src/accounts.rs`, merged ahead of the forward to Python): `POST /admin/login`, `/admin/login/pin`,
`/admin/password`, `/admin/logout`, and under `/api/admin`: `me`, `me/password`, `me/pin`, `me/tokens`, `tokens`, `users`,
`trusted-devices`, `audit`. Each writes its own audit entry once it succeeds (Python's `_Gate` still writes the entry for the routes it
serves, with their notes, so a forwarded route is not audited twice). The route-to-action table is the `acc.note` call in each
handler; `AUDIT_ROUTES` stays in Python until the routes it names are ported.

**First run** (#768, `accounts/setup.rs`): `GET /admin` with no account draws the setup form, `POST /admin/setup` makes the
Owner (the admin token, read opened from config.json, or the headless setup code, `accounts/setupcode.rs`, or else only from
this machine) and seals the OpenAI key, and `POST /admin/import` brings in a Docker install (`relay-config/src/importdocker.rs`).
Before serving, `main.rs` makes config.json from `config.example.json` and seeds blocklist.txt, as `run.py` does.

**Not here.** The pages (`/admin`, `/home`, the sign-in form) arrive with the settings and modules they list. Preferences are read (for `/me`)
but written by Python. Phones (`/api/admin/phones*`, `/api/admin/me/phones*`) are built (`accounts/phones.rs`, `relay-auth` `Phone`) and read each module's `devices.part.<kind>`, and are served by the server.

**The check.** `native/relay-auth/tests/auth.rs` (the rules of `test_users.py` and `test_audit.py`, a database the Python server made in
`tests/fixtures/python-made.db`, scrypt and argon2id) and `native/relay-server/tests/accounts.rs` (the routes of `test_auth.py`). The
Python tests keep testing the Python server until it is removed in #665; #663 replaces `TestClient` with a harness that drives the
running Rust server, and moves those three files over then.

## Settings, secrets and the event streams (#656)

Two new homes: **`native/relay-config`** (`app/config.py` and `app/secretbox.py`) and, in `relay-core`, **`hub.rs`** (`app/hub.py`);
`relay-server` gains `streams.rs`, `status.rs` and `ws.rs`.

**Secrets** (`relay-config/src/secretbox.rs`) are byte-compatible both ways with `app/secretbox.py`: the same `enc:v1:<kid>:<data>`
format, the purpose (`config:<field>`) as the GCM associated data, the same key ids, the same key stores (login Keychain, Windows
Credential Manager, or `secret.key` in the state folder; `RELAY_KEY_STORE=file|keyring`), the same fallbacks. A value Python sealed
opens in Rust and the reverse (`tests/config.rs` carries a value Python made; the other direction was checked with Python reading a
Rust-saved config). The keyring path (macOS Keychain, Windows Credential Manager) is written to Python's naming but only the file
store runs in CI; the Windows credential name is unchecked.

**Settings** (`relay-config/src/settings.rs`) load, validate and save config.json: defaults merged under the file, secrets opened on
load and sealed on save (a sealed value this computer cannot open is kept until a new one replaces it), a hand-typed secret sealed
at once, hot reload when the file's time changes, an atomic 0600 save, `replace` for removable entries, `redacted()` for the browser.
It does what `config.py` does on its own: ports (the panel never shares the viewer's), the languages and targets, the font, history
and lane clamps, the realtime and recording blocks, `host` and `admin_fqdn`. A block another Python module cleans (`audio_bus`,
`schedules`, `overlays`, `boards`, `panels`, `alerts`, `network`, `network_map`, `ai`, `metering`, `mixreport`, a module's own
settings, the legacy audio keys and `blocklist`) is **kept exactly as stored** until the issue that ports that module adds its
`clean`; so is a key nothing knows, in its place. `relay_core::Config` (the raw value the listeners read) stays; its `update` now starts
from the file as it is, so a module switch cannot undo what `Settings` saved since.

**The hub** (`relay-core/src/hub.rs`) has Python's channels, ring buffer, resync anchors every 20th delta, `Last-Event-ID` resume rules
(including the two resumes it refuses and answers with a snapshot) and finals-only feed, and the same frame bytes
(`id: <seq>\ndata: <compact JSON>\n\n`, key order `stream, lang, seq, delta, final, ts[, text]`). A frame is serialised once and the
same `Bytes` goes to every viewer. What differs: a subscriber is a bounded channel, one that falls 256 frames behind is dropped and
**its stream ends** (Python dropped it and left the connection waiting on heartbeats), so the browser reconnects and resumes; line
sinks run after the hub's lock is released; the blocklist is a `Redact` trait with a pass-through default, because `app/redact.py` ports
with captions (#659).

**Streams** (`relay-server/src/streams.rs`): `/stream` for `transcription`, `translation` and `status`, `/api/admin/status/stream`,
all with a 15 second heartbeat and `X-Accel-Buffering: no`, each a task that ends with the client or at shutdown. A module's own stream
(alerts, tally, lyrics, rundown) is `Streams::provide`d by that module when it is ported (#660, #661). The status feed's input is the
`Show` trait (`status.rs`), implemented by the engine, capture and panels as they move (#657, #659, #660); `Idle` until then.
`Accounts::require` is the guard for the admin stream (`session.view`).

**Websockets** (`ws.rs`): `serve(upgrade, shutdown, options, handler)` gives a handler a `Peer`; the pump pings, closes an idle socket
(1008), limits message size, closes with 1001 on shutdown and finishes a close as a handshake. The helper, intercom and remote intercom
routes (#497's hub, #662) are handlers on it.

**Mounted with the captions** (#659, "Live captions" below), which publish into this hub. The tests drive the
router on real sockets, including 500 held-open viewers (`five_hundred_held_open_viewers_all_keep_up`), the in-Rust counterpart of
`tools/stress.py sse`, which starts the Python app and so could not be pointed at these routes yet.


## Audio bus, routes and meters (#657)

`native/relay-audio` is `app/audiobus.py`, `app/routing.py`, `app/channels.py` and `app/metering.py` on `relay-bus` directly, with no
PyO3 between the routes and the engine. `relay-server` mounts the routes (`audio.rs`) and a loopback door for the Python app
(`internal.rs`, `pyapp.rs`). Two programs cannot both open the sound cards, so the server owns the engine and an app behind it
follows it.

| Python | Rust |
|---|---|
| `audiobus.normalize`, `first_setup`, `needs_setup`, `migrate_legacy_input` | `relay-audio/src/normalize.rs`: the same clamps, drops and `int()`/`float()` coercions, on JSON values, so config.json is read and written unchanged |
| `channels.py` (list, sync, ensure, merge, split, decline, forget, suggestions) | `channels.rs`, on migration 0014's tables |
| `routing.py` (wanted and actual, routes, presets, permissions) | `routing.rs`, on migration 0015's tables; a destination's module is a `Provider` |
| `audiobus.Bus` (apply, status, `play_to`, destinations, first setup) | `bus.rs`: `AudioBus` on `relay_bus::Engine` and the cpal backend, one supervisor thread, as the wheel's `Bus` did |
| `metering.Metering` | `metering.rs`: a `ProbeHub` probe per meter, up to 32 (one per lane) |
| the `/api/admin/audiobus*`, `metering*`, `routes*` and `network/channels*` routes | `relay-server/src/audio.rs`: the same permissions, fixed sentences, statuses and audit entries |

**The matrix cache (#648).** Python rebuilt the matrix with a query per channel on every page load (371 ms with a full bus). Here the
matrix is three queries, kept in memory, and the engine runs from it. It is invalidated by any write through this process (a route, a
saved matrix, a channel report: each has a generation number that goes into the cache key) and re-read at most [`MAX_AGE`] (2 s) after
the app behind the server writes a route. The routes in `relay.db` stay the stored truth, so either server reads them. Measured through
the panel's TLS with 32 lanes, three 8-channel outputs and 768 crosspoints: **p50 17.7 ms** (`tests/test_rust_audio.py`); in process, 6 ms.

**What stays Python until its module moves.** A module's gear: how to apply a route to it, read what it does, rename on it, and
which audio sources and outputs it registered. The server asks the app under `/api/internal/` (`app/front.py`, `pyapp.rs`) and refreshes
every 5 s, so a module switched on or off shows up. A module's network source or sender (NDI, Dante, AES67) is still opened and read by
Python: `app/audiobus_remote.py` keeps the API every consumer uses (`bus.lane(n).subscribe`, `play_to`, `output(id).inject`) and sends
it to `/internal/audio/*`: a lane is a streaming GET of raw float32, a source is POSTed to the engine, a sender is drained with `GET pull`,
and the state of both is POSTed back so the Audio bus page shows it. The door answers only a loopback peer with `X-Relay-Front`.

**Not done here.**

- The remote intercom (`app/modules/intercom_remote`) links its mixer to `audiobus.bus.engine`, a `relay_bus.Bus` in the same process.
  With the server owning the engine it has no such object; that follows when the intercom moves (#662).
- The status feed (`status.rs`) is mounted with the captions (#659); its `sound=1` meters (`Show::sound`) are the bus's
  `Metering::public`.
- PortAudio device labels ("Core Audio: Name") are mapped to cpal names by the part after the first `: ` and otherwise passed through;
  a device the engine cannot name is reported missing, as an unplugged one is. Not run on a real interface here (only the engine's fake
  sound card, and no sound card on the machine this was built on).

## Alerts, stage messages, panels and screens (#660)

`native/relay-show` is `app/alerts.py`, `app/panels.py`, `app/panelfw.py` and `app/screens.py` with no HTTP in the crate, and
`relay-server/src/show.rs` mounts the routes. The signage modules (`signage`, `signage_web`) are the rest of #660; they are below.

| Python | Rust |
|---|---|
| `alerts.py` settings (`clean_stored`, `validate`, messages, replies) | `relay-show/src/alerts/rules.rs`: the same clamps, the same fixed sentences, on JSON values, so config.json is read and written unchanged |
| `alerts.Alerts` (press, ack, expire, stage messages, streams) | `alerts/mod.rs`: one state machine behind a mutex; `Env`, `Store` and `History` traits are what it needs from outside |
| `panels.Registry` (check-in, feeds, rotation, lock, return, service mode, tags, firmware offers) | `panels.rs`: the same rules; operator changes take an `Update` where Python took keyword arguments |
| `panelfw.py` (image checks, the `panel-firmware/` store) | `firmware.rs`: reads and writes the files a Python Relay wrote; the same sentences for a refused image |
| `screens.py` and the screens, places and keys tables | `screens.rs`, on migration 0008's tables (a database the Rust server made itself has none, and the app behind it serves them) |
| `/api/alerts/*`, `/api/panels/*`, `/stream?stream=alert`, `/api/admin/alerts*`, `/api/admin/panels*` | `show.rs`: viewer-port routes with no login, admin routes behind `alerts.*` and `panels.*`, each writing the audit entry Python's gate wrote |

**Time is injected.** `Clock` gives the alert and panel timers a monotonic second count and the history a wall-clock stamp, so the tests
move a clock instead of sleeping.

**What a stalled reader costs.** A sender, panel or screen stream is a bounded queue of 16 frames. A reader that stops reading is dropped
and its stream ends, so the browser or panel reconnects and is told the state (Python closed it the same way).

**`/stream`.** Without the caption engine, only `stream=alert` and `stream=tally` are answered here (`relay-server/src/tally.rs`); every other feed is forwarded to the app, which still
publishes the captions.

**Not here yet, and why.**

- The Python modules that call alerts and panels do not start behind the server; the Rust modules do that work.
- The admin page's live updates for alerts and panels ride the admin status stream, which the caption engine still feeds in Python
  (#659). `GET /api/admin/alerts` and `/api/admin/panels` answer from Rust; the page sees changes when it asks.
- The Screens and Places admin routes, `/screen` and the board routes move with boards and signage.
- Planning Center's followed service types (a panel's `service_type`) are asked of the module, so until it is ported a panel cannot be set
  to a service through the Rust route.

### Boards (#660)

`relay-show/src/boards.rs`, `layout.rs`, `timewin.rs` and `schedules.rs` are `app/boards.py`, `app/layout.py`, `app/timewin.py` and the
part of `app/schedules.py` boards and screens ask: is a named schedule open now. They are pure functions on JSON values, so config.json is
read and written unchanged, and `tests/boards.rs` runs the rules of `tests/test_boards.py` that need no server (bounded loading, widget
settings checked against their definitions, pages, rotation, schedule rows, following, templates, create, update, export, import).

Two choices where Python asks something outside the crate:

- **Choices that come from outside.** The audio sources modules registered, and the channels a route button joins, are not known here, so
  those select fields are marked `"open"` and keep any plain string; Python would reset an unknown one to the default.
- **Schedules** are read as stored. The US zones' daylight-saving rule (since 2007) is in `schedules.rs`; a spring-forward time that does not
  exist moves to the next minute that does, and a repeated fall-back time takes the first, as Python's `localize` does. The windows
  the engine's scheduler runs on (`occurrences`, `windows`, `current_window`, `next_window`) are there too (#723); a schedule that adds the
  Planning Center plan's service times gets them from the module's `plan` capability.

**The board routes are not mounted.** `/api/admin/boards*`, `/board/<id>` and its data and press routes stay in the app, because each
needs something that is Python-only until #661: the widgets modules offer (lighting cues, ProPresenter follow), and the live state of the
screens asking for a board. Mounting the admin routes alone would drop module widgets from the Boards page's list. The rules are ready
for the day those routes move.

### Signage (#660)

`native/modules/signage` (`relay-module-signage`) is `app/modules/signage`: media, playlists, groups, screens, schedule slots, overrides,
takeovers, the alert banner, the player page and its event stream. It depends on `relay-core` only. What the server hands it through `Host`
(`provide_core` in `app.rs`): the database (`core.db`), the screens (`core.screens`, `relay_core::screens::ScreenDirectory`, implemented by
`relay_show::Screens`), the app folder (the player script), the addresses the machine is reached at, and, with the server's alerts, the alerts
flashing now. `relay_core::timewin` and `relay_core::schedules` (moved out of `relay-show`, which re-exports them) read days from Sunday = 0,
daily windows and whether a named schedule is open, with the US daylight-saving rule.

The module applies the Python migrations 0001 to 0004 itself the first time it starts (namespace `signage` in `schema_migrations`, as Python
records them), so either server reads what the other wrote. Uploads are named by their sha-256 and typed from their first bytes; a thumbnail is
made by the browser and only stored. `Host::note` writes the audit entry Python's `audit.note` wrote.

**What it offers while it is on, and what it is told (#763).**

- Each screen as an NDI page output (`ndi.outputs.signage`): `http://127.0.0.1:<port>/signage/<slug>`. NDI asks without waiting, so
  signage keeps the list and reads it again after a change (and every 5 seconds, for a screen renamed on the Screens page). NDI looks
  every 2 seconds for an output that is on but only now offered, or gone, so a module that starts after it is still sent.
- Where it picks named schedules (`schedules.used.signage`) and its Boards widgets (`signage.takeovers`, `signage.return`).
- The server tells it which port its listener opened (`core.listener_ports`, `serving.listener_bound`): a screen's address, the
  "restart Relay" notice and the health line use that port.
- There is no slide source to port: `signage.source.propresenter_slide` is only the example in `sources.py`. ProPresenter's announcement
  slides reach signage as media and a playlist ([ProPresenter](#propresenter-667)).

**Devices running the signage app (#1143, #1144, `devices.rs`).** `apps/signage-android` and `apps/signage-apple` find the screens' port in Relay's network
announcement (`net/announce.rs`: one TXT entry per module listener, `signage.screens=<port>`) and post their own random key to
`/signage/_/device`. An unknown key is answered with a code, kept in memory while the device keeps asking; an admin enters it on the
Screens tab with a screen, which stores the key's SHA-256 in `signage_devices`. From then on the answer is the screen's address, so
another screen is chosen in Relay. The key protects only that choice: screens are public by address.

A backup copy of a deleted file is removed once every kept `relay-*.db` snapshot is newer than the deletion.

### Signage: web pages and YouTube (#660)

`native/modules/signage_web` (`relay-module-signage_web`) is `app/modules/signage_web`: saved web pages and YouTube links, the checks that a
site allows being framed or a video embedded, and the two signage sources that play them. It depends on `relay-core` only. `links.rs` is
`links.py` (address cleaning, YouTube ids, what the player is told, framing headers, the saved list in config.json `signage_web`, so either
server reads what the other wrote); `check.rs` is the fetch and the two checks; `lib.rs` is the module and its four admin routes behind
`signage_web.view` and `signage_web.manage`, each writing the audit entry Python's route wrote.

While the module is on it provides `signage.source.web_page` and `signage.source.youtube` (`relay_core::screens::SignageSource`) and
withdraws them when it stops, so signage plays, describes and offers the links without naming this crate; a removed link or a switched-off
module makes a playlist skip the item, as in Python.

**Checks never reach into the network Relay runs on.** Every hop of a check (the address, then each of up to three redirects) resolves the
host with `relay_core::net::resolve_all` and is refused unless every address is public (`check::is_public`: not private, loopback,
link-local, shared, documentation, reserved or multicast, IPv4-mapped IPv6 judged as its IPv4). The connection then goes to the address that
was checked, not to a second lookup of the name, through `Host::net()` for the `signage_web` traffic class, so it leaves by the port the
operator assigned. TLS is checked against the bundled roots.

The "Web & YouTube" tab and `signageweb.js` are declared by the module (`admin_pages`, `tab_of: "signage"`, #719) and drawn by the server.
`tests/test_signage_web.py` stays as the check of the Python module until it is retired (#664).

### Planning Center (#666)

`native/modules/planning_center` (`relay-module-planning_center`) is `app/modules/planning_center`: the Personal Access Token client, today's plan
and its LIVE state (the follower), the Service feed, panels' Next / Previous / Take control / Release, the rundown for /screen, and plan files and
text slides for signage. It depends on `relay-core` only. Settings are read and cleaned as Python does, so an existing `config.json` loads
unchanged; the secret is sealed by the server's store. (The issue says OAuth; the Python module signs in with a token, and so does this.)

| Python | Rust (`modules/planning_center/src/`) |
|---|---|
| `planningcenter.py` `Client`, `pick_plan`, `timers`, `clean_stored` | `client.rs` (`Services`, one `Op` per call, so a test answers from a table), `plan.rs`, `settings.rs` |
| `pclive.py` `Follower` | `follower.rs`: same timers and rate sharing; time zones by `jiff` with its bundled database |
| `servicefeed.py`, `pccontrol.py` | `feed.rs`, `control.rs` |
| `rundown.py` | `rundown.rs` |
| `signagesync.py` | `signagesync.rs` (`PlanSync`) |
| `routes.py` | `routes.rs`, including the viewer-port press route and the two feeds |

What core gained: `relay_core::caps` (the plan, the panels, signage content, the directory, the channels, feed extras), `relay_core::text`,
`SettingsStore::replace` (a save only merges, so a key could not be removed), and `Module::streams` / `Module::stream`, which the server hands to
`/stream` while a module is on. The server provides the panels capability with its alerts; signage provides its content capability
while it is on, and the module's `pc_text` source and plan capability only while Planning Center is on.

**Not here yet, and why.**

- **Directory and channels** are `relay-server/src/modcaps.rs`: `DirectoryStore` (`app/directory.py`'s teams and positions, kept in
  `directory_items`, read again when `plan.changed` is announced) and `ChannelList` (core's channels, `relay-audio`'s registry, read again when any
  channel was written or after a second, since the app behind the server writes the same tables; a merged-away ref still working). The server provides them
  as `core.directory` always and `core.channels` whenever `relay.db` has the channels tables. Their methods are plain functions over a copy that the caller brings up to date with `refresh().await` first. People
  links (`person_links`) are not ported: nothing in the module asks for them.
- **Python consumers of `plan.*`** (ProPresenter's link and `drive`, crew, parent paging, YouTube, mixers) still reach the Python module's
  names; `PlanCap` is what Rust consumers will use, and `drive` and the Publishing and Check-Ins calls come with them.
- **Events.** `Host::listen` / `announce` / `withdraw_all` are the Rust `modules.listen` / `announce`. Planning Center announces `plan.changed`
  (the directory reads the teams again) and `plan.offered_changed` (the server pushes the panels' status, whose `service` list now comes from the
  module's `PlanCap`); it hears `directory.changed` while on and rewrites the names saved in the rundown. Crew, the ProPresenter link and
  wireless mics listen the same way when they are ported.
- **The admin page's "who pressed"** is "Admin page": the module is not told the signed-in user's name.
- `/stream?stream=service` and `rundown` are served only where `/stream` is mounted (with the captions).
- Run against a real Planning Center account, read-only (2026-11-28, `tests/live.rs`, `--ignored`, token in `PCO_APP_ID` / `PCO_SECRET`): service types, time zone, the token's person, plans, teams, items, team members, needed positions and plan files all answer. The LIVE presses (Next, Previous, Take control, Release) have not been tried: per the Nov 10 learning they go only on a throwaway plan.

### ProPresenter (#667)

`native/modules/propresenter` (`relay-module-propresenter`) is `app/modules/propresenter`: the follower of ProPresenter's live stream, the lyrics and
timers feeds, control, the lobby rotation, the slide view and its public `/stage` page, slide-note tags, announcement slides and tag layers for signage,
the link to Planning Center, and songs. It depends on `relay-core` only. Settings are read and cleaned as Python does (`computers`, `primary`, `link`,
`lobby`, `view`, `signage` and the rest), so an existing `config.json` loads unchanged; ProPresenter has no secret to seal.

| Python | Rust (`modules/propresenter/src/`) |
|---|---|
| `propresenter.py` `Client`, `Splitter`, `cue_*` | `client.rs`: one client, every request through `Host::net()` for the `propresenter` class; a GET that acts is `action`, and view-only refuses every write before a socket opens |
| `propresenter.py` `Follower`, `LyricsFeed`, `TimersFeed`, `discover` | `follower.rs`, `feeds.rs`, `discover.rs` (mDNS on a routed UDP socket) |
| `propresenter.py` `clean_*` | `settings.rs` (`relay_core::timers` holds the timer check panels and ProPresenter share) |
| `ppcontrol.py`, `pplobby.py`, `ppview.py` | `control.rs`, `lobby.rs`, `view.rs`; the routes are `routes.rs` and `routes_ctl.rs` |
| `slidetags.py`, `tagactions.py`, `signagetags.py`, `signagesync.py` | `slidetags.rs`, `tagactions.rs`, `signagetags.rs`, `signagesync.rs` |
| `plmatch.py`, `pclink.py` | `plmatch.rs` (difflib's ratio, written out), `pclink.rs` |
| `ppfile.py`, `ppsongparse.py`, `ppsongs.py` | `ppfile.rs`, `songparse.rs`, `songs.rs` |

**What other modules and core now offer each other** (all by name, `relay_core::caps`; nobody names a crate):

- Planning Center provides `plan.link` (`PlanLink`: the followed plans with their items and LIVE state, and `drive`, which moves LIVE the way a panel's Next
  and Previous do and **never takes control**) and listens for `plan.feed_refresh`. ProPresenter provides `propresenter.feed_extra` (which plan item it has up).
- ProPresenter provides `propresenter.offers` (what a panel may pick: the lyrics, the timers), `board.follow.propresenter` (what a board set to follow it reads),
  and `signage.layer.tag`. It asks for `signage.control` (screens, groups, playlists, pushes, live views, takeovers), `signage.content` (the library), `tag.action.<name>`
  (`light`, `obs` and `reaper` are provided by those modules when they are ported; the server provides `capture-start`, `capture-stop`, `lyrics`, `captions`,
  `lang` and `alert`, `relay-server/src/tagacts.rs`), `core.panels` (a panel's own timer thresholds) and `core.helpers`.
- Events: `alerts.stage` (an alert on the stage display, and its end), `panels.timers_changed`, `presentation.up` (REAPER's song markers), `plan.changed`.
- Signage resolves the tag layer above an operator's override and the schedule (`Store::resolve`) and provides `signage.control`.

**Songs.** The `.pro` file is built the way Python builds it: message types made at run time from `app/modules/propresenter/pro7/pro7.desc` with
`prost-reflect`, and one slide ProPresenter exported (`lyric_slide.bin`) cloned for each slide. Both files are compiled in (`include_bytes!`), so the program
needs no path to them. A PDF lyric sheet is read with `lopdf` (0.48; before 0.47 it has RUSTSEC-2026-0187, a stack overflow from deeply nested objects,
and this is a file a signed-in user uploads; what a page unpacks to is capped for the same reason) and laid out by each run's position, so a chord printed above a lyric stays above it; a file that makes the
reader panic is "could not be read". Reading runs off the request's thread.

**Not here, and why.**

- **The helper hub.** The module asks for `core.helpers`, which the server provides ([The helper hub](#the-helper-hub-762)).
- `capture-start` and `capture-stop` tell the scheduler (`manual_start`, `manual_stop`) as the Start and Stop buttons do (#723): a stop inside a scheduled window holds that window.
- Not run against a real ProPresenter. The fake is a real HTTP server that models what the live-test notes record (chunked stream, missed pushes, heartbeats,
  one unknown stream path failing the whole request, playlists found by exact name), and the Python tests' scenarios are ported onto it.

### OBS Studio (#668)

`native/modules/obs` (`relay-module-obs`) is `app/modules/obs`: one held obs-websocket 5 connection per OBS computer (up to four) for the scene, the outputs,
health, scene switching (also through studio mode, the tablet scene screen and a slide tag's `obs=`), start and stop of the stream, recording and replay
buffer, audio meters and mute, the admin preview, alerts, tally, and captions sent into the stream. It depends on `relay-core` only. Settings are read and
cleaned as Python does (`machines`, and `passwords` as one sealed JSON string), so an existing `config.json` loads unchanged.

| Python | Rust (`modules/obs/src/`) |
|---|---|
| `client.py` | `proto.rs`: the handshake, requests and events over a TCP stream from `Host::net()` for the `obs` class and `tokio-tungstenite` (`client_async`). Written against OBS's protocol directly: `obsr` and `obws` were not adopted, because the module needs six request kinds' worth of raw JSON and a connection that goes through the routed network port. |
| `service.py` `Machine` | `machine.rs`: state, polling, health, events, outputs, captions, snapshot |
| `service.py` `Service`, `clean_*` | `service.rs` and `settings.rs` |
| `routes.py` | `routes.rs`: the admin routes and the scene screen, each behind the permission Python asked and writing the audit entry Python wrote |

**What core now offers modules** (all by name, `relay_core::caps`): `core.streams` (the stream status, provided with the captions),
`core.alert_buttons` (the operator's alert buttons, while alerts run here), `core.hub` (the caption hub, whose line sink sends captions), `core.tally`
(the server's shared tally, #754), and `Host::record`, an audit entry with nobody signed in behind it. The listener
puts each request's client address in `relay_core::access::Peer`, which the scene screen limits by. The captions engine now announces `stream.started` and
`stream.stopped` to the Rust modules as well as to the app, and OBS provides `tag.action.obs` and `gear.obs`, whose channels are each connected computer's
scenes (video sources).

**What changed and why.**

- **The scene screen is `/obs/screen?obs=<computer>&key=<key>`**, not `/screen?obs=...`: the server does not own `/screen`, which Python serves and which
  calls the Python module's hook. A tablet's old link keeps working only while the app's OBS module is on. The admin page gets the new link from its route.
- "The stream stopped by itself" says how long ago, not the clock time: the module has no zone to format it in.
- Core records the scenes of the computers that answer; one that is off keeps the scenes core already has, not marked missing.

**Not here.** Tally and the `/screen` hook, above. Not run against a real OBS from this Mac; the fake is a real WebSocket server that speaks the handshake, the requests and the events
the Python tests' scenarios use, and those scenarios are ported onto it.

### Dante (#674)

`native/modules/dante` (`relay-module-dante`) is `app/modules/dante`: it finds the Dante devices on the network, keeps one record per device by its Dante name, checks
each control port (ARC), reads clocks and subscriptions, watches levels (a device's multicast heartbeat, or a request that makes a hardware box push its meters),
raises problems once and clears them, and lets a permitted operator change a receive subscription (confirm, undo, locks, saved presets). It depends on
`relay-core` only. It keeps nothing in `config.json` (`clean` is `{}`); history, stars, locks and presets are in `relay.db`, in the tables Python's migrations
made (the module applies `0001_monitor.sql` and `0002_routing.sql` itself, under the namespace `dante`, the first time it starts). The admin page, its script and
its permissions are Python's, unchanged.

| Python | Rust (`modules/dante/src/`) |
|---|---|
| `arc.py` | `arc.rs`: the layouts, every request through `Host::net()` for the `dante` class; the write packets match Dante Controller's byte for byte |
| `heartbeat.py`, `metering.py` | `heartbeat.rs`, `metering.rs`: parsers plus one task each (a stop aborts it, so nothing waits on a thread) |
| `core mdns.py` (Dante's part) | `mdns.rs`: the questions go out the `dante` class's port, or one socket per real local address when it is unrouted |
| `service.py` | `inventory.rs` (folding mDNS answers), `service.rs` (scan, probe, levels, the loops, `gear_list`) |
| `monitor.py`, `routing.py` | `monitor.rs`, `routing.rs`: devices stay JSON objects, so the page reads exactly what it read |
| `inputs.py`, `walk.py` | `inputs.rs`, `walk.rs`: pure functions |
| `routes.py` | `routes.rs`: a refusal is `{"detail": sentence}` with Python's status |

**What core now offers modules**: `core.interfaces` (`InterfacesCap`: this computer's ports, addresses and MACs, to tell "this computer" from another one and to name the
meter requests' sender), `AlertButtons::cancel` (the stage alert button named "Dante" is raised once and ended when the last problem ends), and
`Authorizer::who` / `Host::who` (the signed-in user's name, for "by <who>" in the history). Dante provides, while it is on, `gear.dante`, `audio.input_labels`,
`dante.routing` and `nosound.dante` (`relay_core::caps`): the Rust server has no network map, input picker or "No sound?" walk yet, so these are offered by name and
read by nobody until it does.

**What changed and why.**

- **The meter and heartbeat listeners are tasks**, not threads that a stop joins; stopping the module while Relay runs does not wait for a socket timeout.
- **A gear group names no gear id** (`gear` is `null`): core's gear registry is Python's.
- **Meter requests name the address the meter socket is bound to**, as Python's do: with no Dante network port chosen that is 0.0.0.0, which a hardware box cannot push to.
  Choose the Dante port on the Network page for levels from stage boxes.

**Not run against real gear from this Mac.** The fakes are real UDP sockets on loopback: a Dante device that answers the clock, receive-list, counts, info and
rate requests and takes both write formats (the 0x3010 packet and the 0x3410 page), a heartbeat sender, a box that pushes meters, and an mDNS responder that
announces a device, so a whole scan runs. The six Python test files' scenarios are ported onto them, along with the byte-for-byte captures of real packets.

### REAPER (#669)

`native/modules/reaper` (`relay-module-reaper`) is `app/modules/reaper`: one UDP socket per REAPER computer (up to four) speaking REAPER's OSC control surface, to
start and stop recording with the service, drop a named marker for each song and stage message, run any REAPER action, arm and mute tracks, and warn when no track
is armed, an expected one is not, or an armed one goes silent. It depends on `relay-core` only. Settings are read and cleaned as Python does (`machines`; nothing is
secret), so an existing `config.json` loads unchanged, and the admin page, its script, its styles and its permissions are Python's, unchanged.

| Python | Rust (`modules/reaper/src/`) |
|---|---|
| `osc.py` | `osc.rs`: encode and decode OSC 1.0 (int32, float32, string; bundles opened to a depth of four). Written from the protocol, not copied: `reaper-rs` binds REAPER's C++ extension API, which Relay's network control does not need |
| `client.py` | `client.rs`: the `Link`, a UDP socket from `Host::net()` for the `reaper` class (bound to 127.0.0.1 when REAPER is on this computer) and the state REAPER reports |
| `service.py` `Machine` | `machine.rs`: auto-record, the checks, the alarm, the snapshot |
| `service.py` `Service`, `clean_*` | `service.rs` and `settings.rs` |
| `routes.py`, `__init__.py` board widgets | `routes.rs`; `lib.rs` for the manifest, the widgets and the hooks |

**What core now offers modules** (by name, `relay_core::caps`): `StreamBoard::on_air` (any source on the stream status says on air), `core.schedule_open` (a window of the
schedules picked for the engine is open now) and `core.stream_running` (Start is pressed), both provided while the captions engine and its scheduler run here
(with the captions); the event `alerts.message_sent` (a stage message was sent); `UdpOptions::recv_buffer`, because a refresh
is a burst of about 3,000 messages and Python asked for 4 MB. REAPER offers `tag.action.reaper` (a slide tag's `reaper=`), `reaper.recording` (what core's
`control_recording` asks for: `record`, `stop`, `marker`, `action`, with where it came from, written to the audit log), `gear.reaper` and `board.widgets.reaper`, all
only while it is on, and listens for `presentation.up` and `alerts.message_sent`.

**What changed and why.**

- Opening a computer's socket (which looks its name up) happens in the computer's own task, so the module is on at once; a taken listen port is tried again every
  5 s, as before. A name that cannot be found now says so ("Could not find studio.local.") where Python said the port was taken.
- A fresh tokio socket is not writable until the driver has seen it, so `open` waits for that once and sends are then `try_send_to`: sent once and never retried.

**Not here.** Board button presses (the Rust boards have no press hook: the widgets are offered and `Service::board_press`
is written and tested, to be wired when they do). Not run against a real REAPER from this Mac; the fake is a real UDP socket that answers as the stock pattern file
does, and the Python tests' scenarios are ported onto it.

### Blackmagic (#670)

`native/modules/blackmagic` (`relay-module-blackmagic`) is `app/modules/blackmagic`: up to 16 devices of three kinds, each with its own connection and status. An
ATEM switcher over its UDP protocol (tally on the camera screens; cut, auto, fade to black, program and preview, downstream keys, macros), a HyperDeck over its
text protocol (record, stop, play, the clip and the time left) and a Videohub over its text protocol (routes, labels, locks, saved presets). It finds Blackmagic gear
on the network (mDNS, and a probe of the subnet when asked) and follows a device whose address changed by its unique id. It depends on `relay-core` only. Settings are
read and cleaned as Python does (`devices`, `cables`; nothing is secret), so an existing `config.json` loads unchanged, and the admin page, its scripts, its styles
and its permissions are Python's, unchanged.

| Python | Rust (`modules/blackmagic/src/`) |
|---|---|
| `atem_protocol.py`, `atem_client.py` | `atem.rs`: the packets and commands as pure functions, and the client (in-order acknowledgement, holding what arrives early, reliable sends resent until acknowledged, a new session after a quiet spell), over a `Host::net()` UDP socket for the `blackmagic` class. Written from the protocol, not copied |
| `textclient.py`, `hyperdeck.py`, `videohub.py` | `textlink.rs` (one TCP connection, a growing wait after a drop, a ping, a quiet link cut) and the two `Wire` state machines in `hyperdeck.rs` and `videohub.rs`, which read bytes and say what to send, so they are tested with no socket |
| `discovery.py` | `discovery.rs`: the mDNS wire format and the sorting of what answered, the search itself and the subnet probe (the probe's networks are the /24 of each of this computer's addresses, or of the routed port's) |
| `drawings.py` | `drawings.rs`: both faces of each device and its connectors |
| `service.py`, `routes.py`, `__init__.py` | `service.rs`, `routes.rs`, `lib.rs` and `settings.rs` |

**What core now offers modules**: the name `gear.blackmagic` (`relay_core::caps::GEAR_BLACKMAGIC`), a `GearFeed` provided while the module is on: its devices for the network
map, and the connectors and video channels of each connected one. A switcher's tally goes to `core.tally` when a server holds it.

**What core keeps (#665).** As in Python, a device's name, model, drawing, place and order are core gear (`blackmagic:<id>`), a connector note is that gear's port
note, a cable is a core cable and a Videohub's presets are core salvos scoped `blackmagic:<id>`; `config.json` keeps what is needed to reach a device. The module
reaches them through `core.gear` (`relay_core::gear`) and `core.routes`, and registers its Videohub outputs as route destinations (`book.rs`, `service.rs`). Without
those capabilities, or while the database is down, everything stays in `config.json` and moves to core the next time core answers. What a Rust release from before
this saved in `config.json` moves the same way: a typed name replaces the gear's, a default name ("Switcher 2") does not, and a note is kept only where the
connector has none. The order set on the page in such a release is not kept; the gear's order wins.

**What changed and why.**

- **A rename on the Network page** of a Videohub channel goes to the router's own label (`gear.rename.blackmagic`).
- **The subnet probe** takes the /24 of each address; Python used the prefix length when it was longer (a /28 stayed a /28). `core.interfaces` carries no prefix length.

**Not run against real gear from this Mac.** The fakes are real sockets on loopback: an ATEM that answers the hello, dumps its state with the second packet first,
acknowledges commands and goes deaf on request; a HyperDeck that greets, answers each command and refuses one on request; a Videohub that sends its prelude, takes
route, label and lock blocks and answers ACK or NAK. The Python tests' scenarios are ported onto them, and the real mDNS records the switchers sent on 2026-11-16 are
read as they were. The mDNS search itself (multicast) is not run: the tests swap in the answers.

### Lighting cues (#671)

`native/modules/lighting` (`relay-module-lighting`) is `app/modules/lighting`: up to eight lighting programs at once, each behind one cue interface (`backend.rs`), and up to twenty cue
pages of buttons that an operator, a tablet screen (no sign-in: the page's own key is its whole authority), a board or a ProPresenter slide tag fires, once, never retried. It
depends on `relay-core` only. Settings are read and cleaned as Python does (`programs`, the sealed `passwords` string, `pages`), so an existing `config.json` loads unchanged,
including one from before #484 (one program's fields flat beside the pages) and before #421 (a page with no grid). The admin page, its script, its styles and its permissions are
Python's, unchanged.

| Python | Rust (`modules/lighting/src/`) |
|---|---|
| `backend.py` | `backend.rs`: the `Backend` trait (list, press, release, level, state, test, close), the four programs' `Kind`s and what each needs, and the one UDP send both OSC programs use. A test adds a fake program with `backend::register`, as Python's `BACKENDS` took one |
| `vista.py`, `lightkey.py`, `osc.py` | `vista.rs`, `lightkey.rs`, `osc.rs`: OSC over a `Host::net()` UDP socket for the `lighting` class. Every number in a Vista id is checked against the console's limits before anything is sent, and Lightkey refuses the OSC pattern characters so a press cannot reach every cue |
| `qlcplus.py` | `qlcplus.rs`: QLC+'s web API over a routed TCP stream with `tokio-tungstenite`, a short connection per press and one held connection that follows pushes and re-reads on quiet |
| `thelightingcontroller.py` | `tlc.rs`: the Live API's line protocol over a routed TCP stream, the list read by a small scanner (no entity or DTD is followed, 100 KB at most), a held connection that reconnects with a growing wait |
| `service.py`, `routes.py`, `__init__.py` | `service.rs`, `routes.rs`, `lib.rs`, `settings.rs` and `layout.rs` (`app/layout.py`'s `clean_style`, `clean_grid`, `place`, `from_percent`: the shared layout schema a cue page's look and place are checked by) |

**What core now offers modules**: nothing new. The module provides `tag.action.light` (a slide-note tag `[relay:light=Walk-in]` fires the cue of that name on a page, recorded as a system
entry "from a ProPresenter slide tag") and `board.widgets.lighting` (the cue button and which cues are lit) while it is on, and takes both back when it is switched off.

**What changed and why.**

- **The screen is at `/lighting/screen?lighting=<page>&key=<key>`**, not `/screen?lighting=`: the Rust server has no `/screen` hook (the Python app's `screen_pages.lighting`), so, like
  OBS's, the module serves its own page. The page is the Python template's HTML; the press and state routes (`/lighting/_/press/<page>`, `/lighting/_/state/<page>`) and the
  script are unchanged. The link the admin page shows is the new one.
- **A board's lit button reads what the program last said** (`Backend::cached_state`: QLC+ and the controller keep a held copy; the others report no state), because the board's data
  hook is not async. Python asked the program.
- **A failed connection is one fixed sentence**, not the route's own words with the port it went out through (`netsock.failure`): `RouteError` carries a generic sentence for a refused
  connection. A UDP socket that cannot be made still says why.
- **Not here:** `configured` and board presses (the Rust boards have no press hook: `board_press` is
  written and tested, to be wired when they do).

**Not run against real programs from this Mac.** The fakes are real sockets on loopback: a UDP receiver that decodes the OSC, a WebSocket server that answers QLC+'s commands and pushes
function changes, and a TCP server that speaks the Live API (login, list, presses, faders, pushes). The Python tests' scenarios are ported onto them, and the held connections are
cut to show each comes back by itself.

### UniFi (#678)

`native/modules/unifi` (`relay-module-unifi`) is `app/modules/unifi`: it reads the church's UniFi Network console, read-only, with an API key (and a local user for the
live event stream): internet health with 30 days of history, the gear's ports, PoE and firmware, Wi-Fi quality, NDI and Dante traffic from the console's flows, its
change log, and who is on the network (joins, roams, leaves). It depends on `relay-core` only. Settings are Python's (`host`, `port`, `site`, `api_key`, `fingerprint`,
`username`, `password`, `probe_target`, `poll_s`, `away_s`; `api_key` and `password` are sealed), so an existing `config.json` loads unchanged, and the four admin pages
(tabs of the core Network page), their script, their styles and the two permissions are Python's, unchanged. The history is in `relay.db`, in the tables Python's migration
made (the module applies `0001_wan.sql` itself, under the namespace `unifi`, the first time it starts).

| Python | Rust (`modules/unifi/src/`) |
|---|---|
| `controller.py` | `controller.rs`: HTTPS to the console through `Host::net()` for the `unifi` class, rustls with the certificate checked against the saved fingerprint on every connection; the client list from v2, then `stat/sta`, then the integration API |
| `readings.py` | `readings.rs`: pure functions over the console's JSON; everything stays a JSON object, so the page reads exactly what it read |
| `presence.py` | `presence.rs` |
| `history.py` | `history.rs`: sqlx over the same two tables, and the TCP probe of the gateway and an outside address |
| `service.py` | `service.rs`: the poll loop, the parts on their own schedules, the event stream and what the page, health and the network map read |
| `routes.py`, `__init__.py` | `routes.rs`, `settings.rs`, `lib.rs` |

**What core now offers modules**: the name `gear.unifi` (`relay_core::caps::GEAR_UNIFI`), a `GearFeed` provided while the module is on: its switches, access points and gateway
and the clients with the switch port each is on. Who is on the network is `unifi.presence` (`PresenceCap`, which the crew module already reads), offered while the module is on.

**The certificate.** Relay never turns verification off silently. With no saved fingerprint the connection is checked against the public roots; when that fails
because the certificate is not trusted, the page is given its SHA-256 fingerprint (read over a connection that sends nothing), and only an admin's `POST .../trust` with that
exact fingerprint saves it. A saved fingerprint replaces the roots: the handshake accepts any certificate, still checking its signatures, and the fingerprint is compared before
a single request is sent, so a different certificate is "changed since it was trusted". The event stream is checked the same way, before the cookie is sent.

**What changed and why.**

- **A refused connection says the same sentence for every cause** ("Relay could not reach the controller at <host>."): `RouteError` is generic, and Python's `netsock.failure` wording
  for a route that is down is not carried over.
- **The public roots are `webpki-roots`**, not the computer's certificate store, as Planning Center's client does; a console with a certificate from a private authority is trusted by
  its fingerprint.
- **The event stream stops with the module**: a stop aborts its tasks and then signs the local user out once, so it does not wait on a socket.

**Not run against a real console from this Mac.** The fake is a real TLS server on loopback with a fresh self-signed certificate, answering the paths a UCG Max on Network
10.6.109 answered (values made up), and an event stream that takes the sign-in cookie and sends the frames a test pushes. `test_unifi.py`'s scenarios are ported onto it: cleaning
what an admin types, the certificate (untrusted, pinned, changed), the three client APIs, presence, the readings over the recorded answers, the history, the admin routes with their
audit entries, and switching the module off and on while Relay runs.

### YouTube (#673)

`native/modules/youtube` (`relay-module-youtube`) is `app/modules/youtube`: whether the church's channel is live and how many are watching (in the shared stream status),
its live streams scheduled ahead of time (weekly rules and the plans of Planning Center service types, bound to a stream key), and each stream's link written into the Planning
Center Publishing episodes the operator linked. It depends on `relay-core` only. Settings are Python's (`account`, `client_id`, `client_secret`, `live_s`, `idle_s`, `schedule`,
`links`, `created`; `account` and `client_secret` are sealed), so an existing `config.json` loads unchanged, including rule days saved before #522 (Monday = 0), which are renumbered
as they are read. The admin page, its two scripts, its two styles and the three permissions are Python's, unchanged.

| Python | Rust (`modules/youtube/src/`) |
|---|---|
| `service.py` `clean_settings`, `public`; `schedule.py` `clean_schedule`, `clean_links`, `clean_created` | `settings.rs` |
| `app/oauth.py` (Connect, wait, refresh, disconnect) with `service.py`'s `Google` provider | `relay_core::oauth` (#1130), which knows no service: the device flow (RFC 8628) with the church's own app, and relay-cloud's start / result / refresh with Relay's; the tokens in the `account` setting. `account.rs` describes Google to it |
| `netsock.fetch` | `http.rs`: hyper and rustls through `Host::net()` for the `youtube` class, the public roots |
| `service.py` `Service` | `service.rs`: the check loop (every `live_s` while YouTube or another stream is on air, `idle_s` otherwise), quota, health, the stream status entry |
| `schedule.py` `Planner` and its pure functions | `schedule.rs`: rule times, titles, which broadcast an episode gets, creating and binding broadcasts, sending links |
| `routes.py` and `oauth.add_routes` | `routes.rs`; the account's routes are `relay_core::oauth::routes` |

**What core gained, and from whom.** `relay_core::caps::PLAN_API` (`PlanApi`, `PlanServices`): the connected Planning Center account's service types, plans, Publishing channels and
episodes, and the call that puts a video link on an episode's times. Planning Center provides it while it is on (`planning_center/src/publishing.rs`, over new `Client::channels`,
`episodes`, `episode_times`, `set_episode_video` and a JSON `PATCH`); the YouTube module reads it by name, as Python's `using("plan.api")` did, and an answer is Planning Center's
fixed sentence, never its reply. The stream status entry gained `viewers`, and `StreamBoard::others_on_air(source)` says whether a stream other than the asker's is on air (how often
YouTube checks).

**What changed and why.**

- **The audit entries of a finished sign-in carry no actor.** `Connected YouTube` and `YouTube stopped accepting Relay's sign-in` are written with `Host::record`, which takes no actor and no
  detail; the name of whoever pressed Connect is in the first one's text and in the account's `connected_by`. The routes' own entries (connect start, disconnect, client, schedule, links, send) name the caller.
- **A refused connection says the same sentence for every cause** ("Could not reach YouTube."): `RouteError` is generic, and Python's `netsock.failure` wording for a route that is down
  is not carried over.
- **A time that does not exist** (a rule at 02:30 on the night the clocks go forward) is made at 03:00 the same day, where Python's `zoneinfo` made 03:30.
- **A second Relay makes no second broadcast.** The planner takes a broadcast already scheduled within 45 minutes of a service before it makes one.

**Not run against real Google from this Mac.** The fake is a real HTTP server on loopback (the module is told to talk plain HTTP to it in tests only) answering the paths the Python
module's `FakeGoogle` and `FakeYouTube` stood in for. `test_youtube.py`'s and `test_youtube_schedule.py`'s scenarios are ported onto it: cleaning what is saved, connecting through relay-cloud
and the device flow, the channel's name, live broadcasts and viewers, quota and every refusal, how often it checks, the admin routes with their permissions and audit entries, creating and
binding each service's broadcast once, taking one made in Studio, sending a link once and on Send, the Publishing calls, and switching the module off and on while Relay runs.

### NDI (#658)

`native/modules/ndi` (`relay-module-ndi`) is the `app/modules/ndi` module on `relay-ndi` directly, so no frame enters Python. It is the
only NDI there is: `app/modules/ndi` keeps its manifest, permissions, page, scripts, styles and saved settings (the server draws `/admin`
from them, and the app's config cleaning would drop `modules.ndi` if the module went), and starts nothing. Without the Rust server NDI is
off and the page says so. In it: discovery,
one receiver per source, the MJPEG viewer (JPEG encoded in Rust at `view_fps`), multiviews, analysis, the router and its presets, test
patterns, page outputs in headless Chromium, browser listening and NDI sound on the bus. Its settings keep config.json's keys and limits
unchanged.

- **Core capabilities it uses.** Routes (`relay-core/src/routes.rs`, with `import_salvo` for old presets) carry the router's outputs; lanes
  (`relay-core/src/lanes.rs`) carry NDI sound to and from the 32-lane bus; the tally board (`TallyBoard::cameras`), the plan (`PlanCap`) and the
  alert buttons give a multiview its tally border, its "next service" countdown and the stage alert.
- **Hooks for other modules** (`relay-core/src/ndi.rs`, `hooks.rs`). `NdiHooks` is provided as `ndi`: `sources`, `subscribe` (a shared receiver,
  frames borrowed for the call) and `register_output` (a sender of the caller's own). A caller looks it up each time and gets nothing while NDI is
  off. `gear.ndi` is a `GearFeed`, and `board.widgets.ndi` (`BoardWidgets`, `widgets.rs`) offers the four board widgets (`ndi.summary`,
  `ndi.sources`, `ndi.source`, `ndi.view`) and what each shows. Nothing in the server draws module widgets on a board yet; the capability is
  what Boards will read.
- **Picture detail** (`view_bandwidth`, `high` or `low`, default `high`). Low takes NDI's reduced-size stream for the viewer and multiviews
  only; analysis and the router always take the full picture. A feed keeps the receiver it opened with until its last viewer leaves, and a
  low receiver reports no frame size, so the sources list takes it from the scan.
- **Routes.** `PUT /api/admin/ndi/settings` validates like Python's and re-scans; `PUT /api/admin/ndi/bridge` keeps the booth's Bridge machines
  and checks each Host's port (`bridge.rs`: `check`, `via`, `start_text`). The snapshot carries `bridge` and `restart_needed` (the SDK reads
  servers, mDNS, groups and extra addresses once, when it loads). `/ndi/view/{source}` and `/ndi/multiview/{id}` are drawn through
  `core.pages` with the same templates Python used. `panel_prefixes` keeps `/ndi` on the operator port.
- **Old routes.** Routes and presets saved before core routes (#544) move into core on the first start, once (`Router::migrate`); the old
  `routes` and `salvos` keys are emptied after, and the move is tried again at the next start when the database is down.
- **Page outputs.** The status carries the CPU Chromium and its helpers used over the last two seconds, as a percent of one core (`ps` where
  there is one, 0 on Windows). Transparent pages are screencast as PNG, which keeps alpha: 47 frames a second at 720p against 15 to 20 with
  screenshots.
- **Tests.** `tests/` has the module against fakes (receivers, senders, Chromium for the page tests, routes in memory), properties
  (`properties.rs`) and `admin_routes.rs` for the routes with the permission check. `cargo mutants` on `bridge.rs`, `widgets.rs` and the
  settings and Bridge routes leaves no mutant alive.
- **Proved on real NDI.** `tests/loopback.rs` runs a sender, the finder, the receiver, the viewer's JPEG, the service's scan and the hooks
  (`register_output`, `subscribe`) against the runtime, and skips without it. The runtime ships in NDI Tools: point `NDI_RUNTIME_DIR_V6` at a
  folder holding its `libndi` (on a Mac, an NDI Tools app's `Contents/Frameworks`). NDI names a source `<machine> (<name>)`, so a test matches
  the end of the name. Destroying a sender under a call that is sending makes the runtime raise a C++ exception and abort the process; `Sender`
  holds a read lock across each send and `close` takes the write lock, with a test that closes under a live sender. Not yet run against real
  cameras: the router and the bus sound, and the Done-when load below.
- **Load measurement** (`tools/stress.py http --rust --loaded --ndi 1080:N`, `NDI_RUNTIME_DIR_V6=...`, 2026-11-28, N 1080p30 cameras
  each its own sender process, 32 lanes patched, three 8-channel NDI outputs, 32 meters, the six pictures open; one MacBook running the cameras,
  the server and the load generator):

  | cameras | Python 10 workers | Python 50 | Rust 10 | Rust 50 (canary p99) |
  |---|---|---|---|---|
  | 6 | 106 req/s | 204 (271 ms) | | 429 (41 ms) |
  | 8 | 288 | 278 (50 ms) | 755 | 442 (47 ms) |
  | 10 | 284 | 266 (46 ms) | 731 | 386 (43 ms) |

  The canary p99 is far under 100 ms in every Rust run, and the server used 111% CPU mean against 183% for Python and 19% with no cameras at
  all. The 537 requests a second at 50 workers is **not reached**: the same load with no cameras gives 511, so the load generator (one Python
  process sharing the machine with the cameras) is the ceiling at 50 workers, not the server. Measure again from a second machine to show
  the 3x; the numbers above were accepted as enough (2026-11-29) and the Python NDI code and the `RELAY_RUST_NDI` switch were removed. The stress harness switches NDI on in the first config under
  `--rust` (the server starts only the modules that are on when it starts) and lifts the per-address limits, which would refuse one
  address's load.

## Live captions (#659)

`native/relay-captions` is `app/redact.py`, `app/realtime.py`, `app/transcribe.py`, `app/texttranslate.py`, `app/recorder.py`,
`app/exporting.py`, `app/demo.py`, the part of `app/audio.py` after the source, and what `app/engine.py`, `app/stream.py` and
`app/modules/captions` do with them. `relay-server/src/captions.rs` mounts the routes. The room's audio is a lane of the Rust bus.

| Python | Rust |
|---|---|
| `redact.Redactor` | `redact.rs`: the same rules over `char`s (Python matches with one look-behind regex; the regex crate has none), as the hub's `Redact`. A property test checks a banned word is never on screen however the text is cut into deltas. |
| `RealtimeSession` and `ScribeSession`'s event handling | `transcript.rs`: when a line is committed, with no socket and no clock of its own (the caller passes the time) |
| `RealtimeSession._run` (connect, hello, audio, backoff) | `session.rs`, over `Connect` (two channels), so a test is a scripted server and the real one (`net.rs`) is a TLS WebSocket through `Host::net()` for the `translation` class |
| `transcribe.py` (`Backend`, `resolve`, the OpenAI and Scribe sessions) | `transcribe.rs`: a `SessionSpec` (URL, handshake, first frame, how audio goes) for each backend; a module registers its own with `Backends::register` |
| `TextTranslator`, `aimodels.resolve` | `translate.rs` (one request per language, all at once, in order, a backlog sent as one) and `aimodels.rs`, over `Chat` |
| `Recorder`, `exporting.py` | `recorder.rs` (the run directory Python wrote, `meta.json` and `lines.jsonl`) and `exporting.rs` (transcripts, pairs, fine-tune file, zip) |
| `AudioCapture`'s meter, gate, `soxr` resample, consumers | `capture.rs`: a windowed-sinc resampler, the speaking gate with its 320 ms lead-in, and a queue per session that evicts its oldest frame and counts it |
| `Engine`, `Stream`, `Pipeline` | `engine.rs`: `Captions`, over `Settings`, `Capture`, `Chat`, `Connect` and `Outside` |
| `demo.py` | `demo.rs` |
| `/api/admin/status`, `start`, `stop`, `target/{t}`, `/api/targets`, `/api/admin/recordings*`, `/stream`, `/api/admin/status/stream` | `relay-server/src/captions.rs`, each behind the permission Python asked and writing the audit entry Python's gate wrote |

**What changed and why.**

- **The capture is a tap on a bus lane, at 24 kHz**, converted on the bus's reader thread (`AudioBus::open_tap_at`). Python opened a sound card
  itself; here the bus owns it, so an unplugged input is the bus's to report and there is no reconnect loop in captions.
- **Times are in the one Relay zone** (config `timezone`), not the computer's: run ids, transcript times and the exports. The two agree
  on every install that set its zone to the computer's.
- **A settings change takes effect in the route** (#724): `POST /api/admin/config` is the server's, with Python's `CONFIG_PERMISSIONS` table
  (every field checked before any is saved) and its sentences. A changed lane, language or `realtime` block calls `Captions::restart`;
  `stream_captions` calls `apply_parts`; the AI models page and the keys call `apply_ai`, which moves the translator only; a saved blocklist is
  written, applied to the hub and reported (`blocklist_report`) in the same answer; a changed time zone is set in the captions' clock and wakes the
  scheduler (#723). The `config` it answers is the app's own `config.redacted()` (`/api/internal/config/redacted`,
  so each module still shows its own view of its settings), or this server's when the app does not answer. `GET /api/admin/ai` and
  `GET /api/admin/ai/models` (Vercel's catalogue, and OpenRouter's under `openrouter` once its key is saved; each kept an hour, a failed fetch keeps the last list) are the server's too. Hand-editing
  `blocklist.txt` still reloads it (`watch_blocklist`, as the app's `_watch_blocklist`); nothing else polls config.json.
- **JSON is written compact** (`lines.jsonl`, the pairs and fine-tune files); Python put a space after each `,` and `:`. Either reads the same.
- **A fatal error stops retrying** in both the session and the translator, as in Python; the translator's HTTP errors are `HTTP <status>: <detail>`
  (the same text `is_fatal` reads), and its other failures are fixed sentences, not an exception's text.

**Found while porting.** The backoff test caught that the first draft never reset the one-second backoff after a good connection; the
property test on the line-committing rules found nothing wrong with Python's, but its first draft assumed passthrough text comes out unchanged,
which `tidy` (closing up spaces) does not do, in Python either.

**Not here yet, and why.**

- The server still tells an app behind it `stream.started` and `stream.stopped` (`/api/internal/stream/announce`) and reads its pills and health
  (`/api/internal/captions/outside`), though the app's modules do not start there; both go with the app (#665).
- **The schedule that starts and stops the stream** is the server's (#723, below), and the app's own scheduler stands down behind it.
- Python's `portaudio` and `lane` capture sources are dropped, not missing (#778). The app's own captions read only a bus lane (#599): its `lane`
  source is what the Rust tap does, and its `portaudio` source opens nothing and only names a sound device for the pickers. A card is captioned by
  patching it to a lane. The app turns an older config's `audio_source`, `audio_device` and `input_channel` into that lane when it loads it;
  the server does the same once, to the file, at start-up and after an import (`upgrade.rs`, #664).
- Not run against the live Vercel gateway or OpenAI from this Mac, as Python's Scribe session was not either (its wire format is the
  `@ai-sdk/gateway`'s); the tests run the real clients against local HTTP and WebSocket servers, and the session loop against a scripted one.

## The scheduler (#723)

`relay-server/src/scheduler.rs` is `app/scheduler.py`; the windows it runs on are `relay_core::schedules` (`occurrences`, `windows`, `current_window`,
`next_window` and `fmt_instant` of `app/schedules.py`, with the US daylight-saving rule). It ticks every 5 seconds, reading `engine_schedules`,
`schedules` and `timezone` from config.json each time (the file is re-read when it changes), and starts and stops the captions engine's stream:
a window that opens starts it, one that ends stops what the scheduler started, a Stop pressed inside a window holds that window (`manual_stop`
from the Stop button and the `capture-stop` tag) until a Start (`manual_start`), a session started by hand outside any window is never stopped, and
a schedule changed under a live session releases it to the operator. A start the engine refuses (no key, no audio) is retried on the next tick;
in rehearsal mode (`RELAY_DEMO=1`) a scheduled start is skipped. The hold is in memory only, as in Python.

- **The status** (`status.schedule` on the admin status, as `scheduler.status()` was) is built here, and `/api/internal/captions/outside` no
  longer carries `schedule`. It is pushed on the admin stream when what it shows changes (the active schedule, who started the session, the hold, the
  next start and stop).
- **Planning Center service times** a schedule adds (`plan_times`) come from the module's `plan` capability while it is on (`PlanCap::times`). With
  the Planning Center module still in Python, a schedule has only its own windows here.
- **The app's scheduler stands down** behind the server (its tick returns at once), and
  `/api/internal/scheduler/poke` is gone: a saved time zone calls the server's own scheduler.
- **The Schedules page's routes are the server's too** (`schedules_routes.rs`): `GET`, `POST`, `PUT` and `DELETE /api/admin/schedules*` behind
  `schedules.view` and `schedules.manage`, with `app/schedules.py`'s checks and sentences (`relay_core::schedules::validate`) and the audit entries
  the app's table wrote. A save is written to config.json and the scheduler looks again at once. "Used by" is the engine, the boards, each module
  that offers `schedules.used.<module>` (`ScheduleUsers`; signage, crew and NDI do) and the app's own modules (`/api/internal/schedules/used`),
  each line once; a schedule that is used is refused with a 409. A date is read as `YYYY-MM-DD` only (Python 3.11's `fromisoformat` also takes `20261122`).

## Viewer pages, overlays, preferences and /healthz (#767)

The first slice of the remaining core routes.

- `viewer.rs`: `/`, `/transcription`, `/translation`, `/both`, `/present`, `/screen`, `/status`, `/tally`, `/overlay`, `/overlay/{oid}`,
  `/healthz` and `/api/admin/overlays*` (rules in `relay-show/src/overlays.rs`). Mounted with the captions, which say what is live and
  own config.json's writes; `/alert` needs the alerts too, since its sign-in rule is theirs.
- `/screen?<param>=...` that a module serves (`obs`, `lighting`) is sent on (307) to the module's own screen page, offered as
  `screen_pages.<param>`.
- `GET`, `PUT` and `DELETE /api/admin/me/prefs*` are always served (`accounts/page.rs`, `relay-auth/src/prefs.rs`), and not audited.
- A request counts as on the operator port when it came over TLS.

- `modules_routes.rs`: `GET /api/admin/modules` and `POST /api/admin/modules/{mid}`, only with no app behind the server (`--upstream`
  unset), because the app holds the modules that are not in Rust. The captions are not in that list: they are not a module here.
- `screens_routes.rs`: `/api/admin/screens*` and `/api/admin/places*`. Signage's players are
  linked and made through `SignageContent::screen_path` and `ensure_screen`.

- `system_routes.rs`: `/api/admin/state`, `/api/admin/urls`, `/api/admin/devices`, `/api/admin/nosound` (the walk is in
  `nosound.rs`) and `/api/admin/mixreport*`. The report's rules, files and recorder are in
  `relay-audio/src/mixreport.rs`; its sessions are named in the Relay time zone, as the captions' runs are, not the machine's.

- `boards_routes.rs`: `/board/{bid}`, its `_/data` and `_/press/{item_id}`, and `/api/admin/boards*`, with no app behind
  the server, because the app holds the widgets of modules that are not in Rust. A module offers its
  widgets as `board.widgets.<id>` (`board.fetch.<id>` too when its data has to wait), its presses as `board.press.<id>` and what a
  board can follow as `board.follow.<source>`. A press writes the module's own audit entry.

- `network_routes.rs`: the Network page (`/api/admin/network`, `map*`, `cables*`, `classes*`, `ports*`; `channels*` is in
  `audio`), with no app behind the server, because a module's devices, connectors and channels are asked for by name
  (`gear.<id>`, `gear.rename.<id>`). The gear registry and the map's pure rules are `relay-show/src/gear.rs` and `netmap.rs`,
  on the tables the Python migrations make; discovery is `net/mdnsscan.rs`; Test is `netsock::probe`. What modules say is
  written down every 5 seconds and when the cables are read.
- `connections_routes.rs`: `/api/admin/connections*`, with no app behind the server. The transports are the `relay-links`
  crate: serial (TCP, UDP, local port), Modbus (TCP and RTU) and MQTT 3.1.1 (plain and TLS), written on core's `Net` so their
  traffic follows the Network page. An MQTT password is sealed in `relay.db` as Python seals it.

A port's link speed comes from the OS (`ifconfig` on macOS), a route says "changed" until its listener has moved and its
module has been told, and Intercom offers its talk channels as `gear.intercom`. Mark and space parity work on Linux and
Windows (`relay-links/src/parity.rs`, the crate's only `unsafe` is the Windows call); macOS refuses them, as the app does.

No module opens a saved connection yet (in either server), so `state` is null and there are no shared handles; the first module that needs
one brings them. Nothing here has been tried against real serial, Modbus or MQTT hardware.

## Server hardening (#691)

Caddy is gone and nothing sits in front of Relay, so the server limits and filters requests itself. It is built once, in Rust, as
layers on the axum router of every listener (viewer, panel and each module port): `relay-server/src/harden/`. It is core, not a
module: nothing in it talks to another product. The Python server keeps what it has until cutover (#665).

| Part | What it does | Where |
|---|---|---|
| Body size | `Content-Length` over the cap is a 413 before the route runs; a chunked body is counted on the stream and cut at the cap (the client is told 413). A route that takes files (`upload_prefixes`) has the larger `upload_bytes` | `harden/body.rs`, `layer.rs` |
| Timeouts | hyper's `header_read_timeout` (also the idle time of a kept-alive connection) and `max_buf_size` for the header size; a body that sends nothing for `body_timeout_s` is cut (408). The TLS handshake keeps its own 10 s | `net/serve.rs`, `body.rs` |
| Connections | A permit per accepted socket, before any handshake: one address may hold `conns_per_peer` on the panel and `conns_per_viewer` on the viewer and module ports, and `conns_total` is for all addresses across every listener, lowered to what the open-file limit leaves. The last sixteenth of it (at most 128) is kept for the panel and this computer. This computer's own connections are not capped per address, because the tunnel and a reverse proxy open one per client they serve. TCP keepalive drops a client that left without closing | `harden/conns.rs`, `net/serve.rs`, `net/openfiles.rs` |
| Host | The `Host` must be a name or address Relay knows: loopback, this machine's addresses, its host name, the admin name, the panel certificate's names, the `<name>.local` Relay announces, the names a module that is on adds (`Module::hosts`: remote access adds its tunnel's public host name) and `security.allowed_hosts`. Refreshed with the network every tick. Anything else is a 421 (DNS rebinding); an HTTP/1.0 request with no `Host` passes, because no browser sends one | `harden/hosts.rs` |
| Origin | A write (anything but GET, HEAD, OPTIONS) and every websocket upgrade that carries an `Origin` must name the page's own authority, or one in `security.allowed_origins`; else 403. A client that sends no `Origin` is not a browser page and passes | `hosts.rs`, `layer.rs` |
| Rate limits | One table for every listener, a sliding window per class and address: `login` (sign-in forms), `token` (only requests the server answered 401 with a bearer token count), `pairing`, and a `default` for every other route. 429 with `Retry-After` | `harden/rate.rs` |
| Lock-outs | `relay-auth`'s `Lockout` is kept in `lockouts.json` beside config.json (owner-only), so a restart does not forgive a guesser, and counts per account (20 failures from any addresses) as well as per address (5) | `relay-auth/src/lockout.rs` |
| Headers | `nosniff`, `Referrer-Policy: same-origin` (`no-referrer` makes a browser post forms with `Origin: null`, which the Origin check refuses), `X-Frame-Options: SAMEORIGIN` and the Permissions-Policy on every port, a refusal included (no HSTS: with a certificate Relay made itself it would remove the browser's way past the warning) | `layer.rs` |
| CSP | On every HTML page: `default-src 'self'`, `object-src 'none'`, `frame-ancestors 'self'` (`/screen` on the viewer port adds every port of the name it was opened at, since signage screens frame it from theirs; a signage screen may also frame and connect to other sites), and `script-src 'self'` plus the SHA-256 of each inline `<script>` the page carries (JSON data blocks excluded). An injected script has no hash and does not run. Styles allow `'unsafe-inline'`, because the templates still use `style=` attributes | `harden/csp.rs` |
| Log | Every refusal (kind, address, path without its query, time) is counted and kept (the last 500). `Accounts` writes its lock-out refusals to the same log | `harden/reject.rs` |
| Security page | System > Security (`GET /api/admin/security`, `settings.view`, no new permission): which protections are on, the limits in force, who is locked out, the counts and the recent refusals. Read-only | `harden/routes.rs`, `app/static/security.js` |

The limits are config.json's `"security"` object, all optional, read again every tick (a few seconds), clamped so a typo cannot turn a
protection off: `body_bytes` (1 MiB), `upload_bytes` (512 MiB), `upload_prefixes`, `header_bytes` (16 KiB, at least 8 KiB),
`header_timeout_s` (10), `body_timeout_s` (30), `conns_per_peer` (128), `conns_per_viewer` (512), `conns_total` (2048), `rate` (`{"login": [10, 60], "token": [20, 60],
"pairing": [20, 60], "default": [1200, 60]}`, count and seconds), `allowed_hosts`, `allowed_origins` and `csp` (true). A Relay reached by
another name (a tunnel, a port forward) lists that name in `allowed_hosts` and its origin in `allowed_origins`.

**Page flag.** The Security page exists only where the Rust server draws `/admin` (it passes `hardening` to `admin.html`); the Python
server draws no such page, so the template is unchanged for it and the recorded renders still match.

**Decided.**
- No Caddy and no signature WAF; limits, allow-lists and strict parsing cover a LAN tool. For a Relay on the internet, put Cloudflare
  Tunnel plus Access in front (an optional module that runs `cloudflared` is a separate issue).
- Inline scripts are allowed by hash, not by `'unsafe-inline'`: `crew/join.html`'s one inline `onerror` became a listener, because an
  inline handler has no hash.
- An account locks after more failures (20) than an address (5), so a stranger cannot lock someone out with a few tries; the cost is
  that a determined one still can for ten minutes. The sign-in delay (750 ms a failure) already caps a guesser per address.
- A request from a loopback peer (the tunnel, a proxy) is counted under the last `X-Forwarded-For` address, as the accounts do, so remote
  viewers do not share one allowance as `127.0.0.1`. The last one is what the proxy added; those before it are the client's own words
  (`relay_core::access::client_ip`).
- Rate limits are by address in the tower layer. The per-account counts live in `Lockout`, where the username is known; the layer cannot
  read a form body without buffering it.

**Tests.** `native/relay-server/tests/hardening.rs` sends each bad request to a running listener (oversize and chunked bodies, a slow
header, a slow body, oversize headers, too many connections, a wrong Host, a cross-site write and websocket, bursts past each limit) and
waits on the log's own change signal, never a sleep. `tests/test_rust_hardening.py` does the same to the real server in front of the app.
`tests/e2e/csp.e2e.ts` loads the panel, the crew pages, the viewer pages and the overlay in a browser, requiring no CSP violation and
that an injected script does not run.

### Alert events out (#682)

`native/modules/alert_events` (`relay-module-alert_events`) is `app/modules/alert_events`: a webhook (POST JSON, `http://` or `https://`) and an OSC message (UDP) when an alert or
stage message is sent or an alert is acknowledged, and the alert state Bitfocus Companion reads (`GET /api/admin/alert-events/state`). It depends on `relay-core` only. The settings
(`alert_events`: `webhook`, `osc`) are Python's, so an existing `config.json` loads unchanged; the admin page, its script and the two permissions are Python's, unchanged.

| Python | Rust (`modules/alert_events/src/`) |
|---|---|
| `events.py` `clean_stored`, `validate`, `body`, `osc_message`, `osc_for` | `events.rs` |
| `events.send_webhook` through `netsock.urlopen` | `http.rs`: hyper and rustls through `Host::net()` for the `alert_events` class; any status of 400 or more is "The webhook answered with an error." |
| `events.send_osc` through `netsock.udp_socket` | `service.rs`: `Host::net().udp`, the address looked up through core |
| `AlertEvents` (listener, queue of 64, worker) | `service.rs`: the listener only queues; one worker sends in order; a full queue drops the event and says so |
| `routes.py` | `routes.rs`: `/api/admin/alert-events`, `/test`, `/state` |

What it needed from core: `core.alert_events` (`AlertEventsCap`: `listen(name, f)`, `unlisten(name)`, `buttons()`), provided by the server with its alerts. It listens while it is on and stops
listening when it is switched off.

Two small differences from Python: the webhook body is compact JSON (no space after `:` and `,`), and a redirect from the webhook is not followed. `tests/test_alert_events_live.py`
is the black-box half of `tests/test_alert_events.py` against the Rust server; the rest of that script (the listener on the app's own `Alerts`) stays until the app is removed (#665).

### Parent paging (#681)

`native/modules/parent_paging` (`relay-module-parent_paging`) is `app/modules/parent_paging`: a kids worker taps a child on their room's page (`/paging/<secret>`, no sign-in, the link is the key)
and the child's Check-Ins security code goes to a ProPresenter message, never the child's name. It depends on `relay-core` only. The settings (`parent_paging`: `mode`, `message`, `token`,
`timeout_min`, `rooms`) are Python's, so an existing `config.json` loads unchanged; the admin page, its script and style, the room page's template and the three permissions are Python's, unchanged.

| Python | Rust (`modules/parent_paging/src/`) |
|---|---|
| `paging.py` `clean_stored`, `clean_room`, `new_room`, `room_by_secret` | `settings.rs` (a link's secret is compared without stopping at the first difference) |
| `checkins.py` | `checkins.rs`: the rooms and a room's kids, `Cache` of 20 seconds that keeps the last good list when a read fails |
| `paging.py` `Pager`, `with_token`, `_pp_refusal` | `pager.rs`: the pages in memory, one write to ProPresenter at a time, a fixed sentence for each way it fails |
| the worker (`start`, a round every 5 seconds or when poked) | `lib.rs`: one task that expires pages and syncs; `stop` ends every page |
| `routes.py` | `routes.rs`: `/api/admin/parent-paging/...` and `/paging/<secret>/...` |

What it needed from core and the other modules, by name, so none imports another:

| Capability | Offered by | What for |
|---|---|---|
| `plan.checkins` (`PlanCheckins`: `connected`, `get(path, params)`) | Planning Center while it is on | the Check-Ins reads, under the saved token; only plain `/check-ins/...` paths are reachable |
| `propresenter.messages` (`ProMessages`: `read`, `put`, `post`, `action`) | ProPresenter while it is on | read a message, write its token, trigger and clear it; only `/v1/message/...` is reachable, and view-only mode refuses a write before it leaves |
| `Registry::all_panel_prefixes` | the server | `/paging` is answered on the HTTPS operator port only: the server's port gate now adds every module's `panel_prefixes` to the app's |

A failure crosses a capability as a short kind and status (`Failure`), and the module turns it into its own fixed sentence. The room page also answers 404 through the remote access tunnel
(Cloudflare's headers) and for a link an admin has replaced. Mounted always, like YouTube: both capabilities are asked at the moment of need, so with Planning Center or ProPresenter off nothing is
paged and the module's health says which is off.

Differences from Python: the health sentence for rooms and pages is made once per count; the audit entry for a page has no `detail` (`Host::record` takes none).
`tests/test_parent_paging_live.py` is the black-box half of `tests/test_parent_paging.py` against the Rust server (Planning Center and ProPresenter cannot be reached from a test, so the page reaching ProPresenter is
covered by the crate's tests and `propresenter/tests/messages.rs`).

### Tally Arbiter (#672)

`native/modules/tally_arbiter` (`relay-module-tally_arbiter`) is `app/modules/tally_arbiter`: it joins a Tally Arbiter server as a listener client, the way a tally light does (no login),
and shows the tally it serves (ATEM, OBS, vMix and others) on Relay's camera screens. Each Tally Arbiter device is a camera, numbered in the order the server lists them, so a
number moves when that list changes; an admin can pin a number to one device's id (#1226, `proto::pinned`), and a pinned number whose device is not listed is left out of the tally, never given to another device. It depends on
`relay-core` only. The settings (`tally_arbiter`: `host`, `port`, and `pins` only when there are some) are otherwise Python's, so an existing `config.json` loads unchanged; the admin page, its script and the two permissions are Python's,
unchanged, and so are the routes' answers (a refusal is `{"error": ...}`, not `{"detail": ...}`).

| Python | Rust (`modules/tally_arbiter/src/`) |
|---|---|
| `listener.py` `clean_settings` | `settings.rs` (Python's `strip` and the host pattern, by hand) |
| `encode_event`, `decode`, `cameras_from` | `proto.rs` |
| `Listener` over `netsock.websocket_session` | `listener.rs`: `Host::net()` for the `tally_arbiter` class, `tokio-tungstenite` over the routed stream; the same waits (`Timing`), a growing backoff, and a fixed sentence for why it is not connected |
| `Service` | `service.rs`: publishes into `core.tally` while connected and clears it when not, on stop and on detach |
| `routes.py` | `routes.rs`: `GET /api/admin/tally-arbiter`, `PUT /api/admin/tally-arbiter/settings`, `PUT /api/admin/tally-arbiter/pins` (`{"n", "device"}`, an empty `device` unpins) |

What it needed from core, all new with this port:

- **The tally** (`relay_show::tally::Tally`, `app/tally.py`): the shared state the switcher modules publish into and the camera screens read. The server provides it as `core.tally` and
  answers `/stream?stream=tally` (the whole state now, again on each change, and every five seconds) with no switch (#754; `relay-server/src/tally.rs`, or the caption engine's `/stream` when
  it runs). The OBS and Blackmagic modules publish into it too. A
  camera that carries a `channel` ref shows that channel's name (`tally::follow_names` hands the names over, #753); the Blackmagic module puts the ref on
  each ATEM camera once the input's channel has been recorded.
- **`Module::test`** (with `has_test`): the connection test. A module that has one gets `POST /api/admin/modules/<id>/test` from the registry (409 while it is off, behind `modules.manage`);
  one without it leaves the route to the app.
- **`Module::network_changed`**: the server compares, at each look, where each running module's traffic class (named like the module) goes out by, and tells the module when that moves.
- **`Health::detail` is a `Cow<'static, str>`**: `Health::new` still takes a fixed sentence, and `Health::owned` takes one built at run time (the camera count), still the module's own words.

`tests/test_tally_arbiter_live.py` is the black-box half of `tests/test_tally_arbiter.py` against the Rust server (a real WebSocket server stands in for Tally Arbiter, and the camera screens'
feed is read on the viewer port); the rest of that script stays until the app is removed (#665).

### Open Sound Meter and ProdMesh RTA (#675, #684)

`native/modules/open_sound_meter` and `native/modules/prodmesh_rta` (`relay-module-open_sound_meter`, `relay-module-prodmesh_rta`) are `app/modules/open_sound_meter` and `app/modules/prodmesh_rta`: Open Sound Meter hears the
level an Open Sound Meter install broadcasts over UDP (multicast or plain), ProdMesh RTA follows a remote analyser over a WebSocket, and both publish what they read as a source in core's metering so boards and the status
feed show it next to Relay's own meter. Each depends on `relay-core` only. The settings (`open_sound_meter`: `group`, `port`, `weighting`, `response`, `warn_db`, `limit_db`; `prodmesh_rta`: `url`, `warn_db`, `limit_db`)
are Python's, so an existing `config.json` loads unchanged; the admin pages, their scripts and the permissions are Python's, unchanged, and so are the routes' answers (a refusal is `{"error": ...}`).

| Python | Rust |
|---|---|
| `open_sound_meter/listener.py` `clean_settings` | `settings.rs` (Python's `strip`, `float()` and the multicast pattern by hand) |
| `parse_packet`, `_flatten`, `_pairs`, `_slot` | `packet.rs`: the same tolerant reading, in the same order (the first of two keys that mean the same wins) |
| `Service` | `service.rs`: a UDP socket from `Host::net()` for the `open_sound_meter` class, read by a task; the same counters, the five kept samples, the same health and test sentences |
| `prodmesh_rta/client.py` `clean_settings`, `parse_message`, `_find` | `settings.rs`, `message.rs` (a `null` under a matching name ends the search at that level, as in Python) |
| `Client`, `Service` | `client.rs`, `service.rs`: `Host::net()` for the `prodmesh_rta` class, `tokio-tungstenite` over the routed stream (through rustls for `wss://`), the same waits (`Timing`) and a fixed sentence for why it is not connected |
| `routes.py` (both) | `routes.rs`: `GET /api/admin/<id>`, `PUT /api/admin/<id>/settings` |

What they needed from core, all new with this port:

- **`core.metering`** (`MeteringCap`: `register`, `unregister`, `publish`): provided by the server with its audio bus, from `relay_audio::metering::Metering`, which already held the sources, the
  staleness rule and the clamping. The two modules are mounted only then; without it the app's own meters keep the boards and the app's modules keep the job. A module registers its source when it is switched on and
  withdraws it when it is switched off.
- **`UdpOptions::group`**: a socket that receives a multicast group (`netsock.multicast_socket`). It is bound by the group's address (a socket bound to the port's unicast address never hears a group on Linux or macOS; Windows
  binds the interface's address) and joins the group on the class's network port, so the routed class and the pin work as for any other socket.

A packet or message arriving is not a reading (#1223): both keep when the last usable level came apart from when anything came, and say so as `feed` (`never`, `unrecognized`, `signal_only` for ProdMesh, `receiving`, `lost`),
`feed_detail` and `reading_age` in their answers; the connection test passes only while `receiving`. A low level is a reading.

Differences from Python: the ProdMesh client starts its backoff again after a connection that was made (Python's grew for the life of the module); the address check is by hand where Python used `urlsplit`, so a port out of
range is not checked at the settings (it fails when it connects); the listener's error is the router's fixed sentence, as `netsock.failure` gave.
`tests/test_sound_modules_live.py` is the black-box half of `tests/test_sound_modules.py` against the Rust server (a real UDP socket and a real WebSocket server stand in for the two products); the in-process script stays until
the app is removed (#665). Multicast delivery is not tested end to end (CI runners have no multicast route); the crates' tests cover the unicast path and `relay-server/tests/netsock.rs` covers the group socket's binding.

### Talkback (#680)

`native/modules/talkback` (`relay-module-talkback`) is `app/modules/talkback`: the crew's talkback mic, transcribed on a session of its own, apart from the caption feed. It depends on `relay-core` only. The settings
(`talkback`: `lane`, `backend`, `source_language`) are Python's, so an existing `config.json` loads unchanged; the admin page, its script and the three permissions are Python's, unchanged, and so are the routes' answers (a
refusal is `{"error": ..., "key": ...}` with a 409).

| Python | Rust |
|---|---|
| `service.py` `clean_settings` | `settings.rs` |
| `TalkbackEngine` | `service.rs`: the ring of 200 lines, the listeners, the second stream of billed seconds kept across restarts, the same sentences, health and test |
| `routes.py` | `routes.rs`: `GET /api/admin/talkback`, `PUT .../settings`, `POST .../start`, `.../stop`, `.../restart` |
| `modules.provide("talkback.lines", ...)` | `core.caps::TALKBACK_LINES` (`TalkbackLines`: `recent`, `subscribe`, `lanes_of`, `follow`) |

**Reconnect catch-up (#844).** `ring.rs` keeps the 200 newest finished lines. Each has an `id` (also sent as `seq`, its older name) that starts at 1 and only goes up, a `ts` (seconds since the epoch) and its `text`; the same
fields are in the `line` event (which also carries `epoch`), in `recent`, and in the admin state's `lines`. Ids are **not** kept across a restart: they start at 1 again and the server names each run with an `epoch` (a string, in the
admin state and on every `line` event). `GET /api/admin/talkback?since=<id>&epoch=<epoch>` answers with the usual state, except that `lines` are the lines after `id`, each once, oldest first, and a `catchup` block says how it went:
`{since, lost, reset}`.

- `lost` is how many lines after `since` left the ring before the client asked (so it cannot be given them). A client older than the ring gets what is left and `lost > 0`.
- `reset: true` means the ids the client holds are not this run's: the `epoch` it sent differs (the server restarted), or `since` is ahead of the newest line. `lines` is then the whole ring and `lost` is 0; the client drops what it held.
- Without `epoch` only the "ahead of the newest" check is made, so a client should always send the one it last saw. Without `since` the answer is the newest 50 lines and `catchup` is `null`. A `since` that is not a whole number is a 400.
- The state always has `epoch` and `last_seq` (the newest id said so far, 0 before the first), so a page learns both on its first load. #95's `Last-Event-ID` replay uses the same ids and epoch.

**Push to talk from a panel (#827).** `talk.rs` serves `POST /talkback/_panel/talk` on the viewer port: the panel's
`talk_key` (`PanelDirectory::talk_key`, given while the operator ticks "This panel may talk"), a new press id and a
rising sequence number on every chunk, so a captured request cannot be replayed. Tunnel headers are refused. A press
opens a session of its own with `Transcription::open_fed`, ends on release, after 30 seconds or after 3 seconds with
no chunk, and each finished sentence is a line in the chosen lane under the panel's name. The module tells the panel
registry which lanes to offer through `core.caps::PANEL_TALK`; they are offered only while a panel may talk. No audio is stored.

**More than one lane (#842).** Talkback runs a list of lanes, for example production, audio and camera party lines. Each lane (`service.rs` `Lane`) has its own bus lane tap, transcription session, ring of text, status, health
and billed seconds; `Service` holds them and the few things they share (the listeners, the epoch, the retired lanes' billing, and the two rules below). Each lane starts, stops, restarts and fails on its own, and a start that
is refused on one lane does not stop the others.

- **Settings** are `{"lanes": [{"id", "name", "lane", "backend", "source_language", "shared_ok", "follow", "lead_min", "stop_min", "also_stop"}]}` (`settings.rs`; the last four are the schedule's, #841), one to eight lanes. An older config (`lane`, `backend`, `source_language`) loads as one lane with id `talkback`
  and name "Talkback" and the same values, and `Service::bind` saves it back with `replace` so the old keys are really removed; loading again changes nothing (`properties.rs` holds this for any stored value). `id` never
  changes, so renaming a lane keeps its transcript; a lane saved without a good id is given `lane-<n>`.
- **Routes.** The five routes of the one-lane days answer as they did: `GET` and `PUT .../settings` read and change the **first** lane (a body with `lanes` is the whole list), and `POST .../start`, `.../stop`, `.../restart`
  act on every lane (a refusal is the answer only when no lane could be started). `POST .../lanes/<id>/start|stop|restart` runs one lane (404 for an id that is not there); the same three permissions apply. The state keeps
  `settings`, `status`, `lines`, `catchup` and `last_seq` for the first lane (or `?lane=<id>`, which also scopes `?since=`: ids count within a lane) and adds `talk_lanes` (each lane's `settings`, `status`, newest `lines` and
  `last_seq`), `totals` (lanes, how many listen, combined seconds and cost) and `limits`. Old `lanes` in the state is still the bus's lanes to pick from.
- **Lines and events** carry `lane_id` and `lane_name`; `talkback.lines` `recent` is all lanes by time (see `docs/modules.md`).
- **Two lanes, one bus lane.** A settings change that puts two lanes on one bus lane is a 409 with `key: "lane_shared"` and the lanes involved unless every lane on it has `shared_ok: true` (the page asks the operator and sends it
  again). A start is refused (`lane_taken`) when another lane that is listening has that bus lane and they have not both agreed, which also holds for a hand-edited `config.json`.
- **The cap.** `Transcription::max_sessions` (core, default 4; the captions' own sessions are not counted) is how many Talkback sessions may listen at once. A start past it is refused (`too_many`); the state's `limits` has
  `max_sessions`, how many listen now and `cost_per_hour` (the captions' backend, from `plan`'s `price_per_hour`), and the page shows them in the confirm before a lane is added. A restart is not a new session.
- **Changing settings while lanes listen** restarts only the lanes whose bus lane, backend or language changed (the new session opens before the old closes); if one cannot run, the old settings are put back, the lanes already
  moved go back, and nothing that was listening has stopped. A lane taken out is stopped and its billing stays in `totals`.

**Start and stop with the schedule (#841).** A lane may follow the schedule (`follow.rs`): it starts `lead_min` minutes (default 15) before a service starts and stops `stop_min` minutes (default 0) after it ends. Each lane's
settings gain `follow` (off until the operator turns it on, because a started lane is billed), `lead_min`, `stop_min` (whole minutes, 0 to 240; anything else is the default) and `also_stop`. The services are the windows of
the schedules the operator picked for the engine (`engine_schedules`), read through the new core capability `core.schedule_windows` (`ScheduleWindowsCap`: `(from, to)` in UTC seconds, the windows overlapping that, merged where
they touch, in the operator's zone, with Planning Center's service times when that module is on). The server provides it beside `core.schedule_open` from `Scheduler::windows_between`, which reads the schedules afresh each call,
so an edit shows at once. The module keeps no copy of the day logic: `relay_core::schedules::windows` does it with `relay_core::timewin`.

The module ticks every 5 s on a clock it is given (`follow::Clock`; `Service::follow_tick(now)` is one tick, so tests move time and never sleep). `follow::decide` is the whole decision, a function of the stretches (services
widened by the lead and delay, joined where they touch or overlap), the time, whether the lane listens and what it last decided:

- Inside a stretch and not listening: start. Services that overlap or touch once widened are one stretch, so the lane keeps listening between them (one session, one start and one stop in the audit log).
- **Manual wins.** The operator stops a lane the schedule started: it stays stopped until the next stretch (a manual Start clears the hold). A lane the operator started **before** a stretch is never stopped by it, unless the
  lane's `also_stop` is on; one started by hand inside a stretch is stopped at its end, as the captions' scheduler does.
- **A service edited, moved or deleted while its lane listens** never cuts the lane off early: a stretch that goes away before its end releases the lane to the operator (logged, no audit entry); one made longer keeps it
  listening to the new end; one that ends normally stops it after the delay.
- **A refused start** (bus off, key missing, rehearsal) leaves the lane's own `error` and adds `schedule.refused` (the sentence) to the lane in `talk_lanes`; it is logged once per reason and tried again every tick while the
  stretch lasts. `schedule` also has `follow`, `missing` (no schedule capability), `active`, `owned`, `until`, `services`, `next_start`, `next_services` for the card.
- **Audit log:** `Host::record` writes `talkback.auto_start` ("Started talkback lane X for <services>") and `talkback.auto_stop` for every automatic start and stop.

This resolves the epic's (#91) open question: the schedule can start and stop Talkback, through a core capability, with Talkback owning its own timer. A lane that does not follow is never touched.

Tests: `tests/talkback.rs` (two lanes with separate text, cost and health; a refused start; the cap; shared bus lanes; the routes; the one-lane migration; and for the schedule, lead and delay, back-to-back and overlapping
services, a manual start before and during a service, a manual stop, a service edited, moved and deleted mid-run, a refused start shown and retried, the audit entries), `tests/properties.rs` (any stored value loads to valid lanes
and cleaning is idempotent; the schedule never starts outside `[start - lead, end + delay)` of a service, never stops inside one, and never stops a lane it does not own) and, on a real bus and a scripted socket, `relay-server/tests/transcription.rs` (`two_lanes_are_two_sessions_each_on_its_own_tap_and_socket`).

**Rename, merge and saved speakers (#96).** `roster.rs` keeps `roster.json` (names, the last mapping per audio input) and `prints.json` in the module's folder, written atomically; a corrupt file is moved to `*.unreadable`, starts an
empty roster and says so (`POST /roster/dismiss` clears the note). All of it needs `control` and is noted in the audit log without names or voice data:
`POST /lanes/{id}/speakers/{speaker}/suggestion` (`{accept}`), `POST /lanes/{id}/apply-last-names`, `DELETE /roster/{name}`, `DELETE /roster` (forget one, forget all; never undoable), `PUT /fingerprint` (`{enabled}`).
Naming a speaker saves the name (cleaned with `relay_core::text`, bounded to 200 people) and merging keeps every line (`speakers.rs`: a merged id never reappears). `voice.rs` computes an 80-band fbank
(Kaldi style) and the CAM++ embedding; a name is suggested at cosine 0.6 with a 0.05 margin over the runner-up and 3 seconds of speech. `heard.rs` keeps 45 seconds of audio and per-speaker speech in memory only. Lock order: lane state, then roster.
Tests: `tests/voice.rs` (64 tagged clips of 16 people, agreement with sherpa-onnx), `tests/talkback.rs` (rename, merge, roster, restart, forget, suggestions), `tests/properties.rs` (merge is associative and loses no line; roster and print properties) and `relay-server/tests/transcription.rs` (`on_audio` only while a session runs).

**The word blocklist and Talkback (#847): never applied to Talkback lines.** Talkback is private crew talk, and the crew must see what was said (a blocked word in a camera call is still information). The blocklist is
the captions' (`relay-captions` `redact.rs`, on the hub's channels); Talkback's text never touches the hub, and the module cannot reach the list (it depends on `relay-core` only), so nothing filters the line path: every
consumer of a line (`recent`, the `line` event and `talkback.lines` subscribers, the admin state's `lines`, a `since` catch-up) gets the same unfiltered text. The text is only trimmed and cut at 2000 characters. The
admin page says so. The reading page (#97, below) is crew behind a PIN, so it is **not** filtered either; a surface that shows Talkback text to anyone else would need a filter at its own edge and the list from a core capability.
`a_blocked_word_reaches_every_consumer_unchanged` in `tests/talkback.rs` holds the line path to this.

**Keyword alerts (#839).** The operator lists words and phrases, and Talkback notices when one is said on a lane (`alerts.rs`). None exist until one is added, and with none no matching is done.

- **Settings** are `alerts: [{"id", "name", "enabled", "phrases", "lanes", "cooldown_s", "share", "action"}]`, saved with `PUT /api/admin/talkback/alerts` (`{"alerts": [...]}`, the whole list, `talkback.manage`, noted in the audit log).
  Limits: 20 alerts, 10 phrases an alert, 60 characters a phrase, 40 a name, a cooldown of 0 to 3600 seconds (default 10). A save past a limit is a 400; a hand-edited `config.json` is cleaned to them.
  `lanes` empty means every lane. An alert whose lanes are all removed is turned off, not widened to every lane.
- **Matching** is on whole words, ignoring case, accents (`relay_core::text::strip_accents`), punctuation and spacing. It runs on partial text and on finished lines. A match that ends the partial text waits until
  something follows it, or 600 ms of nothing, because a backend can send a word in two pieces. What fired from partial text does not fire again when the line finishes, also when the engine commits a line short of those words.
  The cooldown is counted for each alert on each lane.
- **Hits** are `{"id", "alert_id", "alert", "lane_id", "lane_name", "matched", "line", "partial", "at", "from", "ts", "speaker", "name", "confidence"}`. The newest 100 are in the admin state's `hits`, newest first, in memory only;
  each is also told to `talkback.lines` subscribers as `type: "alert"`. `partial: true` means it fired while the words were being said; it is never taken back, and when the engine corrects the words away its `line` stays as heard.
  A speaker named, merged or forgotten changes the hits as it changes the lines.
- **Highlighting.** `line` and `delta` events (and kept lines) carry `marks: [[from, to]]`, character offsets into `text`, when something matched; the admin page and the reading pages mark those words. Alert names and hits
  are not sent to readers.

Tests: `tests/alerts.rs` (matching, cooldown, partial and finished text, bounds, quickcheck properties) and `tests/talkback.rs` (the route and its permission, lane filter, once per saying, within a second).

**Keyword alerts used elsewhere (#840).** `outward.rs`. Talkback names no consumer: it uses core's event, capability and actions.

- **Sharing** is per alert, `share`, off by default. Only a shared alert's hits leave Talkback.
- **The event** `talkback.hit` (`caps::TALKBACK_HIT`) carries the JSON `{"alert_id", "alert", "lane_id", "lane", "matched", "line", "speaker", "at"}`. `speaker` is the name or id, or `null`. `line` is cut to 500 characters
  around the match and `matched` to 120. At most 10 hits in any 10 seconds are told, over all alerts and lanes; Talkback still keeps the rest.
- **The capability** `talkback.hits` (`TalkbackHits`: `recent`, `subscribe`, `own_words`) is the same hits to read or follow. An alert turned off or no longer shared takes its hits out of `recent`.
- **An action** is `null` or `{"kind": "flash" | "message" | "run", "target", "value"}`: press an alert button (never one already flashing), show a saved stage message, or run `tag.action.<target>` (a scene, a cue,
  Start or Stop). It needs no `share`. One alert runs it at most once in 10 seconds, whatever its cooldown. Saving one that flashes or shows a message needs `alerts.send` as well as `talkback.manage`.
  Each run is in the audit log as `talkback.alert_action` with what it did, never the words said. The screens show only the button's or message's own text.
- **Loop guard.** Whatever puts Relay's own words on a Talkback mic or chat (#809) calls `own_words` with them first; a phrase among them does not fire for 30 seconds, from anyone.
- **Consumers.** Alert events sends `keyword.heard` (webhook: the whole hit; OSC `/relay/keyword/heard` alert, lane, matched) only while its own keyword box is ticked. It is not in the Companion state.

**Cues (#883).** A shared alert is also a **cue** (`caps.rs` "Cues": the `cues.talkback` capability lists them, `cue.heard` announces one with `{"id", "name", "where", "at"}`, no spoken words), so core and other modules react
without naming Talkback (`cues.rs`). Three do:

- **Boards:** the widget `talkback.heard` shows the picked alert's name, lane and how long ago. A board may be public, so never the words.
- **Schedules:** the picked cue (`engine_cue`, `PUT /api/admin/schedules-cue` with `{"cue": "<id>" | ""}`, `schedules.manage`) starts capture early, only when a picked window starts within an hour and nothing holds it. That window
  then stops it. A misheard word can never start a session with no end; for an unscheduled start use the alert's own `run` action.
- **Rundown** (Planning Center): the picked cue (the rundown setting `cue`) is shown as a banner on the rundown page for a minute.

Tests: `tests/talkback.rs` and `tests/alerts.rs` in the module, and `relay-server/tests/keyword_alerts.rs` (said on a lane, flashed on a panel and posted to a webhook, over real sockets).

**The speaker-labelled feed (#95): `GET /stream?stream=talkback[&lane=<id>]`.** The module owns the feed name (`Module::streams`, `feed.rs`), so the server's `/stream` hands it on while the module is on; it is a stream of its
own, not a caption channel: it never touches the hub, is not in `/api/targets` or the viewer's menu, and the caption feeds are byte for byte what they were (`caption_feeds_are_byte_for_byte_the_same_with_a_talkback_feed_beside_them`
in `relay-server/tests/streams.rs`). One lane per stream (the first, or `lane=<id>`; 404 for one that is not there), because line ids count within a lane. Server-Sent Events, each `data: <json>`:

| `type` | When | Fields |
|---|---|---|
| `catchup` | first | `epoch`, `lane_id`, `lane_name`, `since` (the id asked for, or `null`), `lost`, `reset` |
| `line` | a line is done | `id`, `seq`, `ts`, `from`, `text`, `lane_id`, `lane_name`, `speaker`, `name`, `confidence`, `epoch`; the frame carries `id: <epoch>-<seq>` |
| `delta` | while a line is said | `text`, `lane_id`, `lane_name` |
| `label` | a turn ends and says who spoke a line already sent | `id`, `seq`, `speaker`, `name`, `confidence` |
| `speakers` | after the catch-up, and when a speaker first speaks, is renamed or merged | `speakers: [{"id", "name"}]`, and `merged: {"from", "into"}` after a merge |
| `state` | after `speakers`, and within a second of a change (#881) | `listening` (the lane is running and its session has not failed), `lane_id` |
| `heartbeat` | every 15 s of quiet | `server_time` |

The words come first and the name a moment later: a line is sent with `speaker`, `name` and `confidence` all `null` unless a turn that covers it has already ended, and `label` follows when one does. A viewer relabels the lines
it holds by speaker id from each `speakers` message. **Reconnect:** the browser sends `Last-Event-ID: <epoch>-<seq>`; the stream replays the lines after it, once each, **with the speakers they have now**; an epoch from another run of the server
(`reset: true`) means start over, and `lost` counts lines that left the ring of 200. A reader that falls 256 events behind is let go and reconnects the same way.

**Where speakers come from.** Core's `Transcription` seam now takes an optional `SessionRequest::on_turn` (`caps.rs` `Turn`: `speaker`, `confidence`, `start`, `end` in seconds since the epoch). A backend that tells voices apart
calls it as each turn ends: the `elevenlabs` backend (Scribe v3 Live with `diarize=true`, #876, `relay-captions` `transcribe.rs`; its own `elevenlabs_api_key`; **not yet run against ElevenLabs' live API**) and the `openrouter` backend (the same model and events relayed by
OpenRouter, on `openrouter_api_key`; run live on 2026-12-26 with two voices, `tests/live.rs`; OpenRouter ends a session after 30 minutes and Relay reconnects). Scribe v2 Realtime
and OpenAI send no turns, so their lines are `speaker: null`. A line is given to the speaker whose turns overlap it most (`speakers.rs`
`Speakers::who`; a tie goes to whoever spoke first); a line that spans two speakers is **not** cut at the boundary, because the seam carries no word times to cut at. Speaker ids are the backend's and belong to one session: a start or
restart begins with nobody, and lines already said keep the speaker and name they had. The roster holds at most 32 speakers per lane, a name at most 40 characters (control characters out, trimmed), and 64 turns are kept for matching.

**Naming and merging** (`talkback.control`): `PUT /api/admin/talkback/lanes/<lane>/speakers/<speaker>` with `{"name": "Dana"}` (empty takes the name away) and `POST .../speakers/<speaker>/merge` with `{"into": "<speaker>"}` (400 for
itself, 404 for an unknown lane or speaker). Both change the lines already said and send `speakers` to every open feed. `a_rename_or_merge_never_loses_or_duplicates_a_line` in `tests/properties.rs` holds that no line is lost or
repeated whatever is renamed or merged.

**One person in several lanes (#843).** Each lane has its own readers; a person may be on any number of lanes and sees those and no others (`access.rs`).

- **Members** are Relay accounts, identified by account id (`Host::people` to pick from, `Host::caller` to know who asks), never by name. Ids are never reused. The settings hold `members: {"<lane id>": [account id]}`
  (`PUT /api/admin/talkback/lanes/<lane>/members` with `{"members": [...]}`, `GET /api/admin/talkback/people`, both `talkback.manage`). Members read signed in on the crew page's Talkback tab (permission `talkback.read`, role
  `member` up; needs the crew module on): `GET /talkback/member/lanes` and `GET /talkback/member/stream[?lane=<id>]`, which are `panel_prefixes`, so HTTPS only.
- **Ending access.** An open member stream closes at once when they are taken off the lane, the lane is removed, the module goes off, or every sign-in of theirs ends (`users.signed_out`: account deleted or turned off, password
  changed). A role change that takes `talkback.read` away is seen within five seconds.
- **Nothing leaks.** A lane the reader is not on is answered exactly like one that does not exist (404), and lane lists name only their own.
- **A removed lane** takes its members and PIN with it, so a later lane with the same id starts with nobody.
- **A rename across lanes** is a rename of the saved person: `PUT /api/admin/talkback/roster/<name>` with `{"name": "..."}` (`talkback.control`) renames the roster entry and every speaker on every lane called that. A new name that
  is already saved makes the two one person. Naming or merging one speaker still changes that lane only, because speaker ids are a session's own.
- Panel push-to-talk (#827) is not built yet and decides its own use of membership.

**In crew chat (#716).** The crew page's Chat tab has a read-only channel, "Talkback: <lane>", for each lane the person is on (needs `crew.chat` and `talkback.read`); there is none while Talkback is off, and moderators get no lane
they are not on. The chat asks `talkback.lines` for `lanes_of(account)` and answers `GET /crew/api/chat/talkback?lane=<id>` with `follow(...)`, which is the member feed above, so membership, ending access and `Last-Event-ID`
catch-up are decided by Talkback and are the same on both tabs. **Retention: nothing new is kept.** The chat stores no talkback text (no history, posting or notification for these channels); what a reader sees is what Talkback
holds in memory, the same lines as the Talkback tab, gone with a server restart. Chat's 30-day history does not apply.

**The reading page (#97): `/talkback` on the viewer port, for guests.** The crew read comms on a phone, a tablet or the booth screen: one line per turn with the speaker's name and a colour that stays theirs, newest at the bottom, a "Jump to live"
button after scrolling back, and a text size control. A line nobody is known to have said has no name. Nothing public links to it. Names carry the meaning, not colour alone, and only new lines are put in the screen-reader live region,
so a relabel is not read again.

- **A PIN per lane** (#843), 6 to 12 digits, set on the lane's card in admin (`PUT /api/admin/talkback/lanes/<lane>/pin` with `{"pin": "..."}`, `talkback.manage`; `""` takes it away; `PUT /api/admin/talkback/pin` does every lane
  at once). With no PIN on any lane `/talkback` answers 404. The argon2id hashes are one secret setting, `lane_pins` (a string of JSON, so it is sealed like any secret and no config view or export shows it). The one `pin_hash` of
  #97 becomes the PIN of every lane there was, and the old key is removed. #95's feed switch stays gone.
- **Getting in.** The page posts the PIN to `POST /talkback/api/unlock` (never in a URL). The answer sets the cookie `relay_talkback` (`HttpOnly`, `SameSite=Strict`, 12 hours): 32 random bytes, of which the server keeps only the
  SHA-256, in memory, with the lanes the PIN opens. Entering another lane's PIN ("Add a PIN") gives a new token for both. `GET /talkback/api/lanes` and the stream both need it; without one the stream answers 403 before it looks
  for the lane. A wrong PIN gets the same answer whether or not a PIN is set or Talkback is listening.
- **Guessing.** Five tries per address and 30 altogether in five minutes, then 429 with `Retry-After`. A try counts before the PIN is checked, so tries sent together are limited too; a right PIN gives the address its tries back.
  Wrong PINs go to the audit log (`talkback.pin_failed`, with the address). Someone guessing can use up the shared limit and keep others out for five minutes.
- **Dropping guests.** Changing or removing a lane's PIN takes that lane from every token; switching the module off and restarting the server end every token. Open streams close at once. A PIN is shared by whoever has it, so
  removing one guest means changing it; give someone an account and membership to avoid that.
- **What it does not protect against.** The viewer port is plain HTTP: someone who can watch the network can read the PIN, the cookie and the text. The PIN keeps out casual viewers only. A remote access tunnel points at the viewer
  port, so with one open the page is reachable from outside with the PIN alone.

Tests: `native/modules/talkback/tests/talkback.rs` reads the feed over a real socket (text, then the label, then a relabel after a rename; a merge; `Last-Event-ID` replay with speakers, and a reset for another epoch; one lane's
lines only; no text without the PIN, readers dropped when it changes, both rate limits; members' and guests' lanes, removal, the old PIN's move and the rename across lanes), `tests/access.rs` holds the membership, PIN, token, cookie and limit rules (with quickcheck properties), `tests/properties.rs` holds the matching, the
bounds and the rename/merge property, and `tests/e2e/talkback.e2e.ts` checks the page at phone, tablet and booth sizes.

What it needed from core, all new with this port:

- **`core.transcription`** (`TranscriptionCap`: `demo`, `environment`, `main_billed`, `plan`, `open`, and a `Session` with `health`, `state`, `audio`, `backend`, `language`, `stop`): provided by the server with its captions, from `modcaps::TranscriptionForModules`. A session opens a tap of its own on the lane (`TapCapture`), resolves the backend from the captions' registry (`Backends::resolve`, so a
  module's own backend works too, and a missing key or an unknown backend is the captions' own sentence), and connects the same `Session` the captions use. Its text goes to the callbacks only: it never reaches the hub, so it
  cannot reach the caption feeds, a recording or an export. The module is mounted only then; without it the app's own module keeps the job.

Differences from Python: **a refused restart no longer stops a running lane (#845).** Python (and the first port) stopped the session and then tried to start, so a setting that could not run (a language or backend the plan
refuses, a bus lane that is off) answered 409 and left Talkback stopped. Now `restart` plans, then opens the new session *before* closing the old one; if either refuses, the old session keeps running on its old settings and
its error state is untouched. `PUT .../settings` saves the new settings, restarts, and on a refusal puts the old ones back (they are **not saved**; the answer is the 409 with the reason), so what the page shows is what is running.
Text from the old session after the swap is dropped (each session has a generation), so a lane is never heard twice. `POST .../restart` and any later automatic restart (the schedule, #841) take the same path through
`Service::restart`. A *start* that is refused still leaves it stopped, as in Python. The audio bus being off is refused when the session opens (a tap on a bus that is off opens and hears nothing); the health detail for a failed session is the session's own sentence, as in Python.
`tests/test_talkback_live.py` is the black-box half of `tests/test_talkback.py` against the Rust server (the refusals that come before a session, who may do what, the audit trail, the switch, the reading page's PIN); the engine itself (text, cost,
restarts, following the captions) is `native/modules/talkback/tests/talkback.rs`, and the seam on a real lane tap of the bus and a scripted socket is `native/relay-server/tests/transcription.rs`. The in-process script stays
until the app is removed (#665).

### Audio Mixers (#676)

`native/modules/audio_mixers` (`relay-module-audio_mixers`) is `app/modules/audio_mixers`: a mirror of the sound desks' channel names, mutes, faders and scenes, the watchdog that notices a desk drifting from a saved baseline, mic names from
Planning Center, and the patch read from an Allen & Heath show file. It depends on `relay-core` only. The settings (`audio_mixers`: `desks`, `watchdog`, `names`) are Python's, so an existing `config.json` loads unchanged; the admin
page, its script and the three permissions (`audio_mixers.view`, `.control`, `.manage`) are Python's, unchanged, and so are the routes' answers.

| Python | Rust |
|---|---|
| `models.py` | `models.rs` (the desk table, the tested list) |
| `osc.py`, `ah.py` (Allen & Heath MIDI, SQ NRPN, AH-Net) | `osc.rs`, `ah.rs` |
| `behringer.py`, `yamaha.py` | `behringer.rs` (X32 / M32 and WING OSC), `yamaha.rs` (RCP) |
| (new, #1148) | `wing_meters.rs`: a WING's level meters, asked for over TCP 2222 and sent back to a UDP port the system picks, so a firewall on Relay's computer must let the desk in |
| `mirror.py` | `mirror.rs` |
| `showfile.py` | `showfile.rs` (tar.gz, with the same decompression cap) |
| `drivers.py` | `drivers.rs`: one task per desk, TCP or UDP through `Host::net()` under the `audio_mixers` traffic class |
| `service.py` | `service.rs`: the desks, the watchdog, the mic-name preview and push, health and test |
| `walk.py`, `board.py` | `walk.rs` (the no-sound step), `board.rs` (the board's strip widgets) |
| `routes.py` | `routes.rs`: state, `wait`, settings, `people`, `names`, `{did}/control`, `{did}/baseline`, `{did}/patch` |

What it needed from core, all new with this port: the capabilities `gear.audio_mixers` and `nosound.audio_mixers`, `gear.rename.<id>` (`GearRename`) and `patch.<id>` (`PatchList`); and `Host::people()` (the enabled accounts as
`{id, name}`, through `Authorizer::people`), for the mic-name picker. It also uses `core.routes`, `dante.routing`, the crew notifier and the rundown.

Differences from Python: the Rust core has no consumer yet for gear adoption, board button presses, the status feed, the pills or the Network page's rename, so the module offers those by name and they take effect as each is ported;
the board shows its strips, but a press on one goes through the admin route. A desk's UDP startup queries are sent with a wait, not dropped, when the socket's buffer is full (a burst to an X32 lost names without it).
`tests/test_audio_mixers_live.py` is the black-box half of `tests/test_audio_mixers.py` against the Rust server (the routes, who may do what, the audit trail, the switch); the protocols, the watchdog and the show file are
`native/modules/audio_mixers/tests/`, on real sockets. The in-process script stays until the app is removed (#665).

### Signal map (#679)

`native/modules/signalmap` (`relay-module-signalmap`) is `app/modules/signalmap`: a patch list the operator pastes (CH, NAME, PORT, SOCKET, UPSTREAM) joined with the live Dante routing, so each patched channel shows whether it is on the network, received and resolving. It depends on
`relay-core` only. The module keeps nothing in `config.json` (the patch list is one row of `signalmap_patch` in the database, made by Python's own migration under the namespace `signalmap`, so an existing install loads unchanged); the admin page, its script and styles, and the two
permissions (`signalmap.view`, `signalmap.manage`) are Python's, unchanged, and so are the routes' answers (`{"detail": ...}`).

| Python | Rust |
|---|---|
| `patch.py` | `patch.rs`: `parse`, `join`, `from_desk`, `switch_ports` (Python's `splitlines` and `strip` are kept, so the same text gives the same rows) |
| `routes.py` | `routes.rs`: `GET /api/admin/signalmap`, `PUT` and `DELETE .../patch`, `POST .../import` |
| `migrations/0001_patch.sql` | the same file, `include_str!`ed and applied when the module starts; `0002_origin.sql` (#1227) adds which desk's show file an imported list came from and when that was read |

A name more than one Dante channel has is `ambiguous` (#1227): counted apart, with every match in `candidates` and none chosen; `name@device` settles it. There is deliberately no reconciliation of the desk, the list and Dante: Relay sees
the desk only as its last show file, so it cannot tell which side is out of date.

It needed nothing new from core: it reads `dante.routing` (`DeviceList`), `gear.unifi` (`GearFeed`), `patch.audio_mixers` (`PatchList`) and `core.interfaces` (`InterfacesCap`) by name, at the moment of need, so it works whichever module came on first and with each of them off.
`tests/test_signalmap_live.py` is the black-box half of `tests/test_signalmap.py` against the Rust server (the routes, who may do what, the audit trail, the switch); reading, joining and the desk import are `native/modules/signalmap/tests/` (with a quickcheck
property over any text). The in-process script stays until the app is removed (#665).

### Wireless mics (#677)

`native/modules/wireless_mics` (`relay-module-wireless_mics`) is `app/modules/wireless_mics`: battery, signal, audio and mute for Shure wireless receivers (TCP 2202), and manual mics and in-ear packs, each tied to a Planning Center position. **Unproven on real receivers**, as in Python:
the client was written from Shure's command strings and tested against a fake receiver. It depends on `relay-core` only. Its settings are the same under `wireless_mics` in `config.json`, so an existing file loads unchanged; the admin page, its script and styles, the routes' answers
(`{"detail": ...}`) and the two permissions (`wireless_mics.view`, `wireless_mics.manage`) are Python's, unchanged.

| Python | Rust |
|---|---|
| `shure.py` | `shure.rs`: `parse`, `apply`, `rf_percent`, `audio_percent` and `Receiver` (a routed connection through the `wireless_mics` traffic class that keeps itself alive and backs off) |
| `service.py` | `settings.rs` (`clean_settings`, `validate`) and `service.rs` (`Wireless`: the receivers, the cards, health, the test, who is scheduled) |
| `routes.py` | `routes.rs`: `GET /api/admin/wireless-mics`, `PUT .../settings` |

It needed nothing new from core. It reads the positions from `core.directory` (`DirectoryCap`) and who is scheduled from `plan.rundown_now` (`RundownNow`) at the moment of need, so it works with Planning Center off (receivers and manual gear still show, with no names), and it hears
`directory.changed` through `Host::listen` (registered in `start`, withdrawn in `stop`) to keep the saved position names current. Python's `split()`, `strip()` and `isdigit()` are kept where they decide what a setting or a message means.

Differences from Python: a connection that cannot be made says "Could not reach the receiver" unless the traffic class's network port gave its own sentence; Python's `ValueError` and `TypeError` on a `receivers`, `manual` or `assign` of the wrong type answered 500, the Rust answers the 400 for the field.
`tests/test_wireless_mics_live.py` is the black-box half of `tests/test_wireless_mics.py` against the Rust server (the routes, who may do what, the audit trail, the switch); framing, state, the receiver against a fake on loopback, settings, warnings and positions are
`native/modules/wireless_mics/tests/` (with quickcheck properties over any bytes and any settings). The in-process script stays until the app is removed (#665).

### RF monitor (#360)

`native/modules/rf_monitor` (`relay-module-rf_monitor`, page `app/modules/rf_monitor`) watches the wireless mics' own frequencies with RTL-SDR dongles, so a dropout, an unknown carrier or a crowded band shows without waiting for a receiver to complain. It is the first module that may depend on
`relay-rf` (the pure-Rust RTL-SDR core: USB through `rtl-sdr-rs`/`nusb`, `rtl_tcp` client and server, FFT and sweep, intermodulation); `tests/test_rust_modules.py` lists it in `MODULE_MAY_USE`.

- **Devices (#361):** up to four SDRs, each a dongle on this computer (by serial) or a remote `rtl_tcp` (`Host::net().connect_tcp` through the `rf_monitor` traffic class, so it leaves by the operator's interface). One std thread per SDR owns the radio and takes commands (sweep, auto gain, clip) over a channel; the async side never touches USB.
- **Levels (#362):** mics are grouped so one capture reads several, each read 300 kHz off the tuner centre (never within 150 kHz: that is the tuner's DC spike). A reading is dBFS (Hann coherent gain corrected) against the capture's own floor; `/history` keeps about 15 minutes per mic.
- **Alerts (#365):** a mic must be heard first (a mic never switched on is not a dropout), then below the margin for the set time; hysteresis keeps it from chattering. A dropout presses the alert button (`AlertButtonsCap`, so alert events fire), pages the chosen accounts (`crew.notify`), writes the audit trail and keeps a clip of the raw IQ (`.cu8`, at most 20 clips or 128 MiB). An unknown carrier needs two sweeps in a row. Receiver cross-check reads `wireless_mics.readings` (`WirelessReadings`, a new core capability the Wireless mics module provides), matching mics by name.
- **Crew and Boards (#1133, #1134):** `board.widgets.rf_monitor` draws the roster's levels, read only (names and levels, so it is safe on a public board). Crew provides `crew.position` (`CrewPosition`): the RF monitor pages the chosen audio position's people with the chosen accounts, and the pre-service check writes one checklist for it (`crew_checklists.source = 'rf_monitor'`), ticking the mics that passed. With Crew off neither happens.
- **Band (#366):** sweeps keep the 5%–37.5% of each hop away from the tuner centre; baselines are stored at 25 kHz and compared against each sweep's own floor; `clean_frequencies` picks channels clear of every carrier and of third-order products (`imd::pick_among`); "learn spurs" runs a sweep with the antenna unplugged and ignores what it finds.

Routes are under `/api/admin/rf-monitor` with `rf_monitor.view`, `.control` (sweep, pre-service check) and `.manage` (devices, roster, gain, baselines, clips). Commands: `rf_monitor.status`, `rf_monitor.preflight`. Tested in `native/modules/rf_monitor/tests/service.rs` against a fake radio, and on a real RTL2838 by `native/relay-rf/tests/hardware.rs`.

**Not done:** the pre-service result is not written into a Crew checklist (core has no checklist capability; it pages instead), there is no read-only Crew-board meter, the page polls once a second rather than streaming, and Windows and Linux are untested (Windows needs the WinUSB driver, e.g. through Zadig).

## Rolling back to a network snapshot

`POST /api/admin/network/snapshots/{id}/rollback` needs `network.manage` and `modules.manage`. It puts back module
settings, module on/off switches and routes, after saving a "Before rolling back to <name>" snapshot. Settings are
merged three ways (`relay_show::netsnap::merge`), so what a public view hides (passwords, keys) is kept. It does not
restore the computer's network interfaces or anything on the gear itself. A snapshot saved before rollback existed is
refused with 409.

## The helper hub (#762)

`relay-server/src/helperhub.rs` is `app/helperhub.py` and its routes: `/ws/helper`, `/api/admin/helpers*`, the one-use pairing codes with their
lock-out, and the `Helpers` capability (`core.helpers`). The saved helpers are the same `helpers` key of config.json, so a helper paired with the
Python app stays paired. It is served only when no app runs behind the server, because a helper holds one socket and the app's modules would not see
one held here. `ws::Sender` is the sending half of a socket, for the calls that are written from outside the socket's handler.

`tests/helperhub.rs` starts the server, pairs the real `relay-helper` with its HTTPS panel (pinned) and calls the operations the ProPresenter
module asks for on a helper whose opener records the files. Not run against a real ProPresenter.

## Parity after the ports (#764)

- **Connection tests.** Every ported module that had a Python `test` has one (`Module::test` with `has_test`).
- **Changed network ports.** Every module that reacted in Python reacts to `Module::network_changed`.
- **Health.** The sentences carry the counts, names and first problem Python's did, and the registry leads them with the sentence of a
  traffic class whose network port cannot be used (`Router::problem`).
- **Status and pills.** `Module::status` and `Module::pills`, asked of running modules and laid over what the app reports (`AppOutside`).
- **Forgetting a phone** calls each module's `DevicePart::revoke` before the device is deleted; the intercom signs the phone out and
  closes its socket.
- **Booth-off and "No sound?"** read the Rust caption engine whenever it is in this server.
- **Still different:** the intercom's health, connection test, port-change restart and pills wait for its media server and live page
  (#662); a refused TCP connection still has `RouteError`'s general sentence, not the port it went out through.

## Packaging: what a release runs (#664)

No release needs Python. `launch.rs` is the whole start and stop; `relay-server` and the desktop app both call it.

- **Switches.** There are none: with or without `--upstream` the server serves audio, captions, alerts and panels, every
  module and phones (#665). A Python app behind it (it knows by `RELAY_FRONT_TOKEN`) follows the server's audio bus and starts
  no module, no stream schedule and no mix report of its own. The module list, Connections, the Network page, boards and the
  helper hub are still the app's while one is behind the server.
- **What Python did at start-up** and the server now does: the core migrations (`relay-auth`), the daily encrypted backup and
  audit-log pruning (`dbbackup.rs`, the same file format, so either server restores the other's backups), an older config's
  audio input and blocklist (`upgrade.rs`), and `--reset-owner`, `--restore-backup`, `--fingerprint` (`cli.rs`, which also
  has `--leave-pair`, `docs/spare-server.md`).
- **Desktop.** `desktop/src-tauri` runs the server on a thread and Tokio runtime of its own; restart drops the runtime. A
  panic in a server task is logged and does not end the app, so its release profile does not use `panic = "abort"`. Its
  `.cargo/config.toml` and `build.rs` repeat the linker flags libwebrtc needs.
- **Linux service.** The release publishes `Relay-server-<tag>-linux-{x64,arm64}.tar.gz`, built in a Debian 12 container.
  `tools/install-service.sh` installs the binary from it.
- **Memory on Linux (#1214).** On x64 the server and the desktop app use jemalloc (`ALLOCATOR` in `lib.rs`), because glibc's
  allocator keeps what a burst used. arm64 still uses glibc's: jemalloc is built for one memory page size, and arm64 computers
  differ in theirs (a Raspberry Pi 5 uses 16 KB). macOS and Windows use the system's.
- **Files beside the program.** `app/{templates,static}` and `app/modules/*/{templates,static}`, `config.example.json` and
  `blocklist.txt` (`tools/stage_files.py`).
- **Not ported:** the network-settings move of #540 (it was never in a release), and Python's remaking of a deleted
  blocklist file at each start (the server makes it for a new install).

