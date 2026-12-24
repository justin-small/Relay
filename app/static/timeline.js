/* The Timeline page (#1147): what just changed, newest first, filtered by time, kind, module, person and text. While
   the page is in front it asks again every few seconds. Read-only. Loaded after admin.js; everything from the server is
   set as text. */
(function () {
  'use strict';
  const ui = window.relayUI;
  const g = function (id) { return document.getElementById(id); };
  const page = g('page-timeline');
  if (!ui || !page) return;
  const el = ui.el;
  const EVERY_MS = 3000;

  const KINDS = { connection: 'Connection', module: 'Module', alert: 'Alert', action: 'Action', stream: 'Stream', mic: 'Mic', cue: 'Cue' };
  const LEVELS = { warning: ['Warning', 'warn'], error: ['Error', 'err'] };

  let timer = 0, asked = 0, drawn = '';

  function words(id) {
    const w = String(id).replace(/_/g, ' ');
    return w.charAt(0).toUpperCase() + w.slice(1);
  }

  function query() {
    const p = new URLSearchParams();
    [['minutes', 'tlMinutes'], ['kind', 'tlKind'], ['source', 'tlSource'], ['actor', 'tlActor']].forEach(function (f) {
      if (g(f[1]).value) p.set(f[0], g(f[1]).value);
    });
    if (g('tlProblems').checked) p.set('problems', '1');
    const q = g('tlQ').value.trim();
    if (q) p.set('q', q);
    return p;
  }

  // The choices grow as things happen; the one picked stays picked.
  function fill(sel, values, name) {
    const have = Array.prototype.map.call(sel.options, function (o) { return o.value; });
    values.forEach(function (v) { if (have.indexOf(v) === -1) sel.appendChild(new Option(name(v), v)); });
  }

  function row(e) {
    const level = LEVELS[e.level];
    const at = new Date(e.at);
    return el('tr', null,
      el('td', null, isNaN(at.getTime()) ? e.at : at.toLocaleString(undefined, { dateStyle: 'short', timeStyle: 'medium' })),
      el('td', null, KINDS[e.kind] || words(e.kind)),
      el('td', null, words(e.source)),
      el('td', null, e.actor),
      el('td', null, level ? ui.pill(level[0], level[1]) : null, level ? ' ' : null, e.summary));
  }

  function links(p) {
    const q = p.toString();
    g('tlCsv').href = '/api/admin/timeline/export?' + q;
    g('tlJson').href = '/api/admin/timeline/export?format=json&' + q;
  }

  function draw(body) {
    g('tlKeep').textContent = String(body.keep_days);
    fill(g('tlKind'), body.kinds, function (k) { return KINDS[k] || words(k); });
    fill(g('tlSource'), body.sources, words);
    fill(g('tlActor'), body.actors, String);
    g('tlMore').hidden = !body.more;
    // Redrawn only when something changed, so a selection in the table is not lost every few seconds.
    const now = JSON.stringify(body.entries);
    if (now === drawn) return;
    drawn = now;
    const list = g('tlList');
    list.textContent = '';
    body.entries.forEach(function (e) { list.appendChild(row(e)); });
    if (!body.entries.length) list.appendChild(el('tr', null, el('td', { className: 'muted', colSpan: 5 }, 'Nothing has changed in that time.')));
  }

  async function load() {
    clearTimeout(timer);
    if (location.hash !== '#timeline') return;
    const mine = ++asked;
    const p = query();
    links(p);
    try {
      if (!document.hidden) {
        const body = await ui.api('GET', '/api/admin/timeline?' + p.toString(), null, { cache: 'no-store', session: true });
        if (mine !== asked) return;
        draw(body);
      }
    } catch (e) {
      if (mine !== asked) return;
      drawn = '';
      g('tlList').textContent = '';
      g('tlList').appendChild(el('tr', null, el('td', { className: 'muted', colSpan: 5 }, e.message)));
    }
    if (mine === asked) timer = setTimeout(load, EVERY_MS);
  }

  ['tlMinutes', 'tlProblems', 'tlKind', 'tlSource', 'tlActor'].forEach(function (id) { g(id).addEventListener('change', load); });
  g('tlQ').addEventListener('input', function () { clearTimeout(timer); timer = setTimeout(load, 300); });
  window.addEventListener('hashchange', load);
  load();
})();
