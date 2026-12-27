/* The Intercom tab of the crew page (#240): talk and listen on the channels the signed-in user is on.

   The phone never decides who hears what. It signs in to /intercom/ws with a device credential, asks for a LiveKit
   token per channel it joins, and asks the server for a talk lease before its microphone is let through: the server
   unmutes the phone's armed track on a grant, and this page also keeps the microphone track disabled except while a
   lease is held. Names and text from the server are set as text, never as HTML. The plain helpers at the top have no
   browser in them and are tested on their own (tests/js/intercom_crew.test.mjs). */
(function (root) {
  'use strict';

  // ------------------------------------------------------------------ plain helpers
  const BACKOFF_S = [1, 2, 4, 8];
  function backoff(n) { return BACKOFF_S[Math.min(n, BACKOFF_S.length - 1)]; }
  // Waits between tries to join a channel: longer than the socket's, because each try spends one of the phone's tokens.
  const JOIN_S = [2, 4, 8, 16, 30];
  const JOIN_WAIT_MS = 10000;
  function joinBackoff(n) { return JOIN_S[Math.min(n, JOIN_S.length - 1)]; }
  function clock(ms) {
    const s = Math.max(0, Math.floor(ms / 1000));
    return Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
  }

  function activityText(a) {
    const names = ((a && a.talkers) || []).map(function (t) { return t.name; });
    if (names.length) return names.join(', ') + ' talking';
    if (a && typeof a.listening === 'number') return 'Quiet · ' + a.listening + ' listening';
    return 'Quiet';
  }

  // What one channel's answer to a talk request looks like on screen.
  function resultText(r) {
    if (!r) return '';
    switch (r.state) {
      case 'talking': return 'Talking';
      case 'waiting': return "Waiting · you're " + ordinal(r.position) + ' in line';
      case 'cut': return 'Cut off' + (r.by ? ' · ' + r.by + ' has priority' : '');
      case 'denied': return DENIED[r.reason] || 'Not allowed';
      case 'ended': return ENDED[r.reason] || 'Stopped';
      case 'noaudio': return 'No audio';
      default: return '';
    }
  }
  const DENIED = { busy: 'Busy · someone with priority is talking', full: 'Channel is full', muted: 'Muted by an operator',
    not_allowed: 'Not allowed to talk here' };
  const ENDED = { expired: 'Lost the link', latch_limit: 'Latch limit reached', muted: 'Muted by an operator',
    rights: 'Your talk right was removed', replaced: 'Talking from another phone', released_by_operator: 'Released by an operator',
    channel_removed: 'Channel removed', no_audio: 'No audio: your microphone could not be opened', held_limit: 'Talk limit reached',
    not_selected: 'Talk turned off' };
  function ordinal(n) {
    const v = n % 100;
    return n + (['th', 'st', 'nd', 'rd'][(v - 20) % 10] || ['th', 'st', 'nd', 'rd'][v] || 'th');
  }

  // The state of one press across channels: which channels hold a lease, are waiting, or were refused.
  function applyTalkMessage(results, m) {
    const ch = m.channel;
    switch (m.type) {
      case 'talk.granted': results[ch] = { state: 'talking' }; break;
      case 'talk.queued': results[ch] = { state: 'waiting', position: m.position }; break;
      case 'talk.denied': results[ch] = { state: 'denied', reason: m.reason }; break;
      case 'talk.preempted': results[ch] = { state: 'cut', by: m.by }; break;
      case 'talk.released': results[ch] = { state: 'ended', reason: m.reason }; break;
      default: return false;
    }
    return true;
  }

  function holding(results) {
    return Object.keys(results).some(function (c) { return results[c].state === 'talking'; });
  }
  function busy(results) {
    return Object.keys(results).some(function (c) { return results[c].state === 'talking' || results[c].state === 'waiting'; });
  }

  // Which channels the phone must be in a room for: listening, or talking only (subscribe off on the server side).
  function wantedRooms(channels) {
    return channels.filter(function (c) {
      return (c.can_listen && c.listen_selected) || (c.can_talk && c.talk_selected);
    }).map(function (c) { return c.id; });
  }
  function talkTargets(channels) {
    return channels.filter(function (c) { return c.can_talk && c.talk_selected; }).map(function (c) { return c.id; });
  }

  function guessName(ua) {
    ua = ua || '';
    const dev = /iPhone/.test(ua) ? 'iPhone' : /iPad/.test(ua) ? 'iPad' : /Android/.test(ua) ? 'Android phone' :
      /Mac/.test(ua) ? 'Mac' : /Windows/.test(ua) ? 'Windows PC' : 'Phone';
    const br = /Edg\//.test(ua) ? 'Edge' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' :
      /Firefox\//.test(ua) ? 'Firefox' : 'browser';
    return dev + ' ' + br;
  }

  const HEADSET = /(airpods|headset|headphone|bluetooth|beats|bose|jabra|buds|earbuds|wired)/i;
  function isHeadset(label) { return HEADSET.test(label || ''); }

  const logic = { backoff: backoff, activityText: activityText, resultText: resultText, applyTalkMessage: applyTalkMessage,
    holding: holding, busy: busy, wantedRooms: wantedRooms, talkTargets: talkTargets, guessName: guessName,
    isHeadset: isHeadset, ordinal: ordinal, joinBackoff: joinBackoff, clock: clock };
  if (typeof module !== 'undefined' && module.exports) { module.exports = logic; return; }
  root.RelayIntercomLogic = logic;

  // ------------------------------------------------------------------ the page
  const doc = root.document;
  const $ = function (id) { return doc.getElementById(id); };
  const LK = root.LivekitClient;
  const box = $('ic');
  if (!box) return;
  if (!LK || !root.WebSocket || !(root.navigator.mediaDevices && root.navigator.mediaDevices.getUserMedia)) {
    $('icUnsupported').hidden = false;
    return;
  }
  const KEY = 'relay-intercom-credential';
  const OFF = 'relay-intercom-signed-out';          // somebody signed this phone out; wait to be asked
  const secure = root.location.protocol === 'https:';
  const WS_URL = (secure ? 'wss://' : 'ws://') + root.location.host + '/intercom/ws';
  const RTC_URL = (secure ? 'wss://' : 'ws://') + root.location.host + '/intercom';   // livekit-client adds /rtc

  const st = {
    ws: null, online: false, tries: 0, retry: null, rtt: null, pingAt: 0, channels: [], production: '', activity: {},
    rooms: new Map(),                 // channel id -> { room, joining, pub: LocalAudioTrack|null }
    results: {}, seq: 0, latched: false, pressed: false, beat: null, mic: null, muteAll: false, wake: null,
    lastCut: '', joinTries: 0, joinRetry: null, since: 0,
    hold: null,                       // what is holding Talk down: a pointer, Enter or Space
    asked: [], down: new Map(),       // channels of this press; channel id -> why it has no audio
    getting: null                     // the microphone request under way
  };

  function off(v) {
    try {
      if (v === undefined) return !!root.localStorage.getItem(OFF);
      if (v) root.localStorage.setItem(OFF, '1'); else root.localStorage.removeItem(OFF);
    } catch (e) { /* private browsing */ }
    return !!v;
  }

  function store() { return $('icKeep').checked ? root.localStorage : root.sessionStorage; }
  function getCred() {
    try { return root.localStorage.getItem(KEY) || root.sessionStorage.getItem(KEY) || ''; } catch (e) { return ''; }
  }
  function setCred(v) {
    try {
      root.localStorage.removeItem(KEY); root.sessionStorage.removeItem(KEY);
      if (v) store().setItem(KEY, v);
    } catch (e) { /* private browsing: the credential then lasts only until the next page load */ }
  }
  function announce(text) { relayUI.say($('icLive'), text, false, { plain: true }); }

  // ---- credential: made once from the signed-in crew session
  async function ensureCredential() {
    if (getCred()) return getCred();
    const res = await fetch('/intercom/api/phones', {
      method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: guessName(root.navigator.userAgent), platform: /iPhone|iPad/.test(root.navigator.userAgent) ? 'ios' :
        /Android/.test(root.navigator.userAgent) ? 'android' : 'web' })
    });
    if (res.status === 401) { root.location.reload(); throw new Error('signed out'); }
    if (!res.ok) throw new Error('could not sign this phone in');
    setCred((await res.json()).credential);
    return getCred();
  }

  // ---- the socket
  function send(m) { if (st.ws && st.ws.readyState === 1) st.ws.send(JSON.stringify(m)); }

  async function connect() {
    clearTimeout(st.retry);
    if (off()) return stop('out');
    let cred;
    try { cred = await ensureCredential(); } catch (e) { return later(); }
    const ws = new root.WebSocket(WS_URL);
    st.ws = ws;
    ws.onopen = function () { ws.send(JSON.stringify({ type: 'hello', credential: cred })); };
    ws.onmessage = function (ev) {
      if (st.ws !== ws) return;
      heard();
      let m; try { m = JSON.parse(ev.data); } catch (e) { return; } onMessage(m);
    };
    ws.onclose = function (ev) {
      if (st.ws !== ws) return;
      st.ws = null;
      heard();
      setOnline(false);
      if (ev.code === 4409) return stop('elsewhere');              // taking it back would only take it from the other tab
      if (ev.code === 4403) { setCred(''); off(true); return stop('out'); }
      if (ev.code === 4401) setCred('');                           // expired or from another sign-in: make a new credential
      later();
    };
  }
  // Stay off the intercom until the user asks for it here.
  function stop(why) {
    clearTimeout(st.retry);
    Array.from(st.rooms.keys()).forEach(leave);
    box.hidden = false;
    box.classList.add('offline');
    $('icDown').hidden = true;
    $('icStopText').textContent = why === 'out' ? 'This phone was signed out of the intercom.' : 'The intercom is open in another tab.';
    $('icStopGo').textContent = why === 'out' ? 'Sign in again' : 'Use it here';
    $('icStop').hidden = false;
    announce($('icStopText').textContent);
  }
  $('icStopGo').addEventListener('click', function () {
    off(false); $('icStop').hidden = true; st.tries = 0; connect();
  });
  function later() {
    const s = backoff(st.tries++);
    let left = s;
    $('icDown').hidden = false;
    (function tick() {
      $('icDown').textContent = 'Reconnecting in ' + left + ' s';
      if (left-- > 0) { st.retry = root.setTimeout(tick, 1000); } else { connect(); }
    })();
  }

  function setOnline(on) {
    st.online = on;
    box.classList.toggle('offline', !on);
    if (!on) {
      st.results = {}; st.pressed = false; st.latched = false; st.hold = null; st.since = 0; st.down.clear(); stopBeat(); muteLocal();
      // A token that was asked for will never come on this socket: ask again on the next one.
      st.rooms.forEach(function (slot, id) { if (!slot.room) leave(id); });
      $('icDown').hidden = false;
      announce('Intercom disconnected');
    } else {
      $('icDown').hidden = true;
      announce('Intercom connected');
    }
    render();
  }

  function onMessage(m) {
    switch (m.type) {
      case 'welcome':
        st.tries = 0;
        if (m.credential) setCred(m.credential);
        st.channels = m.channels || []; st.production = m.production || ''; st.activity = m.activity || {};
        showRemote(m.remote); setOnline(true); startPing();
        // Rooms that lost their server along with the socket take long to give up: join them again now.
        Array.from(st.rooms).forEach(function (r) { if (r[1].lost) leave(r[0]); });
        syncRooms(); render();
        break;
      case 'remote': showRemote(m.online); break;
      case 'config':
        st.channels = m.channels || []; st.production = m.production || '';
        syncRooms(); render();
        break;
      case 'activity': st.activity[m.channel] = m; render(); break;
      case 'pong': st.rtt = Math.round(root.performance.now() - st.pingAt); setOnline(true); break;
      case 'token': joinWith(m); break;
      case 'error':
        if (m.for === 'talk') announce(m.text);
        if (m.for === 'token') failJoin(m.channel, st.rooms.get(m.channel), m.text);
        break;
      case 'talk.warning': {
        const c = chan(m.channel);
        $('icLatchWarn').textContent = 'Latch ends in ' + m.seconds_left + ' s' + (c ? ' on ' + c.name : '') + '.';
        $('icLatchWarn').hidden = false; announce($('icLatchWarn').textContent);
        break;
      }
      default:
        if (applyTalkMessage(st.results, m)) onTalk(m);
    }
  }

  function onTalk(m) {
    const ch = chan(m.channel);
    const name = ch ? ch.name : 'a channel';
    if (m.type === 'talk.granted') setTrack(m.channel, true);
    else setTrack(m.channel, false);
    if (m.type === 'talk.preempted') {
      st.lastCut = 'Cut off on ' + name + '. ' + m.by + ' has priority.';
      $('icCut').textContent = st.lastCut; $('icCut').hidden = false; announce(st.lastCut);
    }
    // Every channel of a latch is over: the next tap starts a new one.
    if (st.latched && !busy(st.results) && st.asked.every(function (c) { return st.results[c]; })) {
      st.latched = false; st.pressed = false; $('icLatchWarn').hidden = true;
    }
    if (!holding(st.results)) st.since = 0; else if (!st.since) st.since = Date.now();
    if (!busy(st.results) && st.pressed === false) stopBeat();
    render();
  }
  root.addEventListener('beforeunload', function () { send({ type: 'talk.release' }); });

  function startPing() {
    clearInterval(st.pinger);
    st.pinger = root.setInterval(ping, 25000);
    ping();
  }
  // A link that has died without closing answers nothing: give each ping 8 s before taking the socket for dead.
  function ping() {
    st.pingAt = root.performance.now();
    send({ type: 'ping' });
    if (!st.dead) st.dead = root.setTimeout(dead, 8000);
  }
  function heard() { clearTimeout(st.dead); st.dead = null; }
  function dead() {
    st.dead = null;
    const ws = st.ws;
    if (!ws) return;
    st.ws = null;                    // its close may be minutes coming: nothing more is taken from it
    ws.close();
    clearInterval(st.pinger);
    setOnline(false);
    later();
  }

  // ---- rooms
  function chan(id) { return st.channels.find(function (c) { return c.id === id; }); }

  function syncRooms() {
    const want = wantedRooms(st.channels);
    want.forEach(function (id) { if (!st.rooms.has(id)) join(id); else publishIfArmed(id); });
    Array.from(st.rooms.keys()).forEach(function (id) { if (want.indexOf(id) === -1) leave(id); });
    applyVolumes();
  }
  function join(id) {
    const slot = { room: null, joining: true, pub: null };
    st.rooms.set(id, slot);
    slot.wait = root.setTimeout(function () { failJoin(id, slot, 'The intercom server did not answer.'); }, JOIN_WAIT_MS);
    send({ type: 'token', channel: id });
  }
  // The token was refused or never answered: forget the try and ask again later.
  function failJoin(id, slot, why) {
    if (!slot || st.rooms.get(id) !== slot || slot.room) return;
    clearTimeout(slot.wait);
    st.rooms.delete(id);
    lost(id, why);
    retryJoins();
  }
  function lost(id, why) {
    st.down.set(id, why);
    announce(mediaText());
    render();
  }
  function mediaText() {
    const why = st.down.values().next().value;
    return why ? 'No audio: ' + why.charAt(0).toLowerCase() + why.slice(1).replace(/\.$/, '') : '';
  }
  // Whether this channel's microphone really is in its room.
  function live(id) {
    const slot = st.rooms.get(Number(id));
    return !!(slot && slot.sent && !st.down.has(Number(id)));
  }
  function retryJoins() {
    if (st.joinRetry || !st.online) return;
    st.joinRetry = root.setTimeout(function () {
      st.joinRetry = null;
      if (st.online) syncRooms();
    }, 1000 * joinBackoff(st.joinTries++));
  }
  async function joinWith(m) {
    const slot = st.rooms.get(m.channel);
    if (!slot || slot.room) return;
    clearTimeout(slot.wait);
    const room = new LK.Room({ adaptiveStream: false, dynacast: false });
    slot.room = room;
    room.on(LK.RoomEvent.TrackSubscribed, function (track) {
      if (track.kind !== 'audio') return;
      const el = track.attach();
      el.dataset.channel = m.channel; el.style.display = 'none';
      doc.body.appendChild(el);
      applyVolumes();
    });
    room.on(LK.RoomEvent.TrackUnsubscribed, function (track) { track.detach().forEach(function (e) { e.remove(); }); });
    room.on(LK.RoomEvent.Disconnected, function () {
      if (st.rooms.get(m.channel) === slot) {
        st.rooms.delete(m.channel);
        lost(m.channel, 'The connection to the intercom server was lost.');
        retryJoins();
      }
    });
    // It first tries to carry on where it was (SignalReconnecting), then starts over.
    [LK.RoomEvent.SignalReconnecting, LK.RoomEvent.Reconnecting].forEach(function (event) {
      room.on(event, function () {
        if (st.rooms.get(m.channel) !== slot) return;
        slot.lost = true;
        lost(m.channel, 'Reconnecting to the intercom server.');
      });
    });
    room.on(LK.RoomEvent.Reconnected, function () {
      if (st.rooms.get(m.channel) !== slot) return;
      slot.lost = false; st.down.delete(m.channel); render();
    });
    // Relay allows publishing after the join, so a first try may have been refused.
    room.on(LK.RoomEvent.ParticipantPermissionsChanged, function () {
      slot.again = true;
      publishIfArmed(m.channel);
    });
    try {
      await room.connect(RTC_URL, m.token, { autoSubscribe: true });
      slot.joining = false;
      st.joinTries = 0;
      st.down.delete(m.channel);
      applyVolumes();
      render();
      publishIfArmed(m.channel);
    } catch (e) {
      if (st.rooms.get(m.channel) === slot) {
        st.rooms.delete(m.channel);
        lost(m.channel, 'The intercom server could not be reached.');
      }
      retryJoins();
    }
  }
  function leave(id) {
    const slot = st.rooms.get(id);
    st.rooms.delete(id);
    st.down.delete(id);
    if (slot) clearTimeout(slot.wait);
    if (slot && slot.room) slot.room.disconnect();
    doc.querySelectorAll('audio[data-channel="' + id + '"]').forEach(function (e) { e.remove(); });
  }

  // ---- the microphone: captured once, a clone published to each channel that has Talk selected, disabled between presses
  function ensureMic() {
    if (st.mic && st.mic.readyState === 'live') return Promise.resolve(st.mic);
    // Every channel asks at once: they share one request.
    if (!st.getting) st.getting = getMic().finally(function () { st.getting = null; });
    return st.getting;
  }
  async function getMic() {
    try {
      const stream = await root.navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 } });
      const mic = stream.getAudioTracks()[0];
      mic.enabled = false;
      mic.onended = function () { if (st.mic === mic) micGone(); };
      st.mic = mic;
      $('icMic').hidden = true;
      routeCheck();
      return mic;
    } catch (e) {
      $('icMic').textContent = 'The microphone is blocked. Allow it for this site in the browser settings, then try again.';
      $('icMic').hidden = false;
      return null;
    }
  }
  // Unplugged or flat: every room holds a copy of the dead track, so each is published again from a new microphone.
  async function micGone() {
    st.mic = null;
    const ids = Array.from(st.rooms.keys());
    ids.forEach(unpublish);
    render();
    routeCheck();
    await Promise.all(ids.map(publishIfArmed));
    if (!st.mic && talkTargets(st.channels).length) {
      $('icMic').textContent = 'The microphone was disconnected. Connect one, then press Talk.';
      $('icMic').hidden = false;
      announce($('icMic').textContent);
    }
  }
  function unpublish(id) {
    const slot = st.rooms.get(id);
    if (!slot || !slot.pub) return;
    const track = slot.pub;
    slot.pub = null; slot.sent = false;
    track.mediaStreamTrack.enabled = false;
    if (slot.room.localParticipant.unpublishTrack) {
      Promise.resolve(slot.room.localParticipant.unpublishTrack(track, true)).catch(function () { /* already gone */ });
    }
  }
  async function publishIfArmed(id) {
    const slot = st.rooms.get(id), ch = chan(id);
    if (!slot || !slot.room || slot.joining || slot.pub || !(ch && ch.can_talk && ch.talk_selected)) return;
    const mic = await ensureMic();
    if (!mic || slot.pub || st.rooms.get(id) !== slot) return;
    const clone = mic.clone();
    clone.enabled = !!(st.results[id] && st.results[id].state === 'talking');
    const track = new LK.LocalAudioTrack(clone, undefined, true);
    slot.pub = track;
    slot.again = false;
    try {
      await slot.room.localParticipant.publishTrack(track, { dtx: true, red: false, source: LK.Track.Source.Microphone,
        name: 'mic', audioPreset: { maxBitrate: 24000 } });
    } catch (e) {
      if (slot.pub !== track) return;
      slot.pub = null;
      if (slot.again) await publishIfArmed(id);             // allowed while this try was still out
      return;
    }
    if (slot.pub !== track) return;
    slot.sent = true;
    clone.enabled = !!(st.results[id] && st.results[id].state === 'talking');
    render();
  }
  function setTrack(id, on) {
    const slot = st.rooms.get(id);
    if (slot && slot.pub) slot.pub.mediaStreamTrack.enabled = !!on;
  }
  function muteLocal() { st.rooms.forEach(function (_s, id) { setTrack(id, false); }); }

  function applyVolumes() {
    doc.querySelectorAll('audio[data-channel]').forEach(function (el) {
      const c = chan(Number(el.dataset.channel));
      el.volume = st.muteAll || !c ? 0 : Math.max(0, Math.min(1, c.volume / 100));
    });
  }

  // ---- pressing to talk
  async function press(latched, hold) {
    if (!st.online || st.pressed) return;
    const targets = talkTargets(st.channels);
    if (!targets.length) return;
    st.pressed = true; st.latched = !!latched; st.hold = hold === undefined ? null : hold; st.asked = targets;
    st.results = {}; $('icCut').hidden = true;
    st.rooms.forEach(function (s) { if (s.room && s.room.startAudio) s.room.startAudio().catch(function () {}); });
    render();
    if (!(await ensureMic())) { st.pressed = false; st.latched = false; render(); return; }
    await Promise.all(targets.map(publishIfArmed));
    if (!st.pressed) return;               // let go while the microphone was starting
    send({ type: 'talk.request', channels: targets, seq: ++st.seq, latched: !!latched });
    startBeat();
    render();
  }
  function release() {
    if (!st.pressed) return;
    st.pressed = false; st.latched = false; st.hold = null; st.since = 0;
    send({ type: 'talk.release' });
    muteLocal(); stopBeat();
    $('icLatchWarn').hidden = true;
    root.setTimeout(function () { if (!st.pressed) { st.results = {}; render(); } }, 1500);
    render();
  }
  // The end of a hold: only what started it ends it, and never a latch. With no argument, whatever is holding.
  function letGo(hold) { if (!st.latched && st.hold !== null && (hold === undefined || st.hold === hold)) release(); }
  // While talking the link is checked every 10 s, so a dead one does not leave "Talking" on screen.
  function startBeat() {
    stopBeat();
    st.beat = root.setInterval(function () { send({ type: 'talk.beat' }); }, 2000);
    st.talkPing = root.setInterval(ping, 10000);
  }
  function stopBeat() { clearInterval(st.beat); clearInterval(st.talkPing); st.beat = null; }

  // ---- drawing
  function shown(id) {
    const r = st.results[id];
    return r && r.state === 'talking' && !live(id) ? { state: 'noaudio' } : r;
  }
  function paintChip() {
    const bad = st.online ? mediaText() : '';
    // Relay answers before the channels' audio is there: nobody would be heard yet.
    const joining = wantedRooms(st.channels).some(function (id) { const s = st.rooms.get(id); return !s || s.joining; });
    $('icLocal').textContent = !st.online ? 'Local: offline' : bad || (joining ? 'Local: connecting audio…' :
      'Local: connected' + (st.rtt === null ? '' : ' · ' + st.rtt + ' ms'));
    $('icLocal').className = 'chip ' + (!st.online || bad ? 'bad' : joining ? 'warn' : 'ok');
  }
  const el = relayUI.el;
  // Shown only while something lets crew in from outside; Relay says nothing otherwise.
  function showRemote(online) {
    const chip = $('icRemote');
    chip.hidden = typeof online !== 'boolean';
    chip.textContent = online ? 'Remote: online' : 'Remote: offline';
    chip.className = 'chip ' + (online ? 'ok' : 'warn');
  }
  function talkLabel() {
    if (!st.pressed) return 'Hold to talk';
    const ids = Object.keys(st.results);
    if (holding(st.results)) {
      if (!ids.some(function (id) { return st.results[id].state === 'talking' && live(id); })) return 'No audio';
      return 'Talking' + (st.latched ? ' (latched)' : '') + ' · ' + clock(Date.now() - st.since);
    }
    if (busy(st.results)) return 'Waiting';
    return ids.length ? resultText(st.results[ids[0]]) : 'Connecting…';
  }
  root.setInterval(function () { if (st.since) $('icTalk').textContent = talkLabel(); }, 500);
  function choose(c, patch) {
    Object.assign(c, patch);
    if (!c.talk_selected) {
      unpublish(c.id);
      delete st.results[c.id];
      st.asked = st.asked.filter(function (id) { return id !== c.id; });
      if (st.pressed && !talkTargets(st.channels).length) release();
    }
    send({ type: 'choice', channel: c.id, talk_selected: !!c.talk_selected, listen_selected: !!c.listen_selected, volume: c.volume });
    syncRooms(); render();
  }

  function render() {
    const up = st.online;
    box.hidden = false;
    paintChip();
    $('icProd').textContent = st.production || 'Intercom';
    $('icProd').hidden = false;
    $('icNoChannels').hidden = !(up && !st.channels.length);
    const list = $('icChannels');
    list.textContent = '';
    st.channels.forEach(function (c) {
      const card = el('div', { className: 'ch' + (up ? '' : ' off') });
      card.style.borderLeftColor = /^#[0-9a-fA-F]{3,8}$/.test(c.colour) ? c.colour : 'var(--line)';
      card.appendChild(el('h3', { text: c.name }));
      const res = shown(c.id);
      card.appendChild(el('div', { className: 'act', text: activityText(st.activity[c.id]) }));
      const row = el('div', { className: 'row' });
      const talk = el('button', { type: 'button', className: 'tog', text: 'Talk', disabled: !up || !c.can_talk });
      talk.setAttribute('aria-pressed', c.talk_selected ? 'true' : 'false');
      talk.addEventListener('click', function () { ensureMic(); choose(c, { talk_selected: c.talk_selected ? 0 : 1 }); });
      const listen = el('button', { type: 'button', className: 'tog', text: 'Listen', disabled: !up || !c.can_listen });
      listen.setAttribute('aria-pressed', c.listen_selected ? 'true' : 'false');
      listen.addEventListener('click', function () { choose(c, { listen_selected: c.listen_selected ? 0 : 1 }); });
      const vol = el('input', { type: 'range', min: 0, max: 100, value: c.volume, disabled: !c.can_listen });
      vol.setAttribute('aria-label', c.name + ' listen volume');
      vol.addEventListener('input', function () { c.volume = Number(vol.value); applyVolumes(); });
      vol.addEventListener('change', function () { choose(c, { volume: Number(vol.value) }); });
      row.appendChild(talk); row.appendChild(listen); row.appendChild(vol);
      if (res) {
        const t = el('span', { className: 'res ' + res.state, text: resultText(res) });
        row.appendChild(t);
      }
      card.appendChild(row);
      list.appendChild(card);
    });
    const targets = talkTargets(st.channels);
    const names = st.channels.filter(function (c) { return targets.indexOf(c.id) !== -1; }).map(function (c) { return c.name; });
    $('icTo').textContent = names.length ? 'Talks to: ' + names.join(', ') : 'Pick Talk on a channel to use the button.';
    const talkBtn = $('icTalk');
    talkBtn.disabled = !up || !targets.length;
    talkBtn.setAttribute('aria-pressed', st.pressed ? 'true' : 'false');
    talkBtn.textContent = talkLabel();
    const latch = $('icLatch');
    latch.disabled = !up || !targets.length;
    latch.setAttribute('aria-pressed', st.latched ? 'true' : 'false');
    $('icMuteAll').setAttribute('aria-pressed', st.muteAll ? 'true' : 'false');
    const states = Object.keys(st.results).map(function (id) { const c = chan(Number(id)); return (c ? c.name + ': ' : '') + resultText(shown(id)); });
    if (states.length) announce(states.join('. '));
  }

  $('icTalk').addEventListener('pointerdown', function (e) { e.preventDefault(); press(false, 'pointer' + e.pointerId); });
  ['pointerup', 'pointercancel', 'pointerleave'].forEach(function (n) {
    $('icTalk').addEventListener(n, function (e) { letGo('pointer' + e.pointerId); });
  });
  $('icTalk').addEventListener('contextmenu', function (e) { e.preventDefault(); });
  $('icTalk').addEventListener('keydown', function (e) { if (e.key === 'Enter' && !e.repeat) { press(false, 'enter'); } });
  $('icTalk').addEventListener('keyup', function (e) { if (e.key === 'Enter') letGo('enter'); });
  $('icLatch').addEventListener('click', function () { if (st.latched) release(); else press(true); });
  $('icMuteAll').addEventListener('click', function () { st.muteAll = !st.muteAll; applyVolumes(); render(); });
  $('icKeep').addEventListener('change', function () { const c = getCred(); if (c) setCred(c); });

  // The space bar on a laptop, while this tab is showing and no field has focus.
  function tabShowing() { return !box.closest('[role=tabpanel]').hidden; }
  doc.addEventListener('keydown', function (e) {
    if (e.code !== 'Space' || e.repeat || !tabShowing() || /^(INPUT|TEXTAREA|SELECT|BUTTON)$/.test((doc.activeElement || {}).tagName)) return;
    e.preventDefault(); press(false, 'space');
  });
  doc.addEventListener('keyup', function (e) { if (e.code === 'Space') letGo('space'); });
  // A key or button let go where this page cannot see it would leave the microphone open.
  root.addEventListener('blur', function () { letGo(); });
  doc.addEventListener('visibilitychange', function () { if (doc.hidden) letGo(); });

  // A headset's play/pause button toggles Latch where the browser lets a page see it.
  if ('mediaSession' in root.navigator) {
    ['play', 'pause'].forEach(function (a) {
      try { root.navigator.mediaSession.setActionHandler(a, function () { if (st.latched) release(); else press(true); }); } catch (e) { /* not offered */ }
    });
  }

  // ---- the audio route: a headset name, and a warning when the microphone is open on the loudspeaker
  async function routeCheck() {
    try {
      const label = st.mic ? st.mic.label : '';
      const chip = $('icHeadset');
      chip.hidden = !isHeadset(label);
      chip.textContent = label;
      const loud = !!st.mic && !isHeadset(label);
      $('icRoute').hidden = !loud;
      $('icRoute').textContent = loud ? "Using the phone's own microphone and speaker. Use a headset to avoid feedback." : '';
    } catch (e) { /* labels are not always readable */ }
  }
  if (root.navigator.mediaDevices.addEventListener) root.navigator.mediaDevices.addEventListener('devicechange', routeCheck);

  // ---- keep the screen on while this tab is showing; the browser releases the lock when it is hidden
  async function wake() {
    if (!('wakeLock' in root.navigator) || doc.hidden || !tabShowing()) return;
    try { st.wake = await root.navigator.wakeLock.request('screen'); } catch (e) { /* low battery or not allowed */ }
  }
  doc.addEventListener('visibilitychange', wake);
  doc.addEventListener('crew:tab', wake);
  if (/iPhone|iPad/.test(root.navigator.userAgent)) $('icIos').hidden = false;

  // ---- receive statistics for the watchdog (#276), every 5 s while connected
  root.setInterval(async function () {
    if (!st.online) return;
    let lost = 0, received = 0, jitter = 0, n = 0;
    for (const slot of st.rooms.values()) {
      if (!slot.room) continue;
      for (const p of slot.room.remoteParticipants.values()) {
        for (const pub of p.audioTrackPublications.values()) {
          if (!pub.track || !pub.track.getReceiverStats) continue;
          const s = await pub.track.getReceiverStats().catch(function () { return null; });
          if (s) { lost += s.packetsLost || 0; received += s.packetsReceived || 0; jitter = Math.max(jitter, Math.round((s.jitter || 0) * 1000)); n++; }
        }
      }
    }
    send({ type: 'stats', packets_lost: lost, packets_received: received, jitter_ms: jitter, rtt_ms: st.rtt, tracks: n });
  }, 5000);

  // ---- my phones (#273): every phone signed in as me, each with a sign-out. Text from the server is set as text.
  async function myPhones() {
    const list = $('icMyList');
    let phones;
    try {
      const res = await fetch('/intercom/api/my-phones', { credentials: 'same-origin' });
      if (!res.ok) return;
      phones = (await res.json()).phones;
    } catch (e) { return; }
    list.textContent = '';
    phones.forEach(function (p) {
      const li = doc.createElement('li');
      li.className = 'lrow tight';
      const label = doc.createElement('span');
      label.textContent = p.name + (p.last_seen ? ' · last seen ' + p.last_seen.slice(0, 10) : '');
      const out = doc.createElement('button');
      out.type = 'button';
      out.textContent = 'Sign out';
      out.addEventListener('click', async function () {
        out.disabled = true;
        try { await fetch('/intercom/api/my-phones/' + p.id, { method: 'DELETE', credentials: 'same-origin' }); } catch (e) { /* listed again below */ }
        myPhones();
      });
      li.appendChild(label);
      li.appendChild(out);
      list.appendChild(li);
    });
    $('icMyEmpty').hidden = !!phones.length;
  }
  $('icMine').addEventListener('toggle', function () { if ($('icMine').open) myPhones(); });

  connect();
  wake();
})(typeof window !== 'undefined' ? window : globalThis);
