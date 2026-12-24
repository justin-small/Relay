"""Two real servers as a pair (#1136): the spare is paired with a code, copies the main one, passes visitors on to it, takes over
by itself when it is killed, and the two change places again without a visitor having to sign in or go anywhere else.

Both run on this computer, so nothing here moves a shared address or cuts a network: `native/relay-server/tests/spare_rules.rs`
tries every order of cuts and crashes against the rules, and #1174 is the test on two computers.
"""
import contextlib
import json
import socket
import ssl
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, wait_for  # noqa: E402
from _live import BINARY, Live, skip_without_server  # noqa: E402

skip_without_server()

SPARE = "/api/admin/spare"
POLL = 0.4   # the panel limits how often one address asks


def ask(client, path):
    """The answer's JSON, or None while nobody (or only half a server) is there."""
    import httpx2 as httpx
    try:
        reply = client.get(path)
        return reply.json() if reply.status_code == 200 else None
    except (httpx.HTTPError, ValueError):
        return None


def peer(client):
    return (ask(client, SPARE) or {}).get("peer") or {}


def me(client):
    return ((ask(client, SPARE) or {}).get("me") or {}).get("name")


def saved(relay):
    try:
        return json.loads(Path(relay.home, "spare.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def role(relay):
    return saved(relay).get("me", {}).get("role")


def users(client):
    return {u["username"] for u in (ask(client, "/api/admin/users") or {}).get("users", [])}


def add_user(client, name):
    return client.post("/api/admin/users", json={"username": name, "name": name.title(), "role": "viewer", "password": "temporary pass 2468"}).status_code


def new_install(relay):
    """Whether the panel shows the first-run form, asked without trusting a certificate this test has not read yet."""
    import httpx2 as httpx
    try:
        return 'action="/admin/setup"' in relay.anonymous().get("/admin").text
    except (httpx.HTTPError, OSError):
        return False


def in_copy(relay, name):
    """Whether the database copied to `relay` has the account `name`."""
    import sqlite3
    try:
        with contextlib.closing(sqlite3.connect(f"file:{relay.home}/relay.db?mode=ro", uri=True)) as db:
            return db.execute("select count(*) from users where username = ?", (name,)).fetchone()[0] == 1
    except sqlite3.Error:
        return False


def leave_pair(relay):
    """What `relay-server --leave-pair` answers on that computer: its exit code and what it prints."""
    ran = subprocess.run([str(BINARY), "--leave-pair"], env=relay.env, capture_output=True, text=True, timeout=30)
    return ran.returncode, ran.stdout + ran.stderr


def crash(relay):
    relay.server.kill()
    relay.server.wait(timeout=5)


def seen(client):
    """What the pair says and what each one logged last, for a wait that ran out."""
    logs = [f"--- {name}\n" + relay.log.read_text(encoding="utf-8", errors="replace")[-4000:] for name, relay in (("main", main), ("spare", spare))]
    return "\n".join([json.dumps(ask(client, SPARE)), *logs])


# Something that is neither of the two, which both ask whether they are still on the network.
witness = socket.create_server(("127.0.0.1", 0), backlog=128)
settings = {"spare": {"witnesses": [f"127.0.0.1:{witness.getsockname()[1]}"]}, "modules": {"crew": {"enabled": True}}}

main = Live(config=settings, env={"RELAY_INSTALL_NAME": "Main"})
spare = Live(env={"RELAY_INSTALL_NAME": "Spare"})
with main, spare:
    owner = main.owner()
    picture = Path(main.home, "signage", "media", "welcome.txt")
    picture.parent.mkdir(parents=True, exist_ok=True)
    picture.write_text("welcome", encoding="utf-8")
    Path(main.home, "recordings").mkdir(exist_ok=True)
    Path(main.home, "recordings", "sunday.wav").write_text("long", encoding="utf-8")

    with section("pairing"):
        eq("a Relay on its own has no spare", owner.get(SPARE).json()["peer"], None)
        eq("a signed-out visitor sees nothing", main.anonymous().get(SPARE).status_code, 401)
        code = owner.post(SPARE + "/code", json={}).json()["code"]
        fresh = spare.anonymous()
        check("a new install offers to be a spare", 'action="/admin/spare"' in fresh.get("/admin").text)
        at = f"127.0.0.1:{main.admin_port}"
        other = "A" if code[-1] != "A" else "B"
        eq("a code this Relay did not make is not even sent", fresh.post("/admin/spare", data={"main": at, "pairing": code[:-1] + other}).status_code, 400)
        eq("a used install cannot become a spare", owner.post("/admin/spare", data={"main": at, "pairing": code}).status_code, 403)
        eq("no pairing on the viewer port", main.viewer().post("/api/spare/pair", json={"code": code}).status_code in (403, 404, 405), True)
        joined = fresh.post("/admin/spare", data={"main": at, "pairing": code})
        eq("the right code pairs the two", (joined.status_code, saved(main).get("me", {}).get("role")), (200, "active"))
        check("the code is spent", main.anonymous().post("/api/spare/pair", json={"code": code, "me": {}}).status_code != 200)

    with section("the copy"):
        ready = wait_for(lambda: peer(owner).get("ready"), timeout=30, interval=POLL)  # allow-timeout: the spare restarts, then copies everything
        check("the spare has a whole copy", ready, json.dumps(peer(owner)) + spare.log.read_text(encoding="utf-8")[-1500:])
        eq("a file is copied", Path(spare.home, "signage", "media", "welcome.txt").read_text(encoding="utf-8"), "welcome")
        check("a recording is not", not Path(spare.home, "recordings", "sunday.wav").exists())
        config = json.loads(spare.config_path.read_text(encoding="utf-8"))
        eq("its ports stay its own", (config["port"], config["admin_port"]), (spare.viewer_port, spare.admin_port))
        eq("both hold the same panel key", *[Path(r.home, "certs", "admin.key").read_bytes() for r in (main, spare)])
        check("the secret is not on the disk as text", len(saved(spare)["secret"]) > 64)

    with section("the link"):
        plain = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        plain.minimum_version = ssl.TLSVersion.TLSv1_2
        plain.load_verify_locations(cafile=str(Path(main.home, "certs", "admin.crt")))
        link = main.client(f"https://127.0.0.1:{saved(main)['port']}", verify=plain)
        for path in ("/manifest", "/db", "/file?path=config.json"):
            eq(f"{path} needs the secret", link.get(path).status_code, 401)
            eq(f"{path} needs the right secret", link.get(path, headers={"authorization": "Bearer " + "0" * 64}).status_code, 401)

    with section("a visitor at the spare's address"):
        check("reaches the viewer pages", wait_for(lambda: spare._viewer_up(), timeout=10, interval=POLL))  # allow-timeout: the port opens once the main one has said its own
        visitor = spare._sign_in("owner")  # signed in on the main one, through the spare
        eq("and the panel of the main one", me(visitor), "Main")

    with section("the main one is killed"):
        eq("an edit just before", add_user(owner, "late"), 200)
        copied = wait_for(lambda: in_copy(spare, "late"), timeout=15, interval=POLL)  # allow-timeout: a round of copying is every 5 s
        check("the edit is copied", copied)
        crash(main)
        took = wait_for(lambda: me(visitor) == "Spare", timeout=40, interval=POLL)  # allow-timeout: the main one must be silent for 10 s first
        check("the spare takes over by itself, and the visitor is still signed in", took, spare.log.read_text(encoding="utf-8")[-1500:])
        check("with the edit", "late" in users(visitor))
        told = json.dumps(ask(visitor, "/api/admin/timeline") or {})
        check("the timeline says why", "Spare took over because Main stopped answering." in told, told[:500])
        eq("an edit on the spare", add_user(visitor, "after"), 200)

    with section("the old main one comes back"):
        main._run_server("start again")
        back = main.client()
        back.cookies.update(owner.cookies)
        check("it does not take back by itself", wait_for(lambda: me(back) == "Spare", timeout=20, interval=POLL))  # allow-timeout: it asks the other one before it opens a port
        eq("it stands by", (role(main), role(spare)), ("standby", "active"))
        check("it copies the other way", wait_for(lambda: peer(visitor).get("ready"), timeout=30, interval=POLL))  # allow-timeout: a whole copy
        check("what it held itself is set aside", any(p.name == "relay.db" for p in Path(main.home, "backups").glob("before-spare-*/*")))

    with section("a planned switch"):
        eq("starts", visitor.post(SPARE + "/switch", json={}).status_code, 200)
        check("the main one is in charge again", wait_for(lambda: me(back) == "Main", timeout=40, interval=POLL))  # allow-timeout: a last copy, then two restarts
        check("with the edit made on the spare", "after" in users(back))
        check("a visitor at the spare's address follows", wait_for(lambda: me(visitor) == "Main", timeout=20, interval=POLL))  # allow-timeout: the spare restarts to stand by
        eq("one of the two is in charge", (role(main), role(spare)), ("active", "standby"))

    with section("Relay is quit on the main one"):
        again = wait_for(lambda: peer(back).get("ready"), timeout=30, interval=POLL)  # allow-timeout: a whole copy
        check("the spare is ready again", again, "" if again else seen(back))
        main._end(main.server)
        # The last one to close it takes its log away. Windows ends the program at once, so there is no stop to look at.
        check("its database was closed", sys.platform == "win32" or not Path(main.home, "relay.db-wal").exists())
        check("the spare takes over", wait_for(lambda: me(visitor) == "Spare", timeout=30, interval=POLL))  # allow-timeout: the goodbye, then a start
        main._run_server("start a third time")

    with section("the pairing is ended"):
        check("the other one answers again", wait_for(lambda: peer(visitor).get("ready"), timeout=30, interval=POLL))  # allow-timeout: a whole copy
        eq("on the one in charge", visitor.request("DELETE", SPARE).status_code, 200)
        check("the other one is a new install", wait_for(lambda: new_install(main), timeout=30, interval=POLL))  # allow-timeout: it is told, moves the copy away and restarts
        check("which keeps nothing of the pair", wait_for(lambda: not saved(main) and not saved(spare), interval=POLL))
        eq("the one in charge goes on alone", (me(visitor), peer(visitor)), ("Spare", {}))

    with section("the spare leaves by itself"):
        code = visitor.post(SPARE + "/code", json={}).json()["code"]
        joined = main.anonymous().post("/admin/spare", data={"main": f"127.0.0.1:{spare.admin_port}", "pairing": code})
        eq("the two are paired again", joined.status_code, 200)
        check("with a whole copy", wait_for(lambda: peer(visitor).get("ready"), timeout=30, interval=POLL))  # allow-timeout: a restart and a whole copy
        said = leave_pair(main)
        check("not while Relay runs there", said[0] != 0 and "Stop it first" in said[1], str(said))
        eq("which changes nothing", (role(main), role(spare)), ("standby", "active"))
        main._end(main.server)
        said = leave_pair(main)
        check("it leaves once Relay is stopped", said[0] == 0 and "no longer a spare" in said[1], str(said))
        check("and the one in charge heard it", "did not answer" not in said[1], str(said))
        check("which drops the pairing", wait_for(lambda: not saved(spare) and not peer(visitor), interval=POLL))
        eq("and keeps everything", (me(visitor), {"owner", "late", "after"} <= users(visitor)), ("Spare", True))
        main._run_server("start as a new install")
        check("the one that left is a new install", wait_for(lambda: new_install(main), timeout=20, interval=POLL))  # allow-timeout: it moves its copy away first
        check("and its copy is set aside", any(p.name == "relay.db" for p in Path(main.home, "backups").glob("was-spare-*/*")))

done()
