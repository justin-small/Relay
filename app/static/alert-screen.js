/* A /screen opened with ?alert=<name> (#121): flashes red and white (by level, #215: steady blue for info, amber for
   attention), once a second, over everything while an alert for that name is on, until someone taps, clicks or presses a key here, or the alert ends elsewhere. */
(function () {
  'use strict';

  const name = document.body.dataset.alert;
  if (!name) return;
  const overlay = document.getElementById('alertFlash');
  const fromEl = document.getElementById('alertFrom');
  const toEl = document.getElementById('alertTo');
  const repliesEl = document.getElementById('alertReplies');
  let current = null;   // the alert flashing now: {id, from, to}
  const on = new Map();   // every alert on for this screen, oldest first: id -> {msg, timer}

  const LEVELS = { info: 1, attention: 1, urgent: 1 };
  // Info is steady blue, attention flashes amber, urgent flashes red and white (#215). An alert with none is urgent, a message info.
  function levelOf(msg, fallback) { return LEVELS[msg.level] ? msg.level : fallback; }

  function show(msg) {
    current = msg;
    overlay.dataset.level = levelOf(msg, 'urgent');
    fromEl.textContent = msg.from || 'Someone';
    toEl.textContent = 'needs ' + (msg.to || name) + ' · tap anywhere';
    // Replies (#216): the operator's short list, one tap each. Tapping anywhere else still acknowledges.
    repliesEl.textContent = '';
    (Array.isArray(msg.replies) ? msg.replies : []).forEach(function (text) {
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = String(text);
      b.addEventListener('pointerdown', function (ev) { ev.preventDefault(); ev.stopPropagation(); ack(String(text)); });
      repliesEl.appendChild(b);
    });
    repliesEl.hidden = !repliesEl.childElementCount;
    overlay.hidden = false;
    overlay.focus();
  }

  function hide(id) {
    const held = on.get(id);
    if (held) clearTimeout(held.timer);
    on.delete(id);
    if (current && current.id !== id) return;   // an older alert's end
    current = null;
    const next = Array.from(on.values()).pop();   // the newest still on comes back
    if (next) show(next.msg);
    else overlay.hidden = true;
  }

  function raise(msg) {
    const held = on.get(msg.id);
    if (held) clearTimeout(held.timer);
    on.delete(msg.id);
    // The timer is a backstop if Relay's end never arrives.
    on.set(msg.id, { msg: msg, timer: setTimeout(function () { hide(msg.id); }, ((msg.ends_in_s || 120) + 5) * 1000) });
    show(msg);
  }

  // What is on, sent first on every connection: anything else ended while this screen was not listening.
  function sync(msg) {
    const alerts = msg.alerts || [];
    const messages = msg.messages || [];
    Array.from(on.keys()).forEach(function (id) { if (alerts.indexOf(id) === -1) hide(id); });
    Object.keys(live).forEach(function (id) { if (messages.indexOf(id) === -1) dropMessage(id); });
  }

  function ack(reply) {
    if (!current) return;
    const id = current.id;
    hide(id);   // at once: the tap was the point; the stream's alert_end follows
    fetch('/api/alerts/ack', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(reply ? { id: id, screen: name, reply: reply } : { id: id, screen: name }),
    }).catch(function () { /* it ends at the auto-stop anyway */ });
  }

  overlay.addEventListener('pointerdown', function (ev) { ev.preventDefault(); ack(); });
  document.addEventListener('keydown', function () { if (current) ack(); });

  let es = null;
  function connect() {
    if (es) es.close();
    es = new EventSource('/api/alerts/screen?name=' + encodeURIComponent(name));
    es.onmessage = function (ev) {
      let msg;
      try { msg = JSON.parse(ev.data); } catch (e) { return; }
      if (msg.type === 'alert') raise(msg);
      else if (msg.type === 'screen_sync') sync(msg);
      else if (msg.type === 'alert_end') hide(msg.id);
      else if (msg.type === 'message') showMessage(msg);
      else if (msg.type === 'message_end') dropMessage(msg.id);
    };
    // EventSource reconnects by itself; the stream opens with what is still on. A refusal (too many browsers) ends it for
    // good, so ask again later.
    es.onerror = function () { if (es.readyState === 2) setTimeout(connect, 10000); };
  }
  /* Stage messages (#214): words over the captions, no flash, nothing to tap. They end on their own timer, or when
     Relay says so. */
  const banner = document.getElementById('stageBanner');
  const card = document.getElementById('stageMessage');
  const cardFrom = document.getElementById('stageFrom');
  const cardText = document.getElementById('stageText');
  const live = {};   // id -> {banner, text, from, level, timer}

  function paintMessages() {
    let b = null;
    let m = null;
    Object.keys(live).forEach(function (id) {
      if (live[id].banner) b = live[id]; else m = live[id];
    });
    banner.hidden = !b;
    if (b) { banner.textContent = b.text; banner.dataset.level = b.level; }
    card.hidden = !m;
    if (m) {
      card.dataset.level = m.level;
      cardFrom.textContent = m.from ? 'From ' + m.from : '';
      cardText.textContent = m.text;
    }
  }

  function dropMessage(id) {
    if (!live[id]) return;
    clearTimeout(live[id].timer);
    delete live[id];
    paintMessages();
  }

  function showMessage(msg) {
    dropMessage(msg.id);
    live[msg.id] = {
      banner: !!msg.banner, text: String(msg.text || ''), from: String(msg.from || ''), level: levelOf(msg, 'info'),
      // The timer is a backstop if Relay's end never arrives.
      timer: setTimeout(function () { dropMessage(msg.id); }, ((msg.ends_in_s || 10) + 5) * 1000),
    };
    paintMessages();
  }

  connect();
})();
