"""Modules (#157, #652): "integrations are modules, never in core". Read from the Cargo.toml files, the sources and core's
pages, so it needs no Rust toolchain.

It fails when:

* a crate in native/modules/ is not named `relay-module-<id>` in a folder `<id>`, or its id is not a valid module id;
* a crate other than relay-server depends on a module crate (core, the engine crates, the helper, another module);
* a module crate depends on relay-server, the helper, the front door or the PyO3 wheels (it may depend on relay-core and
  the engine crates relay-bus, relay-links, relay-ndi and relay-rf);
* relay-server's dependencies on module crates and the list in relay-server/src/modules.rs disagree;
* core's sources (relay-core, relay-server except modules.rs) name a module crate;
* a module's crate is missing from the workspace (`modules/*` in native/Cargo.toml);
* a core page or script (app/templates/, app/static/) names a module's route (the way into a module is its own pages);
* a crate starts a database transaction itself instead of with `relay_core::db::write` (#1212).

Run: .venv/bin/python tests/test_rust_modules.py
"""
import re
import sys
import tomllib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, tmpdir  # noqa: E402

NATIVE = Path(__file__).resolve().parent.parent / "native"
PREFIX = "relay-module-"
ID_RE = re.compile(r"^[a-z][a-z0-9_]{1,31}$")
# What a module crate may depend on inside the workspace.
MODULE_MAY_USE = {"relay-core", "relay-bus", "relay-links", "relay-ndi", "relay-rf"}
# A module opens no socket of its own (the Rust form of netsock's rule, #345): `tokio::net`, `std::net::*Socket/Stream/Listener`,
# `socket2`. A `// allow-socket: <reason>` on the line marks one that is right (an address type is not a socket).
SOCKET_USE = re.compile(r"\b(?:tokio::net|std::net::(?:Tcp|Udp)\w*|socket2)\b"
                        r"|\b(?:connect_async\w*|reqwest::(?:get|Client::(?:new|builder))|(?:TcpStream|UdpSocket)::(?:connect|bind)\w*)\s*\(")
# `use tokio::{net::..}` and `use std::{.., net::{TcpStream, ..}}`, over several lines.
GROUPED_USE = re.compile(r"\buse\s+(tokio|std)::\{[^;]*;", re.S)
NET_IN_GROUP = {"tokio": re.compile(r"\bnet\b"), "std": re.compile(r"\bnet::(?:\{[^}]*)?\b(?:Tcp|Udp)")}
# A transaction started on a pool (`pool.begin()`, `self.db().begin()`, over several lines too), or with a statement of its own. One
# that reads before it writes is refused while another connection writes, so each starts with relay_core::db::write (#1212). A
# `// read-only-tx: <reason>` on the line marks one that never writes.
OWN_TRANSACTION = re.compile(r"\b(?:pool|db)\s*(?:\(\s*\))?\s*\.\s*(?:try_)?begin\s*\(\s*\)|\.\s*(?:try_)?begin_with\s*\(")
DB_HELPER = "relay-core/src/db.rs"
# Core files that may name a module id as text, with why.
CORE_MAY_NAME: dict[str, str] = {
    "relay-server/src/app.rs": "\"crew\" is a traffic class as well as a module",
    "relay-server/src/harden/layer.rs": "\"crew\" is a traffic class as well as a module",
    "relay-server/src/network_routes.rs": "the \"crew\" traffic class, and \"dante\" as a kind of gear",
    "relay-server/src/tally.rs": "\"cameras\" is a list in the tally payload",
    "relay-server/src/boards_routes.rs": "reads the signage port for a board button (#1098, TEST-13: core should ask Host)",
}


def manifest(path: Path) -> dict:
    return tomllib.loads(path.read_text(encoding="utf-8"))


def dependencies(m: dict) -> set[str]:
    out: set[str] = set()
    for table in ("dependencies", "dev-dependencies", "build-dependencies"):
        out |= set(m.get(table, {}))
    for target in m.get("target", {}).values():
        for table in ("dependencies", "dev-dependencies", "build-dependencies"):
            out |= set(target.get(table, {}))
    return out


def workspace_crates() -> dict[str, tuple[Path, dict]]:
    """Package name -> (folder, parsed Cargo.toml) for every crate this workspace lists, globs expanded."""
    root = manifest(NATIVE / "Cargo.toml")
    out = {}
    for member in root["workspace"]["members"]:
        folders = sorted(p for p in NATIVE.glob(member) if (p / "Cargo.toml").exists())
        for folder in folders:
            m = manifest(folder / "Cargo.toml")
            out[m["package"]["name"]] = (folder, m)
    return out


def module_crates(crates: dict) -> dict[str, tuple[Path, dict]]:
    return {n: v for n, v in crates.items() if v[0].parent == NATIVE / "modules"}


def rust_files(folder: Path) -> list[Path]:
    return [p for p in sorted(folder.rglob("*.rs")) if "target" not in p.relative_to(folder).parts]


def socket_breaches(name: str, folder: Path) -> list[str]:
    return [f"{name}/{src.relative_to(folder)} opens its own socket: ask Host::net() for the traffic class's connection, so it "
            "leaves by the port the operator assigned (docs/rust-server.md)"
            for src in rust_files(folder / "src") if opens_socket(src.read_text(encoding="utf-8"))]


def opens_socket(src: str) -> bool:
    """A line naming a socket or a library that dials, not marked and not a comment; or the same in a grouped `use`."""
    text = "\n".join(ln for ln in src.splitlines() if "allow-socket:" not in ln and not ln.lstrip().startswith("//"))
    return bool(SOCKET_USE.search(text)
                or any(NET_IN_GROUP[g.group(1)].search(g.group(0)) for g in GROUPED_USE.finditer(text)))


def own_transactions(src: str) -> list[str]:
    """Each transaction started without relay_core::db::write, not marked and not in a comment."""
    text = "\n".join(ln for ln in src.splitlines() if not re.search(r"//\s*read-only-tx:\s*\S", ln) and not ln.lstrip().startswith("//"))
    return [re.sub(r"\s+", "", m.group(0)) for m in OWN_TRANSACTION.finditer(text)]


def ids_named_in_core(ids: list[str], src: str) -> list[str]:
    """Module ids read out of settings in core Rust: `cfg["signage"]`, `.get("signage")`."""
    code = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith("//"))
    return [i for i in ids if re.search(rf"""(?:\[|\bget\(|\bpointer\()\s*"/?{i}["/]""", code)]


def route_prefixes(folder: Path) -> list[str]:
    """The route prefixes a module's manifest declares."""
    found: set[str] = set()
    for src in rust_files(folder / "src"):
        for listed in re.findall(r"route_prefixes:\s*&\[([^\]]*)\]", src.read_text(encoding="utf-8")):
            found |= set(re.findall(r'"([^"]+)"', listed))
    return sorted(found)


def named_by_core(prefixes: list[str], core_web: str) -> list[str]:
    return [p for p in prefixes if p in core_web]


def audit(crates: dict, server_modules_rs: str) -> list[str]:
    """Every rule's breaches as sentences; empty when the layout is sound. The test runs it on the real tree and on broken ones."""
    problems = []
    modules = module_crates(crates)
    for name, (folder, m) in modules.items():
        ident = folder.name
        if name != PREFIX + ident:
            problems.append(f"{name}: a module crate is named {PREFIX}<id>, in a folder called <id>")
        if not ID_RE.match(ident):
            problems.append(f"{name}: {ident!r} is not a valid module id")
    for name, (folder, m) in crates.items():
        deps = dependencies(m)
        used = sorted(d for d in deps if d in modules)
        if name == "relay-server":
            continue
        if used:
            problems.append(f"{name} depends on module crate(s) {used}: only relay-server names a module")
    for name, (folder, m) in modules.items():
        bad = sorted(d for d in dependencies(m) if d.startswith("relay-") and d not in MODULE_MAY_USE and d not in modules)
        if bad:
            problems.append(f"{name} depends on {bad}: a module may use only {sorted(MODULE_MAY_USE)}")
    server = crates.get("relay-server")
    if server:
        wired = {d for d in dependencies(server[1]) if d in modules}
        listed = set(re.findall(r"relay_module_([a-z0-9_]+)", server_modules_rs))
        for name in sorted(modules):
            ident = name[len(PREFIX):]
            if name not in wired:
                problems.append(f"{name} is not a dependency of relay-server, so it is never compiled in")
            if ident not in listed:
                problems.append(f"{name} is not listed in relay-server/src/modules.rs")
        for ident in sorted(listed):
            if PREFIX + ident not in modules:
                problems.append(f"relay-server/src/modules.rs names relay_module_{ident}, which is not a module crate")
    for name, (folder, _m) in modules.items():
        problems += socket_breaches(name, folder)
    for name in ("relay-core", "relay-server"):
        if name not in crates:
            continue
        folder = crates[name][0]
        for src in rust_files(folder):
            if src.name == "modules.rs" and name == "relay-server":
                continue
            if "relay_module_" in src.read_text(encoding="utf-8"):
                problems.append(f"{name}/{src.relative_to(folder)} names a module crate: core never does")
    return problems


with section("the real tree obeys the rules"):
    crates = workspace_crates()
    check("relay-core and relay-server are in the workspace", {"relay-core", "relay-server"} <= set(crates), sorted(crates))
    root = manifest(NATIVE / "Cargo.toml")
    check("native/Cargo.toml lists modules/*, so a module is built and tested without being added by hand",
          "modules/*" in root["workspace"]["members"])
    problems = audit(crates, (NATIVE / "relay-server" / "src" / "modules.rs").read_text(encoding="utf-8"))
    eq("no breach", problems, [])
    core = dependencies(crates["relay-core"][1])
    check("relay-core depends on no other Relay crate", not {d for d in core if d.startswith("relay-")}, sorted(core))

#: Modules that hold a connection open: each connects again when its network port changes (docs/modules.md).
HOLDS_A_CONNECTION = {
    "audio_mixers", "blackmagic", "cameras", "dante", "dmx", "furman", "intercom", "lighting", "obs", "open_sound_meter",
    "planning_center", "prodmesh_rta", "propresenter", "reaper", "remote_access", "rf_monitor", "song_key",
    "tally_arbiter", "unifi", "wireless_mics",
}

with section("a module that holds a connection open hears that the network changed"):
    hooked = {folder.name for folder, _m in module_crates(workspace_crates()).values()
              if "fn network_changed" in (folder / "src" / "lib.rs").read_text(encoding="utf-8")}
    eq("each one implements network_changed", sorted(HOLDS_A_CONNECTION - hooked), [])
    eq("each one that does is listed here", sorted(hooked - HOLDS_A_CONNECTION), [])

with section("core's pages and scripts name no module's route"):
    app = NATIVE.parent / "app"
    core_web = "".join(p.read_text(encoding="utf-8") for p in [*(app / "templates").glob("*.html"), *(app / "static").glob("*.js")])
    check("core's pages were read", "page-modules" in core_web)
    declared = {name: route_prefixes(folder) for name, (folder, _m) in module_crates(workspace_crates()).items()}
    eq("every module declares its routes' prefixes", sorted(n for n, p in declared.items() if not p), [])
    eq("none is named by core", {n: named_by_core(p, core_web) for n, p in declared.items() if named_by_core(p, core_web)}, {})
    eq("a named route is caught", named_by_core(["/api/admin/demo"], 'api("/api/admin/demo/state")'), ["/api/admin/demo"])

with section("core reads no module's settings by name"):
    crates = workspace_crates()
    ids = sorted(folder.name for folder, _m in module_crates(crates).values())
    found = {}
    for name in ("relay-core", "relay-server"):
        for src in rust_files(crates[name][0] / "src"):
            rel = f"{name}/{src.relative_to(crates[name][0]).as_posix()}"
            hits = ids_named_in_core(ids, src.read_text(encoding="utf-8"))
            if hits and src.name != "modules.rs" and rel not in CORE_MAY_NAME:
                found[rel] = hits
    eq("no core file names a module id (ask the module through Host, or list it in CORE_MAY_NAME with why)", found, {})

with section("a transaction that writes takes the write lock from its start"):
    sources = {f"{folder.relative_to(NATIVE).as_posix()}/{src.relative_to(folder).as_posix()}": src.read_text(encoding="utf-8")
               for folder, _m in workspace_crates().values() for src in rust_files(folder / "src")}
    check("the helper is where the rule says", "BEGIN IMMEDIATE" in sources.get(DB_HELPER, ""))
    eq("every one starts with relay_core::db::write (or says `// read-only-tx: <reason>`)",
       {rel: own for rel, src in sources.items() if rel != DB_HELPER and (own := own_transactions(src))}, {})

with section("the rules catch a breach"):
    for label, breach in {"a plain begin": "let mut tx = pool.begin().await?;",
                          "one on a field": "let mut tx = self.pool.begin().await?;",
                          "one on a call": "let mut tx = self.db().begin().await?;",
                          "one over several lines": "let mut tx = self\n    .pool\n    .begin()\n    .await?;",
                          "a lock of its own": 'let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;',
                          "a mark with no reason": "let mut tx = pool.begin().await?; // read-only-tx:"}.items():
        check(f"{label} is caught", own_transactions(breach) != [])
    eq("a marked transaction is allowed", own_transactions("let mut tx = pool.begin().await?; // read-only-tx: one snapshot"), [])
    eq("the helper, a comment and another begin() are allowed",
       own_transactions("// pool.begin() is refused\nlet mut tx = relay_core::db::write(&pool).await?;\nservice.begin();"), [])
    for label, breach in {"a grouped tokio import": "use tokio::{io, net::TcpStream};",
                          "a grouped std import": "use std::{\n    io,\n    net::{SocketAddr, UdpSocket},\n};",
                          "a library that dials": "let ws = tokio_tungstenite::connect_async(url).await;",
                          "an HTTP client of its own": "let c = reqwest::Client::new();"}.items():
        check(f"{label} is caught", opens_socket(breach))
    check("an address type is not a socket", not opens_socket("use std::{io, net::{IpAddr, SocketAddr}};"))
    eq("core reading a module's settings is caught", ids_named_in_core(["demo"], 'let p = cfg["demo"]["port"];'), ["demo"])

    tmp = Path(tmpdir("relay-rust-modules-"))

    def crate(folder: str, name: str, deps: str = "", src: str = "") -> tuple[Path, dict]:
        d = tmp / folder
        (d / "src").mkdir(parents=True, exist_ok=True)
        text = f'[package]\nname = "{name}"\nversion = "0.1.0"\n\n[dependencies]\n{deps}\n'
        (d / "Cargo.toml").write_text(text, encoding="utf-8")
        (d / "src" / "lib.rs").write_text(src, encoding="utf-8")
        return d, tomllib.loads(text)

    def tree(**overrides) -> dict:
        base = {
            "relay-core": crate("core", "relay-core"),
            "relay-server": crate("server", "relay-server", 'relay-core = {path="x"}\nrelay-module-demo = {path="y"}'),
        }
        demo = crate("demo", "relay-module-demo", 'relay-core = {path="x"}')
        # modules live in native/modules/: put the fake under a folder with that parent for module_crates()
        base["relay-module-demo"] = (NATIVE / "modules" / "demo", demo[1])
        base.update(overrides)
        return base

    listed = "vec![Arc::new(relay_module_demo::Demo)]"
    eq("a sound tree has no breach", audit(tree(), listed), [])
    check("core depending on a module is caught",
          any("depends on module" in p for p in audit(tree(**{"relay-core": crate("c2", "relay-core", 'relay-module-demo = {path="y"}')}), listed)))
    other = (NATIVE / "modules" / "other", tomllib.loads('[package]\nname = "relay-module-other"\n[dependencies]\nrelay-module-demo = {path="y"}\nrelay-server = {path="z"}'))
    caught = audit(tree(**{"relay-module-other": other}), listed + " relay_module_other")
    check("a module depending on another module is caught", any("relay-module-other depends on module" in p for p in caught), caught)
    check("a module depending on relay-server is caught", any("relay-module-other depends on ['relay-server']" in p for p in caught), caught)
    check("a module missing from modules.rs is caught", any("not listed in relay-server/src/modules.rs" in p for p in audit(tree(), "vec![]")))
    check("a module list naming a crate that does not exist is caught",
          any("not a module crate" in p for p in audit(tree(), listed + " relay_module_ghost")))
    bad = (NATIVE / "modules" / "demo", tomllib.loads('[package]\nname = "relay-demo"\n'))
    check("a module crate with the wrong name is caught", any("is named relay-module-<id>" in p for p in audit({k: v for k, v in tree().items() if k != "relay-module-demo"} | {"relay-demo": bad}, listed)))
    own = crate("demo", "relay-module-demo", 'relay-core = {path="x"}', "use tokio::net::TcpStream;")
    check("a module naming tokio::net is caught", socket_breaches("relay-module-demo", own[0]) != [])
    ok = crate("demo2", "relay-module-demo", 'relay-core = {path="x"}', "use tokio::net::TcpStream; // allow-socket: a type in a signature")
    eq("a marked line is allowed", socket_breaches("relay-module-demo", ok[0]), [])
    plain = crate("demo3", "relay-module-demo", 'relay-core = {path="x"}', "let s = host.net().udp(\"intercom\", &o);")
    eq("asking Host::net() is allowed", socket_breaches("relay-module-demo", plain[0]), [])
    leaky = crate("c3", "relay-core", "", "use relay_module_demo::Demo;")
    check("core source naming a module is caught", any("names a module crate" in p for p in audit(tree(**{"relay-core": leaky}), listed)))

done()
