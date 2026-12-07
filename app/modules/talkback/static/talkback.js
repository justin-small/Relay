/* The Talkback admin page (#93, lanes in #842): each lane has its own audio input, backend and language, its own session, meter, state and transcript.
   Loaded by admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-talkback')) return;
  const $ = R.$;
  const can = relayUI.can;
  const el = relayUI.el;
  const send = relayUI.api;
  const BASE = '/api/admin/talkback';
  function showError(text) { $('tbErr').textContent = text || ''; $('tbErr').hidden = !text; }

  function minutes(s) { return (s / 60).toFixed(1) + ' min'; }
  function billed(b) { return minutes(b.audio_s) + (b.cost_usd == null ? '' : ' ($' + b.cost_usd.toFixed(2) + ')'); }
  function clock(s) {
    s = Math.max(0, Math.floor(s));
    const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, r = s % 60;
    const two = function (n) { return (n < 10 ? '0' : '') + n; };
    return (h ? h + ':' + two(m) : m) + ':' + two(r);
  }
  function fill(select, rows, value) {
    select.replaceChildren.apply(select, rows.map(function (r) { return el('option', { value: r[0], text: r[1] }); }));
    select.value = value;
  }
  // whole minutes from 0 to 240; anything else keeps what was there
  function minutesOf(input, was) {
    const n = Number(input.value);
    const ok = input.value !== '' && Number.isInteger(n) && n >= 0 && n <= 240;
    if (!ok) input.value = was;
    return ok ? n : was;
  }
  function at(s) { return new Date(s * 1000).toLocaleString([], { weekday: 'short', hour: 'numeric', minute: '2-digit' }); }
  // what the card says of the schedule: when it listens next, why a start was refused
  function schedule(sc, draftLane) {
    if (!draftLane || !draftLane.follow) return '';
    if (!sc || !sc.follow) return 'Save to start and stop this lane with the schedule.';
    if (sc.missing) return 'There is no schedule to follow. Pick the schedules that start the captions under Schedules.';
    const what = function (names) { return names && names.length ? ' for ' + names.join(', ') : ''; };
    if (sc.refused) return 'It could not start with the schedule: ' + sc.refused + ' It tries again every few seconds while the service lasts.';
    if (sc.active) return 'A service is on' + what(sc.services) + '. ' + (sc.owned ? 'The schedule stops this lane at ' + at(sc.until) + '.' : 'This lane is yours to stop: you started it.');
    if (sc.next_start) return 'Next start: ' + at(sc.next_start) + what(sc.next_services) + '.';
    return 'No service is coming up in the next 12 hours.';
  }
  function pct(db) { return Math.max(0, Math.min(100, (db + 60) / 60 * 100)); }

  let state = null;     // the last answer from the server
  let draft = [];       // the lanes as the page shows them: what the server has, until the operator changes something
  let editing = false;  // the operator has changed a field that is not saved yet
  let skew = 0;         // the server's clock less ours, so a running time is the server's
  const cards = {};     // lane id -> the elements of its card that the live state updates

  function fromServer(s) { return s.talk_lanes.map(function (l) { return Object.assign({}, l.settings); }); }
  function laneOf(id) { return state && state.talk_lanes.filter(function (l) { return l.id === id; })[0]; }

  // ---- one lane's card: the settings are drawn once and kept while the operator edits; the live parts are updated in place
  function card(d) {
    const c = { id: d.id };
    const name = el('input', { type: 'text', maxLength: 40, value: d.name });
    name.onchange = function () { d.name = name.value.trim() || d.name; edit(); };
    const bus = el('select'); const backend = el('select'); const language = el('select');
    bus.onchange = function () { d.lane = +bus.value; edit(); };
    backend.onchange = function () { d.backend = backend.value; edit(); };
    language.onchange = function () { d.source_language = language.value; edit(); };
    c.bus = bus; c.backend = backend; c.language = language; c.name = name;
    const tell = function (what) { return function () { act(d.id, what); }; };
    c.start = el('button', { type: 'button', text: 'Start' }); c.start.onclick = tell('start');
    c.stop = el('button', { type: 'button', text: 'Stop' }); c.stop.onclick = tell('stop');
    c.restart = el('button', { type: 'button', text: 'Restart' }); c.restart.onclick = tell('restart');
    c.remove = el('button', { type: 'button', text: 'Remove' });
    c.remove.onclick = async function () {
      if (!(await relayUI.confirm('Remove the lane "' + d.name + '"? It stops listening, and its text is no longer kept.', { danger: true }))) return;
      draft = draft.filter(function (x) { return x.id !== d.id; }); edit(); drawLanes();
    };
    c.shared = el('input', { type: 'checkbox' });
    c.shared.onchange = function () { d.shared_ok = c.shared.checked; edit(); };
    c.sharedRow = el('label', { text: ' May share its audio bus lane with another talkback lane' });
    c.sharedRow.prepend(c.shared);
    // starts and stops with the schedule (#841)
    c.follow = el('input', { type: 'checkbox' });
    c.follow.onchange = function () { d.follow = c.follow.checked; edit(); };
    c.followRow = el('label', { text: ' Start and stop with the schedule' });
    c.followRow.prepend(c.follow);
    c.lead = el('input', { type: 'number', min: 0, max: 240, step: 1 });
    c.lead.onchange = function () { d.lead_min = minutesOf(c.lead, d.lead_min); edit(); };
    c.after = el('input', { type: 'number', min: 0, max: 240, step: 1 });
    c.after.onchange = function () { d.stop_min = minutesOf(c.after, d.stop_min); edit(); };
    c.also = el('input', { type: 'checkbox' });
    c.also.onchange = function () { d.also_stop = c.also.checked; edit(); };
    c.alsoRow = el('label', { text: ' Also stop it at the end of a service if I started it by hand before' });
    c.alsoRow.prepend(c.also);
    c.sched = el('div', 'note');
    c.sched.setAttribute('role', 'status');
    c.pill = el('span', 'spill'); c.pillText = el('span'); c.dot = el('i', 'dot'); c.pill.appendChild(c.dot); c.pill.appendChild(c.pillText);
    c.time = el('span', 'muted');
    c.meterBar = el('i'); c.meter = el('div', 'meter'); c.meter.appendChild(c.meterBar);
    c.meter.setAttribute('role', 'meter');
    c.meter.setAttribute('aria-valuemin', '-60');
    c.meter.setAttribute('aria-valuemax', '0');
    c.status = el('div', 'note'); c.status.setAttribute('role', 'status'); c.partial = el('div', 'note'); c.cost = el('div', 'note');
    c.lines = el('ul');

    const row = el('div', 'row');
    [['Name', name, 'name'], ['Audio bus lane', bus, 'bus'], ['Transcription backend', backend, 'backend'], ['Language spoken', language, 'language']].forEach(function (f) {
      const field = el('div', 'field');
      f[1].id = 'tb-' + d.id + '-' + f[2];
      field.appendChild(el('label', { text: f[0], htmlFor: f[1].id }));
      field.appendChild(f[1]);
      row.appendChild(field);
    });
    const when = el('div', 'row');
    [['Start this many minutes before a service', c.lead, 'lead'], ['Stop this many minutes after it ends', c.after, 'after']].forEach(function (f) {
      const field = el('div', 'field');
      f[1].id = 'tb-' + d.id + '-' + f[2];
      field.appendChild(el('label', { text: f[0], htmlFor: f[1].id }));
      field.appendChild(f[1]);
      when.appendChild(field);
    });
    c.when = when;
    const head = el('div', 'ctl'); head.appendChild(el('h4', { text: d.name })); head.appendChild(c.pill); head.appendChild(c.time);
    c.title = head.firstChild;
    const buttons = el('div', 'ctl');
    [c.start, c.stop, c.restart, c.remove].forEach(function (b) { buttons.appendChild(b); });
    c.root = el('div', 'lrow stack');
    c.root.setAttribute('role', 'group');
    [head, c.meter, row, c.sharedRow, c.followRow, c.when, c.alsoRow, c.sched, buttons, c.status, c.partial, c.cost, c.lines].forEach(function (x) { c.root.appendChild(x); });
    return c;
  }

  function drawLanes() {
    const host = $('tbLanes');
    host.replaceChildren();
    Object.keys(cards).forEach(function (k) { delete cards[k]; });
    draft.forEach(function (d) { const c = card(d); cards[d.id] = c; host.appendChild(c.root); });
    fields();
    if (state) live(state);
  }

  // the options of each select and the values the operator has chosen
  function fields() {
    if (!state) return;
    draft.forEach(function (d) {
      const c = cards[d.id];
      const buses = state.lanes.map(function (l) { return [String(l.lane), 'Lane ' + l.lane + (l.name ? ': ' + l.name : '')]; });
      if (d.lane && !state.lanes.some(function (l) { return l.lane === d.lane; })) buses.push([String(d.lane), 'Lane ' + d.lane]);
      fill(c.bus, [['0', 'Choose a lane']].concat(buses), String(d.lane));
      fill(c.backend, [['', 'Same as the captions']].concat(state.backends.map(function (b) {
        return [b.id, b.label + (b.available ? '' : ' (no key set)')];
      })), d.backend);
      fill(c.language, [['', 'Same as the captions']].concat(state.languages.map(function (l) { return [l.id, l.label]; })), d.source_language);
      c.shared.checked = !!d.shared_ok;
      c.follow.checked = !!d.follow;
      c.lead.value = d.lead_min;
      c.after.value = d.stop_min;
      c.also.checked = !!d.also_stop;
      c.name.value = d.name;
      ['bus', 'backend', 'language', 'name', 'shared', 'remove', 'follow', 'lead', 'after', 'also'].forEach(function (k) { c[k].disabled = !can('talkback.manage'); });
    });
  }

  function edit() { editing = true; live(state); }

  // ---- what changes while it runs: state, running time, meter, text
  function live(s) {
    if (!s) return;
    const n = s.talk_lanes.filter(function (l) { return l.status.running; }).length;
    const failed = s.talk_lanes.some(function (l) { return l.status.error; });
    $('tbSum').textContent = failed ? 'problem' : (n ? 'listening on ' + n + ' of ' + s.talk_lanes.length : 'stopped');
    const keyed = s.backends.some(function (b) { return b.available; });
    $('tbKey').textContent = keyed ? 'Transcription key: set.' : 'Transcription key: not set. Add it under Credentials, then pick a backend for each lane.';
    $('tbBusNote').textContent = s.bus_running ? '' : 'The audio bus is off. Switch it on and patch the talkback mics to lanes.';
    const unpatched = !draft.some(function (d) { return d.lane; });
    $('tbEmpty').textContent = !draft.length ? 'No talkback lane yet. Choose Add a lane, pick the audio bus lane its mic is patched to, then Save.'
      : (unpatched ? 'No lane has an audio bus lane yet. Pick one for each lane, then Save.'
      : (!s.bus_running ? 'Talkback cannot listen until the audio bus is on. Switch it on under Audio.'
      : (!keyed ? 'Talkback cannot start until a transcription key is set. Add it under Credentials.' : '')));
    $('tbEmpty').hidden = !$('tbEmpty').textContent;
    $('tbBilled').textContent = 'Talkback has streamed ' + billed(s.totals) + ' on ' + s.totals.lanes + (s.totals.lanes === 1 ? ' lane' : ' lanes')
      + '. The caption feed has streamed ' + billed(s.talk_lanes[0].status.main_billed) + '.';
    const lim = s.limits;
    $('tbLimits').textContent = 'Up to ' + lim.max_sessions + ' lanes may listen at once (' + lim.running + ' now). Each lane that listens is billed for the audio it hears'
      + (lim.cost_per_hour == null ? '.' : ', about $' + lim.cost_per_hour.toFixed(2) + ' an hour of speech on the captions\' backend.');
    s.talk_lanes.forEach(function (l) {
      const c = cards[l.id];
      if (!c) return;
      const st = l.status, audio = st.audio || {};
      const lname = (draft.filter(function (d) { return d.id === l.id; })[0] || l.settings).name;
      c.title.textContent = lname;
      c.root.setAttribute('aria-label', 'Talkback lane ' + lname);
      [['start', 'Start'], ['stop', 'Stop'], ['restart', 'Restart'], ['remove', 'Remove']].forEach(function (b) { c[b[0]].setAttribute('aria-label', b[1] + ' ' + lname); });
      const level = st.running && typeof audio.rms_dbfs === 'number' ? Math.max(-60, Math.min(0, audio.rms_dbfs)) : -60;
      c.meter.setAttribute('aria-label', 'Input level of ' + lname);
      c.meter.setAttribute('aria-valuenow', String(Math.round(level)));
      c.meter.setAttribute('aria-valuetext', st.running ? Math.round(level) + ' dBFS' : 'not listening');
      const bad = !!st.error || (st.session && st.session.state === 'error');
      c.pillText.textContent = bad ? 'problem' : (st.running ? 'listening' : 'stopped');
      c.pill.className = 'spill' + (bad ? ' err' : (st.running ? ' on' : ' idle'));
      c.dot.className = 'dot' + (bad ? ' err' : (st.running ? ' ok' : ''));
      c.time.textContent = st.running && st.started_at ? clock(Date.now() / 1000 + skew - st.started_at) : '';
      c.time.dataset.since = st.running && st.started_at ? st.started_at : '';
      c.meterBar.style.width = st.running ? pct(typeof audio.rms_dbfs === 'number' ? audio.rms_dbfs : -60) + '%' : '0%';
      c.status.textContent = st.error || (st.running
        ? 'Listening on lane ' + st.lane + ' through ' + (st.backend ? st.backend.label : '') + '.'
          + (st.backend && st.backend.warning ? ' ' + st.backend.warning : '')
        : 'Stopped.');
      c.cost.textContent = 'Streamed ' + billed(st.billed) + '.';
      const mine = draft.filter(function (x) { return x.id === l.id; })[0];
      c.sched.textContent = schedule(l.schedule, mine);
      c.sched.hidden = !c.sched.textContent;
      c.when.hidden = c.alsoRow.hidden = !(mine && mine.follow);
      c.partial.textContent = st.partial || '';
      c.lines.replaceChildren.apply(c.lines, l.lines.slice().reverse().map(function (x) {
        return el('li', { text: new Date(x.ts * 1000).toLocaleTimeString() + '  ' + x.text });
      }));
      const control = can('talkback.control');
      c.start.disabled = !control || st.running; c.stop.disabled = !control || !st.running; c.restart.disabled = !control || !st.running;
      const shared = draft.some(function (d) { return d.id !== l.id && d.lane && d.lane === (draft.filter(function (x) { return x.id === l.id; })[0] || {}).lane; });
      c.sharedRow.hidden = !shared;
    });
    const full = draft.length >= lim.max_lanes;
    $('tbAdd').disabled = !can('talkback.manage') || full;
    $('tbSave').disabled = !can('talkback.manage') || !editing;
    $('tbStartAll').disabled = !can('talkback.control') || !n && !draft.length;
    $('tbStopAll').disabled = !can('talkback.control') || !n;
  }

  function take(s) {
    state = s;
    skew = s.now - Date.now() / 1000;
    const ids = s.talk_lanes.map(function (l) { return l.id; }).join();
    if (!editing) {
      const had = draft.map(function (d) { return d.id; }).join();
      draft = fromServer(s);
      if (had !== ids || Object.keys(cards).length !== draft.length) { drawLanes(); return; }
      fields();
    }
    live(s);
  }

  let last = '';
  async function refresh() {
    try {
      const s = await send('GET', BASE);
      const sig = JSON.stringify(s);
      if (sig !== last) { last = sig; take(s); }
    } catch (e) { /* the page keeps what it shows */ }
  }
  function got(s) { last = JSON.stringify(s); take(s); }

  async function act(id, what) {
    showError('');
    try { got(await send('POST', BASE + '/lanes/' + encodeURIComponent(id) + '/' + what)); } catch (e) { showError(e.message); }
  }
  ['start', 'stop'].forEach(function (what) {
    $('tb' + what[0].toUpperCase() + what.slice(1) + 'All').onclick = async function () {
      showError('');
      try { got(await send('POST', BASE + '/' + what)); } catch (e) { showError(e.message); }
    };
  });

  $('tbAdd').onclick = async function () {
    const lim = state.limits;
    const cost = lim.cost_per_hour == null ? 'Its price is not known yet.' : 'It costs about $' + lim.cost_per_hour.toFixed(2) + ' an hour of speech on the captions\' backend; silence is free.';
    if (!(await relayUI.confirm('Add a talkback lane? Up to ' + lim.max_sessions + ' lanes may listen at once, and ' + lim.running + ' ' + (lim.running === 1 ? 'is' : 'are') + ' now. ' + cost))) return;
    const taken = draft.map(function (d) { return d.id; });
    let n = draft.length + 1;
    while (taken.indexOf('lane-' + n) >= 0) n += 1;
    draft.push({ id: 'lane-' + n, name: 'Lane ' + (draft.length + 1), lane: 0, backend: '', source_language: '', shared_ok: false, follow: false, lead_min: 15, stop_min: 0, also_stop: false });
    editing = true;
    drawLanes();
  };

  async function save() {
    showError('');
    try {
      got(await send('PUT', BASE + '/settings', { lanes: draft }));
      editing = false;
      take(state);
    } catch (e) {
      if (e.data && e.data.key === 'lane_shared') {
        const names = e.data.shared.map(function (x) {
          return 'lane ' + x.lane + ' (' + x.ids.map(function (id) { return (draft.filter(function (d) { return d.id === id; })[0] || { name: id }).name; }).join(' and ') + ')';
        }).join(', ');
        if (await relayUI.confirm('Two talkback lanes would listen to the same audio bus lane: ' + names + '. They hear the same sound and each is billed for it. Let them share it?')) {
          e.data.shared.forEach(function (x) { x.ids.forEach(function (id) { draft.forEach(function (d) { if (d.id === id) d.shared_ok = true; }); }); });
          fields();
          return save();
        }
        return;
      }
      showError(e.message);
    }
  }
  $('tbSave').onclick = save;

  refresh();
  setInterval(function () { if (!document.hidden && !document.getElementById('page-talkback').hidden) refresh(); }, 1000);
  setInterval(function () {
    Object.keys(cards).forEach(function (id) {
      const t = cards[id].time;
      if (t.dataset.since) t.textContent = clock(Date.now() / 1000 + skew - +t.dataset.since);
    });
  }, 1000);
})();
