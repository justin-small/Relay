// The Network page's Print and labels (#825), Alerts and snapshots (#822, #823) and Pre-service check (#824) tabs.
(function () {
  'use strict';
  const ui = window.relayUI;
  const page = document.getElementById('page-network');
  if (!ui || !page || !document.getElementById('nkPrint')) return;
  const $ = (id) => document.getElementById(id);
  const el = ui.el;
  const manage = ui.can('network.manage');
  const BASE = '/api/admin/network/';

  const note = (id) => ui.note($(id));
  const rows = (body, list, cols, empty) => {
    body.replaceChildren(...(list.length ? list : [el('tr', {}, el('td', { colspan: String(cols), class: 'muted' }, empty))]));
  };
  const cells = (...values) => el('tr', {}, ...values.map((v) => el('td', {}, v)));

  // -- printed lists ------------------------------------------------------------------------------------------
  let sheets = null;

  async function loadDocs() {
    try {
      sheets = await ui.api('GET', BASE + 'docs');
    } catch (e) { note('nkDocErr')(e.message); return; }
    $('nkDocSum').textContent = sheets.cables.length + ' cables, ' + sheets.patch.length + ' devices with ports';
    $('nkDevice').replaceChildren(el('option', { value: '' }, 'Every device'),
      ...[...new Set(sheets.patch.map((d) => d.rack).filter(Boolean))].map((r) => el('option', { value: 'rack:' + r }, 'Rack: ' + r)),
      ...sheets.patch.map((d) => el('option', { value: 'device:' + d.device }, d.device)));
  }

  const table = (head, body) => el('table', { class: 'nk-table' },
    el('thead', {}, el('tr', {}, ...head.map((h) => el('th', {}, h)))), el('tbody', {}, ...body));
  const endText = (e) => [e.device, e.port].filter(Boolean).join(' ');

  function cableSheet() {
    return [el('h2', {}, 'Cable list'), table(['ID', 'From', 'Where', 'To', 'Where', 'Note'],
      sheets.cables.map((c) => cells(c.id, endText(c.a), c.a.where, endText(c.b), c.b.where, c.note)))];
  }

  function patchSheet() {
    const [by, name] = $('nkDevice').value.split(/:(.*)/s);
    const list = sheets.patch.filter((d) => !by || d[by] === name);
    return [el('h2', {}, 'Patch sheet'), ...list.map((d) => el('section', { class: 'nk-device' },
      el('h3', {}, d.device + (d.where ? ' · ' + d.where : '')),
      table(['Port', 'Cable', 'Connected to', 'Note'], d.ports.map((p) => cells(p.port,
        p.to.map((t) => t.cable).join(', '), p.to.map((t) => t.device + ' ' + t.port).join(', '), p.note)))))];
  }

  function labelSheet() {
    const size = $('nkLabel').value;
    const labels = [];
    for (const c of sheets.cables) {
      for (const [here, there] of [[c.a, c.b], [c.b, c.a]]) {
        labels.push(el('div', { class: 'nk-label' }, el('b', {}, c.id), el('span', {}, endText(here)), el('small', {}, 'to ' + endText(there))));
      }
    }
    const per = size === 'l7160' ? 21 : 30;
    const pages = [];
    for (let i = 0; i < labels.length; i += per) pages.push(el('div', { class: 'nk-sheet nk-' + size }, ...labels.slice(i, i + per)));
    return pages.length ? pages : [el('p', {}, 'No cables to label.')];
  }

  function print(make) {
    if (!sheets) return;
    const out = $('nkPrint');
    if (out.parentNode !== document.body) document.body.append(out);
    out.replaceChildren(...make());
    document.body.classList.add('nk-printing');
    window.addEventListener('afterprint', () => { document.body.classList.remove('nk-printing'); out.replaceChildren(); }, { once: true });
    window.print();
  }

  $('nkPrintCables').addEventListener('click', () => print(cableSheet));
  $('nkPrintPatch').addEventListener('click', () => print(patchSheet));
  $('nkPrintLabels').addEventListener('click', () => print(labelSheet));

  // -- alerts -------------------------------------------------------------------------------------------------
  const KINDS = { port: 'Slow links and port errors', poe: 'PoE near its limit', offline: 'Devices not answering', source: 'Sources not answering', note: 'Notes a source raises', module: 'A module stops working', spare: 'The spare server is lost or not ready' };

  function drawAlerts(a) {
    $('nkKinds').replaceChildren(...a.kinds.map((k) => el('label', { class: 'check' },
      el('input', { type: 'checkbox', value: k, checked: a.settings.kinds.includes(k), disabled: !manage }), ' ' + (KINDS[k] || k))));
    $('nkAfter').value = a.settings.after_s;
    $('nkDevices').value = a.settings.devices.join('\n');
    const names = [...new Set([a.settings.button, ...a.buttons])];
    $('nkButton').replaceChildren(...names.map((n) => el('option', { value: n, selected: n === a.settings.button }, a.buttons.includes(n) ? n : n + ' (no such alert button)')));
    rows($('nkOpen'), a.open.map((o) => cells(o.title, o.detail, o.alerted ? 'Alerted' : 'Waiting')), 3, 'Nothing is wrong that you asked to hear about.');
  }

  async function loadAlerts() {
    try { drawAlerts(await ui.api('GET', BASE + 'alerts')); } catch (e) { note('nkAlertErr')(e.message); }
  }

  if (manage) {
    $('nkAlertSave').addEventListener('click', async () => {
      note('nkAlertErr')('');
      const body = {
        kinds: [...$('nkKinds').querySelectorAll('input:checked')].map((i) => i.value),
        after_s: Number($('nkAfter').value) || 60,
        button: $('nkButton').value,
        devices: $('nkDevices').value.split(/\s+/).filter(Boolean),
      };
      try { drawAlerts(await ui.api('POST', BASE + 'alerts', body)); } catch (e) { note('nkAlertErr')(e.message); }
    });
  }

  // -- snapshots ----------------------------------------------------------------------------------------------
  const PARTS = [
    ['added', 'Added', (x) => x.name], ['missing', 'Missing', (x) => x.name], ['unknown', 'Unknown: its source is not answering', (x) => x.name],
    ['moved', 'Moved', (x) => x.name + ': ' + x.was + ' → ' + x.now], ['speeds', 'Link speed changed', (x) => x.name + ' port ' + x.port + ': ' + x.was + ' → ' + x.now + ' Mb/s'],
    ['cables_added', 'Cables added', (x) => x.a + ' to ' + x.b], ['cables_removed', 'Cables removed', (x) => x.a + ' to ' + x.b],
    ['settings', 'Settings and routes changed', (x) => x],
  ];

  function drawCompare(diff) {
    const out = PARTS.filter(([key]) => diff[key].length).map(([key, title, text]) => el('div', {}, el('h4', {}, title + ' (' + diff[key].length + ')'),
      el('ul', {}, ...diff[key].map((x) => el('li', {}, text(x))))));
    $('nkDiff').replaceChildren(el('h3', {}, 'Since "' + diff.name + '"'), ...(out.length ? out : [el('p', {}, 'Nothing has changed.')]));
  }

  async function rollBack(snap) {
    const asked = 'Roll back to "' + snap.name + '"? Module settings, module switches and routes go back to how they were then. ' +
      'Passwords, network settings and the gear itself are not changed. What is there now is saved first.';
    if (!(await ui.confirm(asked))) return;
    note('nkSnapErr')('');
    $('nkDiff').replaceChildren(el('p', {}, 'Rolling back…'));
    try {
      const got = await ui.api('POST', BASE + 'snapshots/' + snap.id + '/rollback');
      const list = (items) => el('ul', {}, ...items.map((t) => el('li', {}, t)));
      $('nkDiff').replaceChildren(el('h3', {}, 'Rolled back to "' + snap.name + '"'), got.done.length ? list(got.done) : el('p', {}, 'Everything was already as it was.'),
        ...(got.problems.length ? [el('h4', {}, 'Look at these'), list(got.problems)] : []));
    } catch (e) {
      $('nkDiff').replaceChildren();
      note('nkSnapErr')(e.message);
    }
    loadSnapshots();
  }

  function drawSnapshots(s) {
    $('nkIgnore').value = s.ignore.join('\n');
    $('nkClients').checked = s.ignore_clients;
    rows($('nkSnaps'), s.snapshots.map((snap) => cells(snap.name, new Date(snap.at).toLocaleString(), el('span', { class: 'ctl' },
      ui.button('Compare with now', async () => {
        try { drawCompare(await ui.api('GET', BASE + 'snapshots/' + snap.id + '/compare')); } catch (e) { note('nkSnapErr')(e.message); }
      }),
      manage && ui.can('modules.manage') ? ui.button('Roll back', () => rollBack(snap)) : null,
      manage ? ui.button('Delete', async () => {
        if (await ui.confirm('Delete the snapshot "' + snap.name + '"?')) drawSnapshots(await ui.api('DELETE', BASE + 'snapshots/' + snap.id));
      }, { class: 'danger' }) : null))), 3, 'No snapshots yet. Save one when everything works.');
  }

  async function loadSnapshots() {
    try { drawSnapshots(await ui.api('GET', BASE + 'snapshots')); } catch (e) { note('nkSnapErr')(e.message); }
  }

  async function postSnapshot(path, body) {
    note('nkSnapErr')('');
    try { drawSnapshots(await ui.api('POST', BASE + path, body)); return true; } catch (e) { note('nkSnapErr')(e.message); return false; }
  }

  if (manage) {
    $('nkSnapSave').addEventListener('click', async () => { if (await postSnapshot('snapshots', { name: $('nkSnapName').value })) $('nkSnapName').value = ''; });
    $('nkIgnoreSave').addEventListener('click', () => postSnapshot('snapshots/ignore', { devices: $('nkIgnore').value.split(/\s+/).filter(Boolean), clients: $('nkClients').checked }));
  }

  // -- pre-service check --------------------------------------------------------------------------------------
  const STATE = { ok: ['As expected', 'on'], differs: ['Differs', 'err'], unknown: ['Unknown', 'warn'], unset: ['No preset chosen', 'muted'], off: ['Not applicable', 'muted'] };
  const HEALTH = { ok: 'on', warn: 'warn', error: 'err' };
  const PAGE = (kind) => (kind.startsWith('blackmagic') ? '#blackmagic' : kind.startsWith('dante') ? '#dante' : kind.startsWith('ndi') ? '#ndi' : '#network/ports');

  function drawChecks(c) {
    const kinds = c.routes.map((r) => {
      const [text, cls] = STATE[r.state] || [r.state, 'muted'];
      const pick = el('select', { 'aria-label': 'Expected preset for ' + r.label, disabled: !manage || r.state === 'off' },
        el('option', { value: '' }, 'Choose a preset'), ...r.presets.map((p) => el('option', { value: String(p.id), selected: p.id === r.preset }, p.name)));
      pick.addEventListener('change', async () => {
        try { drawChecks(await ui.api('POST', BASE + 'checks', { kind: r.kind, preset: pick.value ? Number(pick.value) : null })); } catch (e) { note('nkCheckErr')(e.message); }
      });
      const differences = r.rows.length ? el('table', { class: 'dt' }, el('thead', {}, el('tr', {}, ...['Destination', 'Expected', 'Actual', ''].map((h) => el('th', {}, h)))),
        el('tbody', {}, ...r.rows.map((d) => cells(d.name, d.expected, d.actual, d.state === 'unknown' ? 'Gear is not answering' : 'Differs')))) : null;
      return el('div', { class: 'nk-check' },
        el('div', { class: 'ctl' }, el('b', {}, r.label || 'Routes'), ui.pill(text, cls), pick, r.state === 'differs' ? el('a', { href: PAGE(r.kind) }, 'Open its page to apply') : null),
        differences);
    });
    $('nkRoutes').replaceChildren(...(kinds.length ? kinds : [el('p', { class: 'note' }, 'No presets yet. Save one on the page that routes, then choose it here.')]));
    $('nkReady').replaceChildren(...c.ready.map((g) => el('div', { class: 'nk-check' }, el('b', {}, g.label),
      ...g.rows.map((r) => el('div', { class: 'ctl' }, ui.pill(r.ok ? 'ready' : 'check', r.ok ? 'on' : 'warn'), el('span', {}, r.name), el('span', { class: 'muted' }, r.detail))))));
    $('nkModules').replaceChildren(...c.modules.map((m) => el('div', { class: 'ctl' }, ui.pill(m.health, HEALTH[m.health] || 'muted'), el('span', {}, m.name))));
    $('nkChecked').textContent = 'Checked ' + new Date().toLocaleTimeString();
  }

  async function loadChecks() {
    note('nkCheckErr')('');
    try { drawChecks(await ui.api('GET', BASE + 'checks')); } catch (e) { note('nkCheckErr')(e.message); }
  }

  $('nkRun').addEventListener('click', loadChecks);

  // -- which tab is on screen ---------------------------------------------------------------------------------
  const shown = () => {
    if (ui.shown($('nkDocSum'))) loadDocs();
    if (ui.shown($('nkAfter'))) { loadAlerts(); loadSnapshots(); }
    if (ui.shown($('nkRoutes'))) loadChecks();
  };
  const soon = () => window.requestAnimationFrame(shown);
  $('nmTabs').addEventListener('click', soon);
  page.addEventListener('relay:tab', soon);
  window.addEventListener('hashchange', soon);
  soon();
}());
