"""Command Center (#494) on the running server: an MCP client with an API key lists tools and runs a safe one, a confirm one waits
for a signed-in person's yes, a blocked one is not there, a key reaches only what it was given, and switching the module off takes
the page and the endpoint away."""

import json
import threading

from _harness import check, done, eq, section, wait_for
from _live import Live, skip_without_server

skip_without_server()

API = "/api/admin/mcp"


def key(user, permissions=None, name="ai app"):
    body = {"name": name, "days": 30}
    if permissions is not None:
        body["permissions"] = permissions
    made = user.post("/api/admin/me/tokens", json=body)
    eq("the key is made", made.status_code, 200)
    return made.json()["secret"]


class Mcp:
    """An MCP client over HTTP: an API key and, after hello, the session."""

    def __init__(self, relay, secret, elicits=False):
        self.client = relay.anonymous(headers={"Authorization": f"Bearer {secret}"})
        self.number = 0
        self.headers = {"Accept": "application/json, text/event-stream"}
        caps = {"elicitation": {}} if elicits else {}
        r = self.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": caps, "clientInfo": {"name": "Test client"}})
        self.hello = r.json().get("result", {}) if r.status_code == 200 else {}
        if "mcp-session-id" in r.headers:
            self.headers["Mcp-Session-Id"] = r.headers["mcp-session-id"]

    def message(self, method, params=None):
        self.number += 1
        return {"jsonrpc": "2.0", "id": self.number, "method": method, "params": params or {}}

    def send(self, method, params=None):
        return self.client.post("/api/mcp", json=self.message(method, params), headers=self.headers)

    def tools(self):
        return {t["name"]: t for t in self.send("tools/list").json()["result"]["tools"]}

    def call(self, name, arguments=None):
        result = self.send("tools/call", {"name": name, "arguments": arguments or {}}).json()["result"]
        return result["isError"], result["content"][0]["text"]


def waiting(person):
    return person.get(f"{API}/approvals").json()["approvals"]


def answered(mcp, person, name, yes, arguments=None):
    """Call a confirm tool, answer it on the page while it waits, and give what the client got."""
    got = {}
    thread = threading.Thread(target=lambda: got.update(zip(("error", "text"), mcp.call(name, arguments))))
    thread.start()
    check("it waits on the page", wait_for(lambda: waiting(person)), waiting(person))
    asked = waiting(person)[0]
    eq("it says who is asking", asked["client"], "Test client")
    eq("the answer is taken", person.post(f"{API}/approvals/{asked['id']}", json={"allow": yes}).status_code, 200)
    thread.join()
    return got, asked


with Live(config={"modules": {"mcp": {"enabled": True}, "propresenter": {"enabled": True}}}) as relay:
    owner = relay.owner()
    operator = relay.user("operator")
    viewer = relay.user("viewer")

    with section("who may"):
        eq("no key is no way in", relay.anonymous().post("/api/mcp", json={}).status_code, 401)
        eq("a sign-in cookie is not a key", owner.post("/api/mcp", json={}).status_code, 401)
        eq("a made-up key is refused", relay.anonymous().post("/api/mcp", json={}, headers={"Authorization": "Bearer nope"}).status_code, 401)
        secret = key(owner)
        other_site = relay.anonymous(headers={"Authorization": f"Bearer {secret}", "Origin": "https://evil.example"})
        eq("a page on another site is refused", other_site.post("/api/mcp", json={}).status_code, 403)
        eq("a viewer does not get the page", viewer.get(API).status_code, 403)
        eq("…or the chat", viewer.post(f"{API}/chat", json={"message": "hi"}).status_code, 403)
        eq("…or the approvals", viewer.get(f"{API}/approvals").status_code, 403)
        eq("…or saving tools", viewer.put(f"{API}/tools", json={"disabled": []}).status_code, 403)
        eq("an operator may not switch tools", operator.put(f"{API}/tools", json={"disabled": []}).status_code, 403)
        eq("…or save pipelines", operator.put(f"{API}/pipelines", json={"pipelines": []}).status_code, 403)
        eq("signed out reads nothing", relay.anonymous().get(API).status_code, 401)

    with section("an MCP client lists tools and runs a safe one"):
        mcp = Mcp(relay, secret)
        eq("hello", (mcp.hello.get("protocolVersion"), "tools" in mcp.hello.get("capabilities", {})), ("2025-06-18", True))
        tools = mcp.tools()
        check("core's tools are there", {"captions-status", "captions-stop", "alerts-list"} <= set(tools), sorted(tools))
        check("every tool is described and typed", all(t["description"] and t["inputSchema"]["type"] == "object" for t in tools.values()))
        eq("a read says so", tools["captions-status"]["annotations"]["readOnlyHint"], True)
        eq("a confirm one says so", tools["captions-stop"]["annotations"]["destructiveHint"], True)
        failed, text = mcp.call("captions-status")
        eq("the safe one runs", failed, False)
        check("with what it read", "running" in text, text)
        eq("notifications are accepted", mcp.client.post("/api/mcp", json={"jsonrpc": "2.0", "method": "notifications/initialized"}, headers=mcp.headers).status_code, 202)
        eq("ping", mcp.send("ping").json()["result"], {})
        eq("an unknown method", mcp.send("resources/list").json()["error"]["code"], -32601)
        eq("a batch is refused", mcp.client.post("/api/mcp", json=[{}], headers=mcp.headers).status_code, 400)
        eq("no stream of its own", mcp.client.get("/api/mcp").status_code, 405)

    with section("a blocked one is absent"):
        every = owner.get("/api/admin/commands").json()["commands"]
        blocked = [c["id"].replace(".", "-") for c in every if c["risk"] == "blocked"]
        check("there is a blocked command to leave out", blocked, every)
        eq("none is served", [b for b in blocked if b in tools], [])
        eq("none is run", [mcp.call(b)[0] for b in blocked], [True] * len(blocked))

    with section("a confirm one asks first"):
        got, asked = answered(mcp, owner, "captions-stop", False)
        eq("a no runs nothing", (got["error"], got["text"]), (True, "Not run: the person said no."))
        got, _ = answered(mcp, owner, "captions-stop", True)
        eq("a yes runs it", got["error"], False)
        eq("nothing is left waiting", waiting(owner), [])

    with section("a no changes nothing"):
        def text_size():
            return owner.get("/api/admin/state").json()["config"]["default_font_px"]

        before = text_size()
        wanted = {"default_font_px": before + 5}
        got, _ = answered(mcp, owner, "captions-font_size", False, wanted)
        eq("the write is not run", (got["error"], got["text"]), (True, "Not run: the person said no."))
        eq("and the setting is as it was", text_size(), before)
        got, _ = answered(mcp, owner, "captions-font_size", True, wanted)
        eq("the same write with a yes changes it", (got["error"], text_size()), (False, before + 5))

    with section("a key cannot say yes"):
        held = {}
        thread = threading.Thread(target=lambda: held.update(zip(("error", "text"), mcp.call("captions-stop"))))
        thread.start()
        check("it waits", wait_for(lambda: waiting(owner)))
        number = waiting(owner)[0]["id"]
        eq("the same key cannot approve its own call", mcp.client.post(f"{API}/approvals/{number}", json={"allow": True}).status_code, 403)
        eq("…or answer a chat question", mcp.client.post(f"{API}/chat/confirm", json={"answers": {}}).status_code, 403)
        eq("another person does not see it", waiting(operator), [])
        owner.post(f"{API}/approvals/{number}", json={"allow": False})
        thread.join()

    with section("a client that can ask its own person"):
        asking = Mcp(relay, secret, elicits=True)
        with asking.client.stream("POST", "/api/mcp", json=asking.message("tools/call", {"name": "captions-stop", "arguments": {}}), headers=asking.headers) as stream:
            eq("the answer is a stream", stream.headers["content-type"], "text/event-stream")
            events = (json.loads(line[6:]) for line in stream.iter_lines() if line.startswith("data: "))
            question = next(events)
            eq("it asks the client's person", question["method"], "elicitation/create")
            check("in plain words", "captions" in question["params"]["message"].lower(), question)
            reply = {"jsonrpc": "2.0", "id": question["id"], "result": {"action": "accept", "content": {"allow": True}}}
            eq("the yes is taken", asking.client.post("/api/mcp", json=reply, headers=asking.headers).status_code, 202)
            result = next(events)
            eq("then it runs", result["result"]["isError"], False)

    with section("a key with permissions of its own"):
        narrow = Mcp(relay, key(owner, ["mcp.use", "session.view"], "read only"))
        some = narrow.tools()
        check("it reads", "captions-status" in some, sorted(some))
        check("it has nothing it was not given", "captions-stop" not in some and "alerts-list" not in some, sorted(some))
        eq("and cannot call it", narrow.call("captions-stop")[0], True)
        eq("a key without mcp.use does not get in", relay.anonymous(headers={"Authorization": f"Bearer {key(owner, ['session.view'], 'no mcp')}"}).post("/api/mcp", json={}).status_code, 403)

    with section("tools switched off and pipelines"):
        saved = owner.put(f"{API}/tools", json={"disabled": ["captions.status"]})
        eq("saved", saved.status_code, 200)
        check("it vanishes from the client", "captions-status" not in mcp.tools())
        eq("and does not run", mcp.call("captions-status")[0], True)
        owner.put(f"{API}/tools", json={"disabled": []})
        piped = owner.put(f"{API}/pipelines", json={"pipelines": [{"name": "Look around", "steps": [{"command": "captions.status"}, {"command": "alerts.list"}]}]})
        eq("the pipeline is saved", piped.json()["pipelines"][0]["tool"], "pipeline-look_around")
        check("it is a tool", "pipeline-look_around" in mcp.tools())
        failed, text = mcp.call("pipeline-look_around")
        eq("it runs as one", (failed, text.startswith("Ran 2 steps.")), (False, True))
        stopping = owner.put(f"{API}/pipelines", json={"pipelines": [{"name": "Bad", "steps": [{"command": blocked[0].replace("-", ".", 1)}]}]})
        eq("a blocked step is refused", stopping.status_code, 400)

    with section("a pipeline that cannot be kept is refused"):
        step = {"steps": [{"command": "captions.status"}]}
        for names in (["!!!"], ["Walk in", "walk  IN!"]):
            refused = owner.put(f"{API}/pipelines", json={"pipelines": [{"name": n, **step} for n in names]})
            eq(f"{names} answers 400", refused.status_code, 400)

    with section("a client that gives up leaves no question"):
        def give_up():
            try:
                mcp.client.post("/api/mcp", json=mcp.message("tools/call", {"name": "captions-stop", "arguments": {}}), headers=mcp.headers, timeout=2)
            except Exception:
                pass

        thread = threading.Thread(target=give_up)
        thread.start()
        check("it waits", wait_for(lambda: waiting(owner)))
        thread.join()
        check("the question goes with it", wait_for(lambda: not waiting(owner)), waiting(owner))

    with section("a rehearsal only reads"):
        changing = [n for n, t in mcp.tools().items() if not t["annotations"]["readOnlyHint"] and not t["annotations"]["destructiveHint"] and not t["inputSchema"].get("required")]
        check("there is a safe command that changes something", changing)
        eq("rehearsal on", owner.post("/api/admin/automation/rehearsal", json={"on": True}).status_code, 200)
        failed, text = mcp.call(changing[0])
        check("it is only described", not failed and text.startswith("Rehearsal: nothing was run."), (changing[0], text))
        owner.post("/api/admin/automation/rehearsal", json={"on": False})

    with section("the audit log and no key for the model"):
        eq("a bad argument is refused", mcp.call("captions-status", {"nonsense": 1})[0], True)
        eq("a chat with no model is refused", owner.post(f"{API}/chat", json={"message": "purple monkey"}).status_code, 409)
        summaries = [e["summary"] for e in owner.get("/api/admin/audit").json()["entries"] if e["action"] == "mcp.refused"]
        check("both are written down", {"Not run: purple monkey", "Not run: captions-status"} <= set(summaries), summaries)
        entries = owner.get("/api/admin/audit").json()["entries"]
        actions = {e["action"] for e in entries}
        check("calls, refusals, approvals and settings are recorded", {"mcp.call", "mcp.refused", "mcp.approve", "mcp.settings"} <= actions, sorted(actions))
        eq("the chat says what it needs", owner.post(f"{API}/chat", json={"message": "stop the captions"}).status_code, 409)
        page = owner.get(API).json()
        eq("no model key", (page["ai"]["ready"], page["manage"]), (False, True))
        check("the page lists every tool with its switch", all("on" in t and t["risk"] != "blocked" for t in page["tools"]) and len(page["tools"]) > 10)

    with section("switched off"):
        eq("off", owner.post("/api/admin/modules/mcp", json={"enabled": False}).status_code, 200)
        eq("the endpoint is gone", mcp.send("tools/list").status_code, 404)
        eq("the page's routes are gone", owner.get(API).status_code, 404)
        check("and the page itself", 'id="page-commandcenter"' not in owner.get("/admin").text)

done()
