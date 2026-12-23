/* The Chat tab of the crew page (#230). The newest messages are loaded when the tab opens, then a one-way event
   stream brings new ones; the stream is closed whenever the tab or the page is hidden, which is also what lets Relay
   send a quiet notification instead. A talkback channel (#716, one with a `lane`) is read-only: its own stream sends
   the recent lines, catches up by itself after a drop, and nothing of it is kept. Everything from the server is put on
   the page as text. */
(function () {
  'use strict';
  const root = document.getElementById('chat');
  if (!root) return;
  const $ = function (id) { return document.getElementById(id); };
  const sel = $('chatChannel'), list = $('chatList'), note = $('chatNote'), box = $('chatText'), push = $('chatPush');
  const KEEP = 200;      // talkback lines on the page
  let me = 0, moderator = false, channels = [], current = 'team', source = null, retry = 0, timer = null;
  let talk = null, talkTimer = null, partial = null, names = {}, deaf = false;

  // A refused read (403) means the session lost its crew access: the page reloads to say so.
  const reading = relayUI.client({ cache: 'no-store', note: note, reload: [401, 403] });
  const writing = relayUI.client({ cache: 'no-store', note: note, reload: [401] });
  function clock(ts) { return new Date(ts * 1000).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }); }
  function atBottom() { return list.scrollHeight - list.scrollTop - list.clientHeight < 60; }
  function picked() { return channels.find(function (c) { return c.id === current; }); }
  function lane() { const c = picked(); return (c && c.lane) || ''; }

  function bubble(cls, whoText, bodyText) {
    const li = document.createElement('li');
    li.className = cls;
    const who = document.createElement('div'); who.className = 'chat-who'; who.textContent = whoText;
    const text = document.createElement('div'); text.className = 'chat-body'; text.textContent = bodyText;
    li.appendChild(who); li.appendChild(text);
    return li;
  }
  function draw(m) {
    const li = bubble('chat-msg' + (m.user_id === me ? ' mine' : ''), m.author + (m.role ? ' · ' + m.role : '') + ' · ' + clock(m.ts), m.body);
    li.dataset.id = m.id;
    if (m.reports) {
      const flag = document.createElement('div'); flag.className = 'chat-who'; flag.textContent = 'Reported by ' + m.reports;
      li.appendChild(flag);
      act(li, 'Keep', 'Keep the reported message from ' + m.author, function () { writing('DELETE', '/crew/api/chat/report/' + m.id); });
    }
    if (m.user_id === me || moderator) {
      act(li, 'Delete', 'Delete message from ' + m.author, function () { writing('DELETE', '/crew/api/chat/message/' + m.id); });
    }
    if (m.user_id !== me) {
      act(li, 'Report', 'Report message from ' + m.author, async function () {
        if (!(await relayUI.confirm('Report this message from ' + m.author + ' to your church\'s moderators?'))) return;
        if (await writing('POST', '/crew/api/chat/report/' + m.id)) note.textContent = 'Reported.';
      });
      if (m.user_id) {
        act(li, 'Block', 'Block ' + m.author, async function () {
          if (!(await relayUI.confirm('Block ' + m.author + '? You will not see what they write in chat.'))) return;
          if (await writing('POST', '/crew/api/chat/block/' + m.id)) { await loadBlocks(); load(); }
        });
      }
    }
    return li;
  }
  function act(li, label, say, run) {
    const b = document.createElement('button'); b.type = 'button'; b.className = 'link sm chat-del'; b.textContent = label;
    b.setAttribute('aria-label', say);
    b.addEventListener('click', run);
    li.appendChild(b);
  }
  async function loadBlocks() {
    const d = await reading('GET', '/crew/api/chat/blocks');
    if (!d) return;
    const box = $('chatBlocked');
    box.textContent = d.blocked.length ? 'Blocked: ' : '';
    d.blocked.forEach(function (p) {
      act(box, 'Unblock ' + p.name, 'Unblock ' + p.name, async function () {
        if (await writing('DELETE', '/crew/api/chat/block/' + p.user_id)) { await loadBlocks(); load(); }
      });
    });
  }
  function add(m) {
    if (m.channel !== current || list.querySelector('[data-id="' + m.id + '"]')) return;
    const stick = atBottom();
    list.appendChild(draw(m));
    if (stick) list.scrollTop = list.scrollHeight;
  }
  async function load() {
    if (lane()) return;
    const d = await reading('GET', '/crew/api/chat/history?channel=' + encodeURIComponent(current));
    if (!d || d.channel !== current) return;
    list.textContent = '';
    d.messages.forEach(function (m) { list.appendChild(draw(m)); });
    list.scrollTop = list.scrollHeight;
    if (!d.messages.length) note.textContent = 'No messages yet.';
  }

  // ---- a talkback channel. Who spoke: the name given, "Speaker 2" for a voice not yet named, else "Talkback".
  function speaker(li) {
    const known = names[li.dataset.speaker];
    const who = li.dataset.name || (known && (known.name || 'Speaker ' + known.number)) || 'Talkback';
    li.firstChild.textContent = who + ' · ' + clock(Number(li.dataset.ts));
  }
  function tag(li, e) {
    li.dataset.speaker = e.speaker == null ? '' : String(e.speaker);
    li.dataset.name = e.name || '';
    speaker(li);
  }
  function heard(id) { return list.querySelector('[data-id="' + Number(id) + '"]'); }
  function unsay() { if (partial) partial.remove(); partial = null; }
  function take(e) {
    const stick = atBottom();
    if (e.type === 'catchup') {
      unsay();
      if (e.reset) list.textContent = '';     // the server restarted: what follows is the whole story
      if (e.lost > 0) {                       // lines that left the server's memory while we were not connected
        const gap = document.createElement('li');
        gap.className = 'chat-msg muted';
        gap.textContent = e.lost === 1 ? '1 line was missed.' : e.lost + ' lines were missed.';
        list.appendChild(gap);
      }
    } else if (e.type === 'line' && !heard(e.id)) {
      unsay();
      const li = bubble('chat-msg', '', e.text);
      li.dataset.id = e.id; li.dataset.ts = e.ts;
      tag(li, e);
      list.appendChild(li);
      // Counted in lines, so a note of missed ones is not pushed out by the lines that follow it.
      while (list.querySelectorAll('[data-ts]').length > KEEP) list.firstChild.remove();
    } else if (e.type === 'delta' && !e.text) {
      unsay();                                // the line was dropped unfinished
    } else if (e.type === 'delta') {
      if (!partial) {
        partial = bubble('chat-msg muted', 'Talkback', '');
        partial.setAttribute('aria-hidden', 'true');   // read out once, when the line is done
        list.appendChild(partial);
      }
      partial.lastChild.textContent = e.text;
    } else if (e.type === 'label') {
      const li = heard(e.id);
      if (li) tag(li, e);
    } else if (e.type === 'state') {
      deaf = !e.listening;
    } else if (e.type === 'speakers') {
      names = {};
      (e.speakers || []).forEach(function (s, i) { names[s.id] = { name: s.name, number: i + 1 }; });
      Array.prototype.forEach.call(list.querySelectorAll('[data-ts]'), function (li) {
        if (e.merged && li.dataset.speaker === String(e.merged.from)) li.dataset.speaker = String(e.merged.into);
        const known = names[li.dataset.speaker];
        if (known) li.dataset.name = known.name || '';
        speaker(li);
      });
    }
    if (stick) list.scrollTop = list.scrollHeight;
  }
  // No talkback text stays on a screen that is no longer listening.
  function hush() {
    clearTimeout(talkTimer);
    if (!talk) return;
    talk.close(); talk = null; partial = null; names = {}; deaf = false; list.textContent = '';
  }
  function listen() {
    hush();
    list.textContent = '';
    talk = relayUI.stream('/crew/api/chat/talkback?lane=' + encodeURIComponent(lane()), {
      message: function (m) { take(JSON.parse(m.data)); note.textContent = deaf ? 'Talkback is not listening.' : ''; },
      error: function (closed) {
        note.textContent = 'Reconnecting…';
        // A dropped connection retries by itself and is caught up. A refused one is closed: the lane may be gone.
        if (!closed) return true;
        hush(); talkTimer = setTimeout(wake, 3000);
        return false;
      },
    });
  }
  // Show the chosen channel: a talkback one has no history to ask for, no box to write in and no notification.
  function view() {
    const ro = !!lane();
    $('chatForm').hidden = ro;
    push.parentElement.hidden = ro;
    note.textContent = '';
    if (ro) { if (!talk) listen(); return; }
    hush();
    load();
  }

  function showChannels() {
    sel.textContent = '';
    channels.forEach(function (c) { const o = document.createElement('option'); o.value = c.id; o.textContent = c.title; sel.appendChild(o); });
    if (!channels.some(function (c) { return c.id === current; })) { hush(); current = 'team'; }
    sel.value = current;
    const c = picked();
    push.checked = !!(c && c.push);
  }
  async function loadChannels() {
    const d = await reading('GET', '/crew/api/chat/channels');
    if (!d) return false;
    me = d.me; moderator = d.moderator; channels = d.channels; showChannels(); return true;
  }

  function open() {
    close();
    if (!window.EventSource) { note.textContent = 'This browser cannot show new messages as they arrive.'; return; }
    source = relayUI.stream('/crew/api/chat/stream', {
      message: function (e) {
        let ev; try { ev = JSON.parse(e.data); } catch (x) { return; }
        if (ev.type === 'ready') { retry = 0; view(); }
        else if (ev.type === 'message') add(ev.message);
        else if (ev.type === 'report') load();
        else if (ev.type === 'delete') { const li = list.querySelector('[data-id="' + ev.id + '"]'); if (li && ev.channel === current) li.remove(); }
      },
      // The stream ended: reconnect with a growing pause, reading the channels first, and reload on 'ready'.
      error: function () {
        close(); retry = Math.min(retry + 1, 6);
        timer = setTimeout(function () { if (active()) { loadChannels().then(open); } }, 1000 * retry);
        return false;
      },
    });
  }
  function close() { clearTimeout(timer); if (source) { source.close(); source = null; } }
  function active() { return relayUI.shown(root); }
  async function wake() {
    if (!active()) { close(); hush(); return; }
    if (await loadChannels()) { loadBlocks(); open(); }
  }

  sel.addEventListener('change', function () { hush(); current = sel.value; list.textContent = ''; showChannels(); view(); });
  push.addEventListener('change', async function () {
    const d = await writing('PUT', '/crew/api/chat/push', { channel: current, on: push.checked });
    if (d) { channels = d.channels; showChannels(); } else { push.checked = !push.checked; }
  });
  $('chatForm').addEventListener('submit', async function (e) {
    e.preventDefault();
    const body = box.value.trim();
    if (!body || lane()) return;
    $('chatSend').disabled = true;
    const d = await writing('POST', '/crew/api/chat/send', { channel: current, body: body });
    $('chatSend').disabled = false;
    if (d) { box.value = ''; add(d.message); }
  });
  box.addEventListener('keydown', function (e) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); $('chatForm').requestSubmit(); }
  });
  document.addEventListener('crew:tab', wake);
  document.addEventListener('visibilitychange', wake);
  wake();                                // the tab may already be showing: its event came before this script
})();
