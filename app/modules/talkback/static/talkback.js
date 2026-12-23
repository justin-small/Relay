/* The Talkback admin page (#93, lanes in #842): each lane has its own audio input, backend and language, its own session, meter, state and transcript.
   Loaded by admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R) return;
  // Loaded only while Talkback is on: a panel's drawer then offers "This panel may talk" (#827). Its lanes are offered
  // to panels only once one may, so the checkbox cannot wait for them.
  R.panelHooks.talkOn = function () { return true; };
  if (!document.getElementById('page-talkback')) return;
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
  // one lane's meter; db is null while it is not listening
  function meter(c, db) {
    const level = db == null ? -60 : Math.max(-60, Math.min(0, db));
    c.meterBar.style.width = db == null ? '0%' : pct(level) + '%';
    c.meter.setAttribute('aria-valuenow', String(Math.round(level)));
    c.meter.setAttribute('aria-valuetext', db == null ? 'not listening' : Math.round(level) + ' dBFS');
  }

  // the text with the words a keyword alert matched marked; the server counts characters, not UTF-16 units
  function marked(text, marks) {
    const chars = Array.from(text);
    const out = [];
    let at = 0;
    (marks || []).forEach(function (m) {
      out.push(chars.slice(at, m[0]).join(''), el('mark', { text: chars.slice(m[0], m[1]).join('') }));
      at = m[1];
    });
    out.push(chars.slice(at).join(''));
    return out;
  }

  let state = null;     // the last answer from the server
  let draft = [];       // the lanes as the page shows them: what the server has, until the operator changes something
  let editing = false;  // the operator has changed a field that is not saved yet
  let skew = 0;         // the server's clock less ours, so a running time is the server's
  const cards = {};     // lane id -> the elements of its card that the live state updates
  const renaming = {};  // saved name -> what is typed as its new one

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
    // who is speaking (#96): one row for each voice the backend has told apart, made once and updated in place so typing in one is not lost
    c.who = el('div'); c.whoNote = el('div', 'note'); c.rows = {};
    c.whoHead = el('h5', { text: 'Speakers' });
    c.last = el('button', { type: 'button', text: 'Name them as last time' });
    c.last.onclick = function () { speakerAct(d.id, 'POST', '/lanes/' + encodeURIComponent(d.id) + '/apply-last-names'); };
    c.whoBox = el('div', 'stack');
    [c.whoHead, c.whoNote, c.who, c.last].forEach(function (x) { c.whoBox.appendChild(x); });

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
    // who may read this lane (#843): members and the guest PIN are saved at once, apart from the lane's other settings
    c.members = el('div', 'ctl'); c.boxes = {};
    c.memberNote = el('div', 'note');
    c.pin = el('input', { type: 'password', inputMode: 'numeric', autocomplete: 'new-password', maxLength: 12, id: 'tb-' + d.id + '-pin' });
    c.pinState = el('div', 'note');
    c.pinState.setAttribute('role', 'status');
    c.pinSave = el('button', { type: 'button', text: 'Set PIN' });
    c.pinSave.onclick = function () { if (c.pin.value) setPin(d.id, c.pin.value, function () { c.pin.value = ''; }); };
    c.pinClear = el('button', { type: 'button', text: 'Take the PIN away' });
    c.pinClear.onclick = function () { setPin(d.id, ''); };
    const pinRow = el('div', 'ctl');
    [el('label', { text: 'Guest PIN (6 to 12 digits)', htmlFor: c.pin.id }), c.pin, c.pinSave, c.pinClear].forEach(function (x) { pinRow.appendChild(x); });
    c.readers = el('div', 'stack');
    [c.memberNote, c.members, pinRow, c.pinState].forEach(function (x) { c.readers.appendChild(x); });

    c.root = el('div', 'lrow stack');
    c.root.setAttribute('role', 'group');
    [head, c.meter, row, c.sharedRow, c.followRow, c.when, c.alsoRow, c.sched, buttons, c.status, c.partial, c.cost, c.readers, c.whoBox, c.lines].forEach(function (x) { c.root.appendChild(x); });
    relayUI.buildingTag(c.root, 'talkback', 'lanes', d.id);
    relayUI.buildingPicker(c.root, { module: 'talkback', list: 'lanes', id: d.id });
    return c;
  }

  // ---- members and guest PINs (#843)
  let people = null;    // the accounts that can be put on a lane
  async function loadPeople() {
    if (!can('talkback.manage')) return;
    try { people = (await send('GET', BASE + '/people')).people; if (state) live(state); } catch (e) { /* tried again next time the page is shown */ }
  }
  async function setPin(id, pin, then) {
    showError('');
    try { await send('PUT', BASE + (id ? '/lanes/' + encodeURIComponent(id) : '') + '/pin', { pin: pin }); if (then) then(); } catch (e) { showError(e.message); }
    await refresh();
  }
  async function setMember(laneId, person, on) {
    showError('');
    // one account at a time: a list made from the last refresh would undo a tick that has not come back yet
    try { await send('PUT', BASE + '/lanes/' + encodeURIComponent(laneId) + '/members/' + person, { on: on }); } catch (e) { showError(e.message); }
    last = '';
    await refresh();
  }
  function readers(c, lane) {
    const manage = can('talkback.manage');
    c.readers.hidden = !manage;
    if (!manage) return;
    const list = people || [];
    const sig = JSON.stringify(list);
    if (c.members.dataset.sig !== sig) {
      c.members.dataset.sig = sig;
      c.members.replaceChildren();
      c.boxes = {};
      list.forEach(function (p) {
        const box = el('input', { type: 'checkbox' });
        box.onchange = function () { setMember(lane.id, p.id, box.checked); };
        const label = el('label', { text: ' ' + p.name });
        label.prepend(box);
        c.members.appendChild(label);
        c.boxes[p.id] = box;
      });
    }
    Object.keys(c.boxes).forEach(function (id) { c.boxes[id].checked = (lane.members || []).indexOf(+id) >= 0; });
    c.memberNote.textContent = people && !people.length ? 'No account can be added yet. Add people under Users.' : 'Members, who read this lane on the crew page:';
    c.members.setAttribute('role', 'group');
    c.members.setAttribute('aria-label', 'Members of ' + lane.name);
    c.pinState.textContent = lane.pin_set ? 'Guests can read this lane with its PIN. The PIN is stored scrambled and cannot be shown.' : 'No guest PIN: only members can read this lane.';
    c.pinClear.disabled = !lane.pin_set;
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
      // a field in use is left alone: refilling it would drop what is being typed or picked
      if (c.root.contains(document.activeElement) && /^(INPUT|SELECT)$/.test(document.activeElement.tagName)) return;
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

  // ---- speakers and the saved names (#96)
  const pct100 = function (x) { return Math.round(x * 100) + '%'; };
  function rosterOf(name) {
    return ((state && state.roster.people) || []).filter(function (p) { return p.name.toLowerCase() === String(name || '').toLowerCase(); })[0];
  }
  async function speakerAct(laneId, method, path, body, then) {
    showError('');
    try { await send(method, BASE + path, body); if (then) then(); await refresh(true); } catch (e) { showError(e.message); await refresh(true); }
  }
  function speakerRow(c, lane, sp) {
    const id = lane.id + '/' + sp.id;
    const r = { id: sp.id };
    r.label = el('span', 'muted');
    r.name = el('input', { type: 'text', maxLength: 40, id: 'tb-' + lane.id + '-sp-' + sp.id, placeholder: 'Name' });
    r.name.setAttribute('list', 'tbNames');
    r.nameLabel = el('label', { htmlFor: r.name.id });
    // a typed name is kept in the box until it is saved, by the button or Enter
    r.save = el('button', { type: 'button', text: 'Save name' });
    r.save.onclick = function () {
      speakerAct(lane.id, 'PUT', '/lanes/' + encodeURIComponent(lane.id) + '/speakers/' + encodeURIComponent(sp.id), { name: r.name.value },
        function () { r.dirty = false; r.save.disabled = true; r.save.textContent = 'Saved'; last = ''; });
    };
    r.name.oninput = function () { r.dirty = true; r.save.disabled = false; r.save.textContent = 'Save name'; };
    r.name.onkeydown = function (e) { if (e.key === 'Enter' && r.dirty) r.save.onclick(); };
    r.merge = el('select');
    r.merge.onchange = async function () {
      const into = r.merge.value;
      r.merge.value = '';
      if (!into) return;
      const other = laneOf(lane.id).speakers.filter(function (x) { return x.id === into; })[0] || { id: into };
      if (!(await relayUI.confirm('Merge ' + (r.shown || sp.id) + ' into ' + (other.name || into) + '? They are one person. This cannot be undone.', { danger: true }))) return;
      speakerAct(lane.id, 'POST', '/lanes/' + encodeURIComponent(lane.id) + '/speakers/' + encodeURIComponent(sp.id) + '/merge', { into: into });
    };
    r.suggest = el('span', 'note'); r.yes = el('button', { type: 'button', text: 'Yes, that is them' }); r.no = el('button', { type: 'button', text: 'No' });
    const answer = function (accept) { return function () { speakerAct(lane.id, 'POST', '/lanes/' + encodeURIComponent(lane.id) + '/speakers/' + encodeURIComponent(sp.id) + '/suggestion', { accept: accept }); }; };
    r.yes.onclick = answer(true); r.no.onclick = answer(false);
    r.root = el('div', 'ctl');
    r.root.setAttribute('role', 'group');
    [r.label, r.nameLabel, r.name, r.save, r.merge, r.suggest, r.yes, r.no].forEach(function (x) { r.root.appendChild(x); });
    return r;
  }
  // the Speakers block of one lane card
  function speakers(c, lane) {
    const list = lane.speakers || [];
    const control = can('talkback.control');
    Object.keys(c.rows).forEach(function (k) {
      if (!list.some(function (s) { return s.id === k; })) { c.rows[k].root.remove(); delete c.rows[k]; }
    });
    c.whoBox.hidden = !list.length && !lane.has_last;
    c.whoNote.textContent = list.length
      ? 'New voices appear as Speaker 1, 2, 3. Name one to save it; the name is kept for every lane and for the next session.'
      : (lane.status.running ? 'Nobody has spoken yet, or the transcription backend does not tell voices apart.' : '');
    list.forEach(function (sp, i) {
      let r = c.rows[sp.id];
      if (!r) { r = c.rows[sp.id] = speakerRow(c, lane, sp); c.who.appendChild(r.root); }
      r.shown = sp.name || 'Speaker ' + (i + 1);
      const person = sp.name ? rosterOf(sp.name) : null;
      r.label.textContent = 'Speaker ' + (i + 1) + (person && person.print ? ' (voice saved)' : '');
      r.nameLabel.textContent = 'Name of speaker ' + (i + 1);
      if (!r.dirty) r.name.value = sp.name || '';
      r.name.disabled = !control;
      r.save.disabled = !control || !r.dirty;
      r.save.setAttribute('aria-label', 'Save the name of speaker ' + (i + 1));
      const others = list.filter(function (x) { return x.id !== sp.id; });
      r.merge.replaceChildren.apply(r.merge, [el('option', { value: '', text: 'Same person as…' })].concat(others.map(function (x) {
        return el('option', { value: x.id, text: x.name || 'Speaker ' + (list.indexOf(x) + 1) });
      })));
      r.merge.setAttribute('aria-label', 'Merge ' + r.shown + ' into another speaker');
      r.merge.disabled = !control || !others.length;
      const sug = (lane.suggestions || []).filter(function (x) { return x.speaker === sp.id; })[0];
      r.suggest.textContent = sug ? 'Sounds like ' + sug.name + ' (' + pct100(sug.score) + ' alike).' : '';
      r.suggest.hidden = r.yes.hidden = r.no.hidden = !sug;
      if (sug) {
        r.yes.setAttribute('aria-label', 'Yes, ' + r.shown + ' is ' + sug.name);
        r.no.setAttribute('aria-label', 'No, ' + r.shown + ' is not ' + sug.name);
      }
      r.yes.disabled = r.no.disabled = !control;
    });
    c.last.hidden = !lane.has_last;
    c.last.disabled = !control || !list.length;
  }
  // the saved names, shared by every lane, and the voice matching switch
  function roster(s) {
    const ro = s.roster, control = can('talkback.control');
    const names = $('tbNames');
    if (names.dataset.sig !== JSON.stringify(ro.people)) {
      names.dataset.sig = JSON.stringify(ro.people);
      names.replaceChildren.apply(names, ro.people.map(function (p) { return el('option', { value: p.name }); }));
    }
    $('tbRosterProblem').textContent = ro.problem || '';
    $('tbRosterProblem').hidden = $('tbRosterDismiss').hidden = !ro.problem;
    $('tbRosterDismiss').disabled = !control;
    $('tbRosterEmpty').hidden = !!ro.people.length;
    $('tbRosterEmpty').textContent = 'Nobody is saved yet. Name a speaker above and they are saved here.';
    const list = $('tbRoster');
    // Left alone while someone is typing in it.
    if (!list.contains(document.activeElement)) list.replaceChildren.apply(list, ro.people.map(function (p) {
      const li = el('li');
      const forget = el('button', { type: 'button', text: 'Forget' });
      forget.setAttribute('aria-label', 'Forget ' + p.name);
      forget.disabled = !control;
      forget.onclick = async function () {
        if (!(await relayUI.confirm('Forget ' + p.name + '? Their name' + (p.print ? ' and their voice print' : '') + ' are deleted from this computer. This cannot be undone.', { danger: true }))) return;
        speakerAct('', 'DELETE', '/roster/' + encodeURIComponent(p.name));
      };
      const to = el('input', { type: 'text', maxLength: 40, placeholder: 'New name' });
      to.setAttribute('aria-label', 'New name for ' + p.name);
      to.disabled = !control;
      to.value = renaming[p.name] || '';
      to.oninput = function () { renaming[p.name] = to.value; };
      const rename = el('button', { type: 'button', text: 'Rename' });
      rename.setAttribute('aria-label', 'Rename ' + p.name + ' on every lane');
      rename.disabled = !control;
      rename.onclick = function () {
        if (to.value.trim()) speakerAct('', 'PUT', '/roster/' + encodeURIComponent(p.name), { name: to.value }, function () { delete renaming[p.name]; });
      };
      li.appendChild(el('span', { text: p.name + (p.print ? ' (voice print stored)' : ' (name only)') + ' ' }));
      li.appendChild(to);
      li.appendChild(rename);
      li.appendChild(forget);
      return li;
    }));
    $('tbForgetAll').disabled = !control || !ro.people.length;
    const fp = ro.fingerprint;
    $('tbFingerprint').checked = fp.enabled;
    $('tbFingerprint').disabled = !control;
    const stored = ro.people.filter(function (p) { return p.print; }).map(function (p) { return p.name; });
    $('tbFpNote').textContent = (fp.enabled
      ? 'Voice matching is on. A voice that sounds like a saved person is suggested, and you decide. '
      : 'Voice matching is off: only saved names are used, and stored voice prints are not matched. ')
      + (stored.length ? 'Voice prints are stored for: ' + stored.join(', ') + '.' : 'No voice print is stored.')
      + ' A print is made only for a person you named, from audio that stays on this computer. ' + fp.detail;
  }

  // ---- keyword alerts (#839): their own list and Save, apart from the lanes
  let alertDraft = [];
  let alertEditing = false;
  let alertSig = '';
  function alertEdit() { alertEditing = true; $('tbAlertSave').disabled = !can('talkback.manage'); }
  // What an alert does when it fires (#840): one of core's alert buttons or stage messages, or an action something else offers.
  function actionRow(a, manage) {
    const c = state.choices;
    const options = [['', 'Nothing']]
      .concat(c.buttons.map(function (b) { return ['flash:' + b.id, 'Raise the alert ' + b.name]; }))
      .concat(c.messages.map(function (m) { return ['message:' + m.id, 'Show the stage message ' + m.name]; }))
      .concat(c.actions.map(function (n) { return ['run:' + n, 'Run the ' + n + ' action']; }));
    const chosen = a.action ? a.action.kind + ':' + a.action.target : '';
    // One that is gone or switched off stays picked, so saving does not lose it.
    if (!options.some(function (o) { return o[0] === chosen; })) options.push([chosen, 'Not available now: ' + a.action.target]);
    const pick = el('select', { id: 'tb-al-' + a.id + '-do', disabled: !manage });
    options.forEach(function (o) { pick.appendChild(el('option', { value: o[0], text: o[1] })); });
    pick.value = chosen;
    const value = el('input', { type: 'text', maxLength: 80, id: 'tb-al-' + a.id + '-value', value: a.action ? a.action.value : '', disabled: !manage });
    const field = function (label, input) {
      const box = el('div', 'field');
      box.appendChild(el('label', { text: label, htmlFor: input.id }));
      box.appendChild(input);
      return box;
    };
    const named = field('With (a scene or cue name, if it needs one)', value);
    const change = function () {
      const at = pick.value.indexOf(':');
      a.action = at < 0 ? null : { kind: pick.value.slice(0, at), target: pick.value.slice(at + 1), value: value.value };
      named.hidden = !a.action || a.action.kind !== 'run';
      alertEdit();
    };
    pick.onchange = change;
    value.oninput = change;
    named.hidden = !a.action || a.action.kind !== 'run';
    const row = el('div', 'row');
    row.appendChild(field('When it is heard', pick));
    row.appendChild(named);
    return row;
  }
  function alertCard(a, lanes) {
    const manage = can('talkback.manage');
    const root = el('div', 'lrow stack');
    root.setAttribute('role', 'group');
    root.setAttribute('aria-label', 'Alert ' + (a.name || 'without a name'));
    const name = el('input', { type: 'text', maxLength: 40, value: a.name, id: 'tb-al-' + a.id + '-name' });
    name.oninput = function () { a.name = name.value; alertEdit(); };
    const phrases = el('textarea', { rows: 3, value: a.phrases.join('\n'), id: 'tb-al-' + a.id + '-phrases' });
    phrases.oninput = function () { a.phrases = phrases.value.split('\n').filter(function (p) { return p.trim(); }); alertEdit(); };
    const wait = el('input', { type: 'number', min: 0, max: 3600, step: 1, value: a.cooldown_s, id: 'tb-al-' + a.id + '-wait' });
    wait.oninput = function () { a.cooldown_s = wait.value === '' ? 10 : Number(wait.value); alertEdit(); };
    const row = el('div', 'row');
    [['Alert name', name], ['Words or phrases, one on each line', phrases], ['Seconds before it can fire again', wait]].forEach(function (f) {
      const field = el('div', 'field');
      field.appendChild(el('label', { text: f[0], htmlFor: f[1].id }));
      field.appendChild(f[1]);
      row.appendChild(field);
    });
    const check = function (text, on, change) {
      const box = el('input', { type: 'checkbox', checked: on, disabled: !manage });
      box.onchange = function () { change(box.checked); alertEdit(); };
      const label = el('label', { text: ' ' + text });
      label.prepend(box);
      return label;
    };
    const where = el('div', 'ctl');
    where.setAttribute('role', 'group');
    where.setAttribute('aria-label', 'Lanes this alert listens to');
    where.appendChild(el('span', { text: 'Only on these lanes (none ticked means every lane):' }));
    lanes.forEach(function (l) {
      where.appendChild(check(l.name, a.lanes.indexOf(l.id) >= 0, function (on) {
        a.lanes = a.lanes.filter(function (x) { return x !== l.id; });
        if (on) a.lanes.push(l.id);
      }));
    });
    const remove = el('button', { type: 'button', text: 'Remove alert', disabled: !manage });
    remove.onclick = function () { alertDraft = alertDraft.filter(function (x) { return x !== a; }); alertEdit(); drawAlerts(); };
    name.disabled = phrases.disabled = wait.disabled = !manage;
    const share = check('Tell the rest of Relay (the alert and the words said)', a.share, function (on) { a.share = on; });
    [check('On', a.enabled, function (on) { a.enabled = on; }), row, where, share, actionRow(a, manage), remove].forEach(function (x) { root.appendChild(x); });
    return root;
  }
  function drawAlerts() {
    if (!state) return;
    const lanes = state.talk_lanes.map(function (l) { return { id: l.id, name: l.name }; });
    $('tbAlerts').replaceChildren.apply($('tbAlerts'), alertDraft.map(function (a) { return alertCard(a, lanes); }));
    $('tbAlertEmpty').hidden = !!alertDraft.length;
    $('tbAlertAdd').disabled = !can('talkback.manage') || alertDraft.length >= 20;
    $('tbAlertSave').disabled = !can('talkback.manage') || !alertEditing;
  }
  function alerts(s) {
    const sig = JSON.stringify([s.alerts, s.choices, s.talk_lanes.map(function (l) { return [l.id, l.name]; })]);
    if (!alertEditing && sig !== alertSig) {
      alertSig = sig;
      alertDraft = s.alerts.map(function (a) { return Object.assign({}, a, { phrases: a.phrases.slice(), lanes: a.lanes.slice() }); });
      drawAlerts();
    }
    $('tbHitsEmpty').hidden = !!s.hits.length;
    $('tbHits').replaceChildren.apply($('tbHits'), s.hits.map(function (h) {
      return el('li', { text: new Date(h.at * 1000).toLocaleTimeString() + '  ' + h.alert + ' on ' + h.lane_name + (h.name ? ', ' + h.name : '')
        + ': "' + h.matched + '" in "' + h.line + '"' + (h.partial ? ' (heard while it was being said)' : '') });
    }));
  }
  $('tbAlertAdd').onclick = function () {
    let n = 1;
    while (alertDraft.some(function (a) { return a.id === 'alert-' + n; })) n += 1;
    alertDraft.push({ id: 'alert-' + n, name: '', enabled: true, phrases: [], lanes: [], cooldown_s: 10, share: false, action: null });
    alertEdit();
    drawAlerts();
  };
  $('tbAlertSave').onclick = async function () {
    $('tbAlertErr').hidden = true;
    try {
      await send('PUT', BASE + '/alerts', { alerts: alertDraft });
      alertEditing = false;
      alertSig = '';
      last = '';
      await refresh();
    } catch (e) { $('tbAlertErr').textContent = e.message; $('tbAlertErr').hidden = false; }
  };

  // ---- what changes while it runs: state, running time, meter, text
  function live(s) {
    if (!s) return;
    const n = s.talk_lanes.filter(function (l) { return l.status.running; }).length;
    // A lane that is running is not the same as one that is hearing.
    const deaf = function (st) { return !!(st.running && st.session && (st.session.state === 'error' || st.session.state === 'reconnecting')); };
    const failed = s.talk_lanes.some(function (l) { return l.status.error || deaf(l.status); });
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
      const st = l.status;
      const lname = (draft.filter(function (d) { return d.id === l.id; })[0] || l.settings).name;
      c.title.textContent = lname;
      c.root.setAttribute('aria-label', 'Talkback lane ' + lname);
      [['start', 'Start'], ['stop', 'Stop'], ['restart', 'Restart'], ['remove', 'Remove']].forEach(function (b) { c[b[0]].setAttribute('aria-label', b[1] + ' ' + lname); });
      c.meter.setAttribute('aria-label', 'Input level of ' + lname);
      // a listening lane's meter is moved by the quick poll below
      if (!st.running || !c.meter.hasAttribute('aria-valuenow')) meter(c, st.running ? -60 : null);
      const bad = !!st.error || deaf(st) || (st.session && st.session.state === 'error');
      c.pillText.textContent = bad ? 'problem' : (st.running ? 'listening' : 'stopped');
      c.pill.className = 'spill' + (bad ? ' err' : (st.running ? ' on' : ' idle'));
      c.dot.className = 'dot' + (bad ? ' err' : (st.running ? ' ok' : ''));
      c.time.textContent = st.running && st.started_at ? clock(Date.now() / 1000 + skew - st.started_at) : '';
      c.time.dataset.since = st.running && st.started_at ? st.started_at : '';
      c.status.textContent = st.error || (deaf(st) ? 'Not hearing anything: ' + (st.session.error || 'reconnecting to the transcription service.') : st.running
        ? 'Listening on lane ' + st.lane + ' through ' + (st.backend ? st.backend.label : '') + '.'
          + (st.backend && st.backend.warning ? ' ' + st.backend.warning : '')
        : 'Stopped.');
      c.cost.textContent = 'Streamed ' + billed(st.billed) + '.';
      const mine = draft.filter(function (x) { return x.id === l.id; })[0];
      c.sched.textContent = schedule(l.schedule, mine);
      c.sched.hidden = !c.sched.textContent;
      c.when.hidden = c.alsoRow.hidden = !(mine && mine.follow);
      c.partial.replaceChildren.apply(c.partial, marked(st.partial || '', st.partial_marks));
      c.lines.replaceChildren.apply(c.lines, l.lines.slice().reverse().map(function (x) {
        // who said it: the name, or the same number the Speakers block gives that voice
        const n = (l.speakers || []).map(function (s) { return s.id; }).indexOf(x.speaker);
        const who = x.name || (n >= 0 ? 'Speaker ' + (n + 1) : '');
        const li = el('li', { text: new Date(x.ts * 1000).toLocaleTimeString() + '  ' + (who ? who + ': ' : '') });
        li.append.apply(li, marked(x.text, x.marks));
        return li;
      }));
      const control = can('talkback.control');
      c.start.disabled = !control || st.running; c.stop.disabled = !control || !st.running; c.restart.disabled = !control || !st.running;
      const shared = draft.some(function (d) { return d.id !== l.id && d.lane && d.lane === (draft.filter(function (x) { return x.id === l.id; })[0] || {}).lane; });
      c.sharedRow.hidden = !shared;
    });
    roster(s);
    alerts(s);
    const manage = can('talkback.manage');
    $('tbPinState').textContent = s.pin_set ? 'The guest page is on.' : 'The guest page is off. Set a PIN on a lane to turn it on.';
    $('tbPinOff').disabled = !manage || !s.pin_set;
    s.talk_lanes.forEach(function (l) { if (cards[l.id]) { speakers(cards[l.id], l); readers(cards[l.id], l); } });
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
      // each card's handlers hold its draft object, so a lane keeps that object across refreshes
      draft = fromServer(s).map(function (n) { return Object.assign(draft.filter(function (d) { return d.id === n.id; })[0] || {}, n); });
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

  $('tbFingerprint').onchange = async function () {
    const on = $('tbFingerprint').checked;
    showError('');
    try { await send('PUT', BASE + '/fingerprint', { enabled: on }); } catch (e) { showError(e.message); }
    await refresh();
  };
  $('tbForgetAll').onclick = async function () {
    const n = state ? state.roster.people.length : 0;
    if (!(await relayUI.confirm('Forget all ' + n + ' saved ' + (n === 1 ? 'person' : 'people') + '? Every name and every voice print is deleted from this computer. This cannot be undone.', { danger: true }))) return;
    speakerAct('', 'DELETE', '/roster');
  };
  $('tbRosterDismiss').onclick = function () { speakerAct('', 'POST', '/roster/dismiss'); };
  $('tbPinOff').onclick = async function () {
    if (await relayUI.confirm('Turn the guest page off? Every lane\'s PIN is removed and guests are dropped. Members still read.', { danger: true })) setPin('', '');
  };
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

  // the meters move far quicker than the rest of the page, so they ask for the levels alone, one request at a time
  let reading = false;
  setInterval(async function () {
    if (reading || document.hidden || document.getElementById('page-talkback').hidden) return;
    if (!state || !state.talk_lanes.some(function (l) { return l.status.running; })) return;
    reading = true;
    try {
      const levels = (await send('GET', BASE + '/levels')).levels;
      Object.keys(levels).forEach(function (id) { if (cards[id]) meter(cards[id], levels[id]); });
    } catch (e) { /* the next tick tries again */ } finally { reading = false; }
  }, 100);

  refresh();
  loadPeople();
  setInterval(function () { if (!document.hidden && !document.getElementById('page-talkback').hidden) loadPeople(); }, 15000);
  setInterval(function () { if (!document.hidden && !document.getElementById('page-talkback').hidden) refresh(); }, 1000);
  setInterval(function () {
    Object.keys(cards).forEach(function (id) {
      const t = cards[id].time;
      if (t.dataset.since) t.textContent = clock(Date.now() / 1000 + skew - +t.dataset.since);
    });
  }, 1000);
})();
