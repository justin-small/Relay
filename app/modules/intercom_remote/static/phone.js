// The remote phone (#277): sign in, open the socket, then audio goes to and from Cloudflare Realtime while Relay,
// not this page, decides which tracks it may pull and when it may talk.
(() => {
  const $ = (id) => document.getElementById(id);
  const KEY = "relay-remote-credential", OUT = "relay-remote-signing-out";
  let ws = null, pc = null, mic = null, players = [], blocked = false, iceErrors = [], channels = [], seq = 0, beat = 0, wantOpen = false, retry = 0, pending = {};
  // Audio: whether it was connected (so it comes back by itself), one build at a time, and what the last build asked for.
  let wantAudio = false, building = false, again = false, built = "", failures = 0, rebuild = 0, reconnect = 0;
  let pressed = false, results = {}, pinger = 0;
  // Talk waits for Relay to say the microphone is in the rooms; `micRefused` leaves listening on by itself.
  let talkReady = false, micRefused = false, talkFails = 0;
  const say = (t, bad) => { $("msg").textContent = t || ""; $("msg").className = bad ? "bad" : ""; };
  const send = (o) => ws && ws.readyState === 1 && ws.send(JSON.stringify(o));
  const get = (k) => { try { return localStorage.getItem(k) || ""; } catch (e) { return ""; } };
  const put = (k, v) => { try { v ? localStorage.setItem(k, v) : localStorage.removeItem(k); } catch (e) {} };
  const url = () => (location.protocol === "https:" ? "wss://" : "ws://") + location.host + "/intercom/remote/ws";
  // One request at a time, answered by the reply type Relay sends back.
  const ask = (o, reply) => new Promise((res, rej) => {
    pending[reply] = res; pending.error = (m) => rej(new Error(m.text || "Failed")); pending.abort = rej;
    send(o); setTimeout(() => rej(new Error("No answer from Relay")), 30000);
  }).finally(() => { delete pending[reply]; });

  $("login").onsubmit = async (e) => {
    e.preventDefault(); say("Signing in…");
    try {
      const r = await fetch("/intercom/remote/api/sign-in", { method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ username: $("u").value, password: $("p").value, name: "Browser" }) });
      const j = await r.json();
      if (!r.ok) return say(j.error || "Could not sign in", true);
      put(KEY, j.credential); $("p").value = ""; connect();
    } catch (err) { say("Could not reach the church.", true); }
  };
  $("out").onclick = () => {
    const cred = get(KEY);
    wantOpen = false; wantAudio = false; clearTimeout(reconnect); put(KEY, ""); put(OUT, cred); teardown();
    const old = ws; ws = null; if (old) old.close();
    show(false); say("Signed out."); revoke();
  };
  // Tell Relay the credential is finished with, on a socket of its own, and keep trying until Relay has heard.
  function revoke() {
    let cred = get(OUT); if (!cred) return;
    const s = new WebSocket(url());
    s.onopen = () => s.send(JSON.stringify({ type: "hello", credential: cred }));
    s.onmessage = (ev) => {
      let m; try { m = JSON.parse(ev.data); } catch (e) { return; }
      if (m.type !== "welcome") return;
      if (m.credential) put(OUT, m.credential);
      s.send(JSON.stringify({ type: "signout" }));
    };
    s.onclose = (ev) => { if (ev.code === 4401 || ev.code === 4403) put(OUT, ""); else setTimeout(revoke, 5000); };
  }

  function show(on) { $("login").hidden = on; $("app").hidden = !on; }

  function connect() {
    const cred = get(KEY); if (!cred) return show(false);
    wantOpen = true; say("Connecting…");
    const sock = ws = new WebSocket(url());
    sock.onopen = () => send({ type: "hello", credential: cred });
    sock.onmessage = (ev) => {
      let m; try { m = JSON.parse(ev.data); } catch (e) { return; }
      // Relay drops a socket that says nothing, so a phone with nothing to say pings.
      if (m.type === "welcome") { clearInterval(pinger); pinger = setInterval(() => send({ type: "ping" }), 25000); }
      if (m.type === "welcome") { retry = 0; channels = m.channels || []; if (m.credential) put(KEY, m.credential);
        $("prod").textContent = m.production || "Remote crew"; draw(); show(true);
        if (wantAudio) build(); else say("Connected. Choose channels, then Connect audio."); }
      else if (m.type === "link") { say(m.text, true); }
      else if (m.type === "cf.talk_ready") { talkReady = true; talkFails = 0; if (mic) $("ptt").disabled = false; if (!building) connectedSay(); }
      else if (m.type === "error" && m.for === "talk") { talkFails++; wantAudio = true; say(m.text, true); }
      else if (m.type === "error" && pending.error && String(m.for || "").startsWith("cf.")) pending.error(m);
      else if (pending[m.type]) pending[m.type](m);
      else if (m.type === "error") say(m.text, true);
      else if (m.type === "channels" || m.type === "config") { channels = m.channels || channels; draw(); follow(); }
      else talkMessage(m);
    };
    sock.onclose = (ev) => {
      if (ws !== sock) return;
      ws = null; clearTimeout(rebuild); clearInterval(pinger); teardown();
      if (pending.abort) pending.abort(new Error("Disconnected."));
      if (ev.code === 4401 || ev.code === 4403) { wantAudio = false; put(KEY, ""); show(false); return say("Sign in again.", true); }
      if (ev.code === 4409) { wantOpen = false; return say("The intercom is open in another tab. Reload to use it here.", true); }
      if (!wantOpen) return;
      show(!!get(KEY) && channels.length > 0); say(ev.code === 4503 ? "Lost the link to the church. Reconnecting…" : "Disconnected. Reconnecting…", true);
      // A microphone that keeps failing waits longer each time: each try asks Relay's cloud again.
      reconnect = setTimeout(connect, Math.min(30000, 1000 * 2 ** (retry++ + talkFails)));
    };
  }

  const ids = (may, picked) => channels.filter((c) => c[may] && c[picked]).map((c) => c.id);
  const listening = () => ids("can_listen", "listen_selected");
  const talking = () => ids("can_talk", "talk_selected");

  // ---- what Relay answers to the talk button, in the crew page's words
  const DENIED = { busy: "Busy · someone with priority is talking", full: "Channel is full", muted: "Muted by an operator", not_allowed: "Not allowed to talk here" };
  const ENDED = { expired: "Lost the link", latch_limit: "Latch limit reached", muted: "Muted by an operator", rights: "Your talk right was removed",
    replaced: "Talking from another phone", released_by_operator: "Released by an operator", channel_removed: "Channel removed" };
  const ordinal = (n) => n + (["th", "st", "nd", "rd"][(n % 100 - 20) % 10] || ["th", "st", "nd", "rd"][n % 100] || "th");
  function resultText(r) {
    if (r.state === "talking") return "Talking";
    if (r.state === "waiting") return "Waiting · you're " + ordinal(r.position) + " in line";
    if (r.state === "cut") return "Cut off" + (r.by ? " · " + r.by + " has priority" : "");
    return r.state === "denied" ? DENIED[r.reason] || "Not allowed" : ENDED[r.reason] || "Stopped";
  }
  function talkMessage(m) {
    const state = { "talk.granted": "talking", "talk.queued": "waiting", "talk.denied": "denied", "talk.preempted": "cut", "talk.released": "ended" }[m.type];
    if (!state) return;
    results[m.channel] = { state, position: m.position, reason: m.reason, by: m.by };
    paint();
  }
  // The microphone is open, and the button says Talking, only while Relay holds a lease for this phone.
  function paint() {
    const all = Object.values(results), live = all.some((r) => r.state === "talking");
    if (mic) mic.getAudioTracks()[0].enabled = pressed && live;
    const p = $("ptt");
    p.classList.toggle("on", live);
    p.classList.toggle("no", !live && all.length > 0);
    p.textContent = live ? "Talking" : all.length ? resultText(all[0]) : pressed ? "Talking…" : "Hold to talk";
    draw();
  }

  function draw() {
    $("chs").textContent = "";
    for (const c of channels) {
      const row = document.createElement("div"); row.className = "ch";
      const name = document.createElement("b"); name.textContent = c.name; row.append(name);
      if (results[c.id]) { const s = document.createElement("span"); s.className = "res " + results[c.id].state; s.textContent = resultText(results[c.id]); row.append(s); }
      for (const [key, can, label] of [["listen_selected", c.can_listen, "Listen"], ["talk_selected", c.can_talk, "Talk"]]) {
        if (!can) continue;
        const l = document.createElement("label"), i = document.createElement("input");
        i.type = "checkbox"; i.style.width = "auto"; i.style.margin = "0 6px 0 0"; i.checked = !!c[key];
        i.onchange = () => { c[key] = i.checked; send({ type: "choice", channel: c.id, talk_selected: !!c.talk_selected,
          listen_selected: !!c.listen_selected, volume: c.volume ?? 100 }); follow(); };
        l.append(i, label); row.append(l);
      }
      $("chs").append(row);
    }
  }

  const signature = () => JSON.stringify([listening(), talking()]);
  // The channels changed while audio is on: connect it again for the new ones.
  function follow() { if ((wantAudio || building) && signature() !== built) build(); }
  async function build() {
    clearTimeout(rebuild);
    if (building) { again = true; return; }
    building = true;
    do {
      again = false;
      try { await audio(); wantAudio = true; failures = 0; }
      catch (e) {
        say(e.message, true);
        if (wantAudio && !again && ws) rebuild = setTimeout(build, Math.min(30000, 2000 * 2 ** failures++));
      }
    } while (again && ws && ws.readyState === 1);
    building = false;
  }

  async function audio() {
    up(); teardown(); say("Connecting audio…");
    built = signature();
    let wantTalk = talking().length > 0;
    micRefused = false;
    // The microphone prompt first: Cloudflare drops a session nothing connects to within a few seconds, and a person
    // can take longer than that to answer the prompt.
    if (wantTalk) {
      try { mic = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } }); }
      catch (e) { wantTalk = false; micRefused = true; }          // no microphone is no reason not to listen
    }
    const s = await ask({ type: "cf.open" }, "cf.session");
    if (!s.sessionId) throw new Error("No session");
    // Relay hands over TURN as well as STUN when it can: some mobile networks block Cloudflare's direct UDP.
    const ice = Array.isArray(s.iceServers) && s.iceServers.length ? s.iceServers : [{ urls: "stun:stun.cloudflare.com:3478" }];
    const conn = pc = new RTCPeerConnection({ bundlePolicy: "max-bundle", iceServers: ice });
    iceErrors = [];
    pc.onicecandidateerror = (e) => { if (iceErrors.length < 10) iceErrors.push(`${e.errorCode} ${(e.url || "").split("?")[0]} ${e.errorText || ""}`.trim()); };
    pc.onconnectionstatechange = () => {
      if (conn !== pc) return;
      if (conn.connectionState === "connected") send({ type: "cf.connected" });
      if (conn.connectionState === "failed" && wantAudio) build();
    };
    // One player per track (one per channel, or one in all for a phone that talks): a single element would play only the last track pulled.
    pc.ontrack = (e) => {
      const el = document.createElement("audio"); el.autoplay = true; el.playsInline = true;
      el.srcObject = new MediaStream([e.track]); $("aud").append(el); players.push(el);
      el.play().catch(() => { blocked = true; say("Tap anywhere to hear the channels.", true); });
    };
    if (wantTalk) {
      const track = mic.getAudioTracks()[0]; track.enabled = false;        // open only while Relay says so
      const t = pc.addTransceiver(track, { direction: "sendonly" });
      await pc.setLocalDescription(await pc.createOffer());
      const out = await ask({ type: "cf.push", mid: t.mid, sessionDescription: { type: "offer", sdp: pc.localDescription.sdp } }, "cf.pushed");
      await pc.setRemoteDescription(out.sessionDescription);
      // Cloudflare hangs, then refuses, a pull into a session whose connection is not up yet.
      try { await connected(pc); } catch (e) { await diag(pc); throw e; }
    }
    if (listening().length) {
      const out = await ask({ type: "cf.pull" }, "cf.pulled");
      if (out.sessionDescription) {
        await pc.setRemoteDescription(out.sessionDescription);
        await pc.setLocalDescription(await pc.createAnswer());
        await ask({ type: "cf.renegotiate", sessionDescription: { type: "answer", sdp: pc.localDescription.sdp } }, "cf.renegotiated");
      }
    }
    connectedSay();
  }
  function connectedSay() {
    if (micRefused) return say("Listening only. Talk is off because the microphone was not allowed.", true);
    say(mic && !talkReady ? "Audio connected. Getting Talk ready…" : "Audio connected.");
  }
  function connected(conn) {
    return new Promise((res, rej) => {
      const check = () => {
        if (conn.connectionState === "connected") { done(); res(); }
        else if (["failed", "closed"].includes(conn.connectionState)) { done(); rej(new Error("Could not connect audio.")); }
      };
      const timer = setTimeout(() => { done(); rej(new Error("Audio did not connect. Try again.")); }, 15000);
      const done = () => { clearTimeout(timer); conn.removeEventListener("connectionstatechange", check); };
      conn.addEventListener("connectionstatechange", check); check();
    });
  }
  // When audio does not connect, tell Relay why, for its log: the states and the kinds of candidate each side had.
  async function diag(conn) {
    const o = { type: "cf.diag", connection: conn.connectionState, ice: conn.iceConnectionState,
      gathering: conn.iceGatheringState, signaling: conn.signalingState, local: [], pairs: [], errors: iceErrors.slice(),
      servers: (conn.getConfiguration().iceServers || []).map((x) => [].concat(x.urls).length + " urls" + (x.username ? " with credentials" : "")),
      remote: ((conn.remoteDescription && conn.remoteDescription.sdp) || "").split(/\r?\n/)
        .filter((l) => l.startsWith("a=candidate") || l.startsWith("a=ice-lite")).slice(0, 10) };
    try {
      (await conn.getStats()).forEach((r) => {
        if (r.type === "local-candidate") o.local.push([r.candidateType, r.relayProtocol || r.protocol, (r.address || r.ip || "").includes(":") ? "v6" : "v4"].join(" "));
        if (r.type === "candidate-pair") o.pairs.push([r.state, r.nominated ? "nominated" : "", r.requestsSent || 0, r.responsesReceived || 0].join(" "));
      });
    } catch (e) {}
    o.local = o.local.slice(0, 20); o.pairs = o.pairs.slice(0, 20);
    send(o);
  }
  $("go").onclick = () => build();

  function down() {
    const to = talking(); if (pressed || !to.length || !mic || !talkReady) return;
    pressed = true; results = {}; paint();
    send({ type: "talk.request", channels: to, seq: ++seq, latched: false });
    beat = setInterval(() => send({ type: "talk.beat" }), 1000);
  }
  function up() {
    if (!pressed) return;
    pressed = false; clearInterval(beat);
    if (mic) mic.getAudioTracks()[0].enabled = false;
    send({ type: "talk.release" });
    $("ptt").classList.remove("on");
    setTimeout(() => { if (!pressed) { results = {}; paint(); } }, 1500);
  }
  const p = $("ptt");
  p.addEventListener("contextmenu", (e) => e.preventDefault());       // a long press must not open a menu or select text
  p.addEventListener("selectstart", (e) => e.preventDefault());
  p.addEventListener("pointerdown", (e) => { e.preventDefault(); down(); });
  for (const ev of ["pointerup", "pointercancel", "pointerleave"]) p.addEventListener(ev, up);

  function teardown() {
    clearInterval(beat); pressed = false; results = {}; paint();
    $("ptt").disabled = true; talkReady = false;
    if (mic) mic.getTracks().forEach((t) => t.stop()); mic = null;
    if (pc) pc.close(); pc = null;
    for (const el of players) { el.srcObject = null; el.remove(); } players = []; blocked = false;
  }
  // A browser that refused to start a player without a tap gets it on the next one.
  document.addEventListener("pointerdown", () => {
    if (!blocked) return; blocked = false;
    for (const el of players) el.play().catch(() => {});
    say("");
  }, true);
  revoke();
  if (get(KEY)) connect();
})();
