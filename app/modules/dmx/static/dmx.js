/* The Art-Net and sACN page (#934): the watched universes, snapshots, and the confirmed house-lights and blackout buttons. Loaded by admin.html
   only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-dmx')) return;
  const $ = R.$;
  const can = relayUI.can, el = relayUI.el, send = relayUI.api;
  const API = '/api/admin/dmx';
  const showError = relayUI.note($('dmxErr'));
  const button = relayUI.buttons(showError);
  const STATES = { ok: ['Receiving', 'ok'], conflict: ['Two sources', 'warn'], lost: ['Stopped', 'err'], waiting: ['Not heard yet', 'off'] };
  let state = { universes: [], snapshots: [], buttons: [] };
  let dirty = false;
  let last = '';

  function row(children) { return el.apply(null, ['div', 'lrow dmx-row'].concat(children)); }

  /* 512 levels as 64 bars, each the highest of its eight channels. */
  function bars(hex) {
    const strip = el('div', 'dmx-levels');
    for (let i = 0; i < 64; i++) {
      let top = 0;
      for (let c = 0; c < 8; c++) top = Math.max(top, parseInt(hex.substr((i * 8 + c) * 2, 2), 16) || 0);
      const bar = el('i', { title: 'Channels ' + (i * 8 + 1) + ' to ' + (i * 8 + 8) + ', highest ' + top });
      bar.style.height = (top / 255 * 100) + '%';
      strip.appendChild(bar);
    }
    return strip;
  }

  function keep(universes) {
    return save({ universes: universes.map(function (u) { return { proto: u.proto, universe: u.universe, name: u.name, alert: u.alert }; }) });
  }

  /* Only the Save button's own save says the typed settings are kept; any other leaves them as typed. */
  async function save(changes, typed) { draw(await send('PUT', API + '/settings', changes), typed); }

  function about(u) {
    const from = u.sources.map(function (s) { return s.name + ', priority ' + s.priority; }).join('; ');
    return from ? from + '. ' + u.active + ' channels above zero.' : 'No source.';
  }

  /* The rows stay while only the levels and sources change, so a click or the focus is not lost. */
  let shape = '';
  let rows = [];
  function universeList(list) {
    const sig = JSON.stringify([can('dmx.manage'), list.map(function (u) { return [u.proto, u.universe, u.name, u.alert, u.state]; })]);
    if (sig !== shape) {
      shape = sig;
      rows = list.map(universeRow);
      fill('dmxUniverses', rows.map(function (r) { return r.node; }), 'No universe is watched yet.');
    }
    list.forEach(function (u, i) {
      rows[i].note.textContent = about(u);
      const levels = u.levels || '';
      if (levels === rows[i].levels) return;
      rows[i].levels = levels;
      const next = levels ? bars(levels) : el('div');
      rows[i].strip.replaceWith(next);
      rows[i].strip = next;
    });
  }

  function universeRow(u, at) {
    const is = STATES[u.state] || STATES.waiting;
    const note = el('div', { className: 'note', text: about(u) });
    const title = el('div', 'dmx-name',
      el('b', { text: (u.name ? u.name + ': ' : '') + (u.proto === 'sacn' ? 'sACN ' : 'Art-Net ') + u.universe }), note);
    const alert = el('input', { type: 'checkbox', checked: u.alert, disabled: !can('dmx.manage') });
    alert.onchange = function () { u.alert = alert.checked; keep(state.universes).catch(function (e) { showError(e.message); }); };
    const parts = [title, relayUI.pill(is[0], is[1]), el('label', 'note', alert, ' Alert if it stops')];
    if (can('dmx.manage')) {
      parts.push(button('Remove', function () { return keep(state.universes.filter(function (_, i) { return i !== at; })); }, 'quiet'));
    }
    const out = row(parts);
    const strip = el('div');
    out.appendChild(strip);
    relayUI.buildingTag(out, 'dmx', 'universes', u.proto + '-' + u.universe);
    return { node: out, note: note, strip: strip, levels: '' };
  }

  /* Each universe's building, under Settings: the rows above are redrawn as levels change, so a choice there would be lost. */
  const buildings = el('div', 'row');
  let asked = '';
  function universeBuildings(list) {
    const sig = JSON.stringify(list.map(function (u) { return [u.proto, u.universe, u.name]; }));
    if (sig === asked) return;
    asked = sig;
    $('dmxSettings').appendChild(buildings);
    buildings.textContent = '';
    list.forEach(function (u) {
      const slot = el('div');
      buildings.appendChild(slot);
      relayUI.buildingPicker(slot, { module: 'dmx', list: 'universes', id: u.proto + '-' + u.universe,
        label: 'Building of ' + (u.name || (u.proto === 'sacn' ? 'sACN ' : 'Art-Net ') + u.universe) });
    });
  }

  async function recall(what, label) {
    if (!(await relayUI.confirm(label + '? This takes over the lights until you release them.'))) return;
    draw(await send('POST', API + '/recall', { what: what, confirm: true }));
  }

  function snapshotRow(s) {
    const house = state.house === s.id;
    const parts = [el('div', 'dmx-name', el('b', { text: s.name }), el('div', { className: 'note', text: s.universes + ' universe(s)' + (house ? ', used as house lights' : '') }))];
    if (can('dmx.control')) parts.push(button('Recall', function () { return recall(s.id, 'Recall ' + s.name); }));
    if (can('dmx.manage')) {
      if (!house) parts.push(button('Use as house lights', function () { return save({ house: s.id }); }, 'quiet'));
      parts.push(button('Delete', async function () {
        if (!(await relayUI.confirm('Delete the snapshot ' + s.name + '?'))) return;
        draw(await send('DELETE', API + '/snapshots/' + encodeURIComponent(s.id)));
      }, 'quiet'));
    }
    return row(parts);
  }

  /* A node's universes as a list: 0, 1. */
  function universes(list) { return list.length ? list.join(', ') : 'none'; }

  function nodeRow(n) {
    const about = el('div', 'dmx-name',
      el('b', { text: n.name || n.ip }),
      el('div', { className: 'note', text: n.ip + ', ' + n.mac + (n.long_name && n.long_name !== n.name ? ', ' + n.long_name : '') + ', firmware ' + n.firmware }),
      el('div', { className: 'note', text: 'Sends out universe ' + universes(n.outputs) + '; takes in ' + universes(n.inputs) + '.' }));
    return row([about, relayUI.pill(n.seen < 60 ? 'Answered' : 'Answered ' + Math.round(n.seen / 60) + ' min ago', n.seen < 60 ? 'ok' : 'off')]);
  }

  function fill(id, nodes, empty) {
    const host = $(id);
    host.textContent = '';
    (nodes.length ? nodes : [el('div', { className: 'note', text: empty })]).forEach(function (n) { host.appendChild(n); });
  }

  function draw(s, saved) {
    state = s;
    last = JSON.stringify(s);
    if (saved) dirty = false;
    if (!s.universes.length) { shape = ''; fill('dmxUniverses', [], 'No universe is watched yet.'); }
    else universeList(s.universes);
    universeBuildings(s.universes);
    fill('dmxNodes', s.nodes.map(nodeRow), 'No node has answered yet. Press Find nodes.');
    $('dmxFind').disabled = !can('dmx.manage') || s.polling;
    fill('dmxSnapshots', s.snapshots.map(snapshotRow), 'No snapshots yet. Set the look on the console, then capture it.');
    if (!dirty) {
      $('dmxPriority').value = s.priority;
      $('dmxTo').value = s.send_to;
      $('dmxPolls').value = s.poll_targets.join(', ');
      const choose = $('dmxAlert');
      choose.textContent = '';
      choose.appendChild(el('option', { value: '', text: 'No alert' }));
      s.buttons.forEach(function (b) { choose.appendChild(el('option', { value: b[0], text: b[1] })); });
      choose.value = s.alert_button;
    }
    $('dmxSum').textContent = s.error ? 'problem' : (s.sending ? 'sending' : '');
    $('dmxSending').textContent = s.error || (s.sending ? 'Relay is sending ' + s.sending.name + '.' : 'The console has the lights.');
    $('dmxRelease').disabled = !s.sending || !can('dmx.control');
    $('dmxHouse').disabled = !can('dmx.control') || !s.house;
    $('dmxBlackout').disabled = !can('dmx.control') || !s.universes.length;
    $('dmxCapture').hidden = !can('dmx.control');
    $('dmxAdd').hidden = !can('dmx.manage');
    $('dmxSettings').hidden = !can('dmx.manage');
  }

  async function run(work) {
    showError('');
    try { await work(); } catch (e) { showError(e.message); }
  }

  $('dmxHouse').onclick = function () { run(function () { return recall('house', 'Bring up house lights'); }); };
  $('dmxBlackout').onclick = function () { run(function () { return recall('blackout', 'Black out'); }); };
  $('dmxRelease').onclick = function () { run(async function () { draw(await send('POST', API + '/release')); }); };
  $('dmxAddGo').onclick = function () {
    run(async function () {
      await keep(state.universes.concat([{ proto: $('dmxProto').value, universe: +$('dmxNumber').value, name: $('dmxName').value, alert: false }]));
      $('dmxName').value = '';
    });
  };
  $('dmxCaptureGo').onclick = function () {
    run(async function () {
      await send('POST', API + '/snapshots', { name: $('dmxSnapName').value });
      $('dmxSnapName').value = '';
      draw(await send('GET', API));
    });
  };
  $('dmxFind').onclick = function () { run(async function () { draw(await send('POST', API + '/discover')); }); };
  ['dmxPriority', 'dmxTo', 'dmxPolls', 'dmxAlert'].forEach(function (id) { $(id).oninput = function () { dirty = true; }; });
  $('dmxSave').onclick = function () {
    const polls = $('dmxPolls').value.split(',').map(function (a) { return a.trim(); }).filter(Boolean);
    run(function () { return save({ priority: +$('dmxPriority').value, send_to: $('dmxTo').value, poll_targets: polls, alert_button: $('dmxAlert').value }, true); });
  };

  let failed = 0;
  async function refresh() {
    try {
      const s = await send('GET', API);
      if (failed >= 3) last = '';
      failed = 0;
      if (JSON.stringify(s) !== last) draw(s);
    } catch (e) {
      failed += 1;
      if (failed < 3) return;
      $('dmxSum').textContent = 'not connected';
      $('dmxSending').textContent = 'Not connected to Relay. What is shown may be old.';
      $('dmxUniverses').querySelectorAll('.pill').forEach(function (p) { p.textContent = 'Not connected'; });
      shape = '';
    }
  }
  refresh();
  setInterval(function () { if (!document.hidden && !$('page-dmx').hidden) refresh(); }, 1000);
})();
