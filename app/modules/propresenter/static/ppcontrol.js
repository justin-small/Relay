/* ProPresenter control (#138): next/previous, the slide grid, the clear dock, playlists, looks, macros, timers,
   messages and the media position. Runs inside the admin page, so every call carries the admin session.
   Every control is off while ProPresenter is down or in view-only mode; the server refuses writes then as well. */
(function () {
  const $ = function (id) { return document.getElementById(id); };
  if (!$('page-ppcontrol')) return;
  const BASE = '/api/admin/propresenter';
  // What this user may do here. Without the admin page's relayCan the server still refuses, so assume yes.
  const can = relayUI.can;
  let body = null;            // the last /api/admin/propresenter answer: {settings, state}
  let slides = null;          // {uuid, name, rev, cues}
  let slidesFor = '';         // the presentation uuid the grid was built for
  let gridCards = [];
  let playlistId = '';
  let thumbEpoch = Date.now();   // playlist row thumbnails are cached per page load; Reload asks ProPresenter again
  let timerDefs = [], timerEls = {};
  let busy = false;
  let loadedOnce = false;
  let pollTimer = null, ticks = 0;

  const h = relayUI.el;
  const request = relayUI.client({ cache: 'no-store', status: true });
  function call(path) { return request('GET', path); }
  function send(path, payload) { return request('POST', BASE + path, payload || {}); }
  function showErr(msg) {
    const n = $('pcErr');
    n.textContent = msg || '';
    n.hidden = !msg;
  }
  function chip(part, color, label) {
    if (!part && !label) return null;
    const c = h('span', 'ppchip', part + (label ? (part ? ' · ' : '') + label : ''));
    if (color) c.style.setProperty('--pp', color);
    return c;
  }
  function pageOpen() { return !$('page-ppcontrol').hidden; }
  function state() { return (body && body.state) || {}; }
  // Every button here changes something in ProPresenter, so each needs propresenter.control as well as a live,
  // not view-only ProPresenter. The page itself (what is up, the grid, the lists) only needs propresenter.view.
  function enabled() { const s = state(); return !!(s.configured && s.connected && !s.view_only && can('propresenter.control')); }
  // Choosing which macros operators see changes Relay's setup.
  function canChoose() { const s = state(); return can('propresenter.manage') && !!(s.configured && s.connected && !s.view_only); }

  /* Run one control. The poll refreshes what changed a moment later. */
  async function act(fn, then) {
    showErr('');
    try { await fn(); if (then) then(); } catch (e) { showErr(e.message); }
    setTimeout(poll, 250);
  }

  /* ---- state and the clear dock ---- */
  function renderState() {
    const s = state();
    const on = enabled();
    const dock = $('ppDock');
    dock.hidden = !(s.configured && s.connected);
    dock.querySelectorAll('button[data-layer]').forEach(function (b) {
      b.disabled = !on;
      b.classList.toggle('lit', !!(s.layers && s.layers[b.dataset.layer]));
      b.title = !can('propresenter.control') ? 'You can view this page but not change it' : s.view_only ? 'View-only mode is on' : (s.layers && s.layers[b.dataset.layer] ? 'Live now: clear it' : 'Nothing live here');
    });
    $('pcSum').textContent = !s.configured ? 'not set up' : !s.connected ? 'waiting for ProPresenter'
      : s.view_only ? 'connected, view-only' : 'connected';
    ['pcPrev', 'pcNext', 'pcPrevPres', 'pcNextPres', 'pcGoTo', 'pcAud', 'pcStageScr'].forEach(function (id) { $(id).disabled = !on; });
    $('pcMacroSave').disabled = !canChoose();
    $('pcEditTab').hidden = !canChoose();
    const choose = can('propresenter.manage');
    $('pcExpectChoose').hidden = !choose;
    if (!choose) $('pcExpect').hidden = true;
    $('pcMacroChoose').hidden = !choose;
    if (!choose) $('pcMacroPick').hidden = true;
    $('ppCtlAccessNote').hidden = can('propresenter.control');
    const now = $('pcNow');
    now.textContent = '';
    if (!s.configured) now.appendChild(h('div', 'muted', 'ProPresenter is not set up. Enter its address under ProPresenter.'));
    else if (!s.connected) now.appendChild(h('div', 'muted', s.error || 'Waiting for ProPresenter.'));
    else if (!s.presentation) now.appendChild(h('div', 'muted', 'Nothing is up.'));
    else {
      const it = s.item || {};
      const head = h('div', 'muted');
      head.appendChild(document.createTextNode((it.title || s.presentation.name) + '  '));
      const c = chip(it.part || s.presentation.part || '', it.part_color, it.label);
      if (c) head.appendChild(c);
      if (it.slide_number) head.appendChild(document.createTextNode('slide ' + it.slide_number + (it.slide_count ? ' of ' + it.slide_count : '')));
      if (it.playlist) head.appendChild(document.createTextNode(' · ' + it.playlist + (it.playlist_item && it.playlist_item.name ? ' › ' + it.playlist_item.name : '')));
      now.appendChild(head);
      now.appendChild(h('div', 't', (s.current && s.current.text) || '(blank)'));
      if (it.notes) now.appendChild(h('div', 'ppnotes', 'Notes: ' + it.notes));
      if (s.next && (s.next.text || (it.next && it.next.part))) {
        const nx = h('div', 'n');
        nx.appendChild(document.createTextNode('Next: '));
        const nc = it.next && chip(it.next.part, it.next.part_color, it.next.label);
        if (nc) nx.appendChild(nc);
        nx.appendChild(document.createTextNode(s.next.text || '(blank)'));
        now.appendChild(nx);
        if (it.next && it.next.notes) now.appendChild(h('div', 'ppnotes', 'Next notes: ' + it.next.notes));
      }
    }
    renderScreens();
    // The grid follows the presentation that is up.
    const uuid = s.presentation ? s.presentation.uuid : '';
    if (pageOpen() && uuid !== slidesFor) loadSlides();
    markLive();
    renderLists();
  }

  /* Screens (on/off from status/screens) and the announcement layer, both followed by the server. */
  function renderScreens() {
    const s = state();
    const sc = s.screens || {};
    [['pcAud', 'Audience screens', sc.audience], ['pcStageScr', 'Stage screens', sc.stage]].forEach(function (r) {
      const b = $(r[0]);
      b.textContent = r[1] + ': ' + (r[2] === true ? 'On' : r[2] === false ? 'Off' : '?');
      b.classList.toggle('primary', r[2] === true);
      b.disabled = !enabled() || typeof r[2] !== 'boolean';
      b.title = s.view_only ? 'View-only mode is on' : 'Click to turn ' + (r[2] ? 'off' : 'on');
    });
    $('pcScreenList').textContent = (sc.list || []).map(function (x) {
      return x.name + ' (' + x.type + (x.width ? ' ' + x.width + 'x' + x.height : '') + ')';
    }).join(', ');
    const box = $('pcAnn');
    box.textContent = '';
    const a = s.announcement;
    if (!a) { box.appendChild(h('div', 't muted', s.connected ? 'No announcement is up.' : '')); return; }
    const head = h('div', 'muted');
    head.appendChild(document.createTextNode('Announcement: ' + a.title + '  '));
    const c = chip(a.part, a.part_color, a.label);
    if (c) head.appendChild(c);
    if (a.slide_number) head.appendChild(document.createTextNode('slide ' + a.slide_number + (a.slide_count ? ' of ' + a.slide_count : '')));
    box.appendChild(head);
    box.appendChild(h('div', 't', a.text || '(blank)'));
    if (a.notes) box.appendChild(h('div', 'ppnotes', 'Notes: ' + a.notes));
  }

  function markLive() {
    const s = state();
    const idx = s.presentation && slides && slides.uuid === s.presentation.uuid ? s.slide_index : null;
    gridCards.forEach(function (c, i) { c.classList.toggle('live', i === idx); });
    $('pcGrid').querySelectorAll('button').forEach(function (b) { b.disabled = !enabled(); });
  }

  /* ---- slide grid ---- */
  async function loadSlides() {
    const s = state();
    slidesFor = s.presentation ? s.presentation.uuid : '';
    const grid = $('pcGrid');
    if (!slidesFor) { slides = null; grid.textContent = ''; gridCards = []; $('pcGridName').textContent = ''; $('pcGridNote').textContent = 'No presentation is up. Trigger a slide or a playlist item.'; return; }
    const want = slidesFor;
    let got;
    try {
      got = await call(BASE + '/slides?uuid=' + encodeURIComponent(want));
    } catch (e) {
      if (want === slidesFor) { $('pcGridNote').textContent = e.message; slidesFor = ''; }
      return;
    }
    // Another presentation came up while this one was being read: its own request draws it.
    if (want !== slidesFor) return;
    slides = got;
    $('pcGridName').textContent = slides.name;
    $('pcGridNote').textContent = slides.cues.length ? '' : 'This presentation has no slides.';
    grid.textContent = '';
    gridCards = slides.cues.map(function (c) {
      const b = h('button', 'ppcue');
      b.type = 'button';
      if (c.color) b.style.setProperty('--pp', c.color);
      const img = h('img');
      img.loading = 'lazy';
      img.alt = '';
      img.src = BASE + '/thumbnail/' + encodeURIComponent(slides.uuid) + '/' + c.index + '?v=' + encodeURIComponent(slides.rev);
      b.appendChild(img);
      const meta = h('div', 'meta');
      meta.appendChild(h('div', 'gn', (c.group || 'Slide') + ' · ' + (c.index + 1)));
      meta.appendChild(h('div', 'tx', c.text || c.label || '(blank)'));
      b.appendChild(meta);
      b.addEventListener('click', function () { act(function () { return send('/slide', { uuid: slides.uuid, index: c.index }); }); });
      grid.appendChild(b);
      return b;
    });
    markLive();
  }

  /* ---- playlists ---- */
  async function loadPlaylists() {
    try {
      const r = await call(BASE + '/playlists');
      const sel = $('pcPlaylist');
      const keep = playlistId || (r.active && r.active.presentation && r.active.presentation.playlist && r.active.presentation.playlist.uuid) || '';
      sel.textContent = '';
      (function walk(list, prefix) {
        list.forEach(function (p) {
          if (p.type === 'group') { walk(p.children, prefix + p.name + ' / '); return; }
          const o = h('option', '', prefix + p.name);
          o.value = p.uuid;
          sel.appendChild(o);
        });
      })(r.playlists, '');
      if (keep && Array.prototype.some.call(sel.options, function (o) { return o.value === keep; })) sel.value = keep;
      playlistId = sel.value;
      $('pcPlaylistNote').textContent = sel.options.length ? '' : 'There are no playlists.';
      await loadItems();
    } catch (e) { $('pcPlaylistNote').textContent = e.message; }
  }
  let itemsAsked = 0;        // an answer for an earlier load is dropped, or two loads in flight mix their rows
  async function loadItems() {
    const box = $('pcItems');
    const asked = ++itemsAsked, pid = playlistId;
    box.textContent = '';
    $('pcDiagOut').hidden = true;
    if (!pid) return;
    try {
      const r = await call(BASE + '/playlists/' + encodeURIComponent(pid));
      if (asked !== itemsAsked) return;
      box.dataset.pid = pid;
      r.items.forEach(function (it) {
        if (it.type === 'header') {
          const m = h('div', 'ppmark' + (it.hidden ? ' dim' : ''), it.name || '(section)');
          if (it.color) m.style.setProperty('--pp', it.color);
          box.appendChild(m);
          return;
        }
        const row = h('div', 'ppitemrow' + (it.hidden ? ' dim' : ''));
        const b = h('button', 'ppitem');
        b.type = 'button';
        b.dataset.index = it.index;
        if (it.presentation) {
          const img = h('img');
          img.loading = 'lazy';
          img.alt = '';
          img.src = BASE + '/playlists/' + encodeURIComponent(pid) + '/thumbnail/' + it.index + '/0?v=' + encodeURIComponent((it.arrangement_uuid || it.arrangement || '') + '-' + thumbEpoch);
          img.addEventListener('error', function () { img.remove(); });
          b.appendChild(img);
        }
        b.appendChild(h('span', 'k', String(it.index + 1)));
        b.appendChild(h('span', '', it.name));
        const tag = it.type !== 'presentation' ? it.type : (it.arrangement && it.arrangement !== 'Master' ? it.arrangement : '');
        if (tag) b.appendChild(h('span', 'tag', tag));
        b.addEventListener('click', function () {
          act(function () {
            // The row's own playlist and item: Relay refuses an item that has moved, and the list is read again.
            return send('/playlists/' + encodeURIComponent(pid) + '/trigger', { index: it.index, uuid: it.uuid })
              .catch(function (e) { loadItems(); throw e; });
          });
        });
        row.appendChild(b);
        const strip = h('div', 'ppstrip ppgrid');
        strip.hidden = true;
        if (it.presentation) {
          const more = h('button', '', 'Slides');
          more.type = 'button';
          more.setAttribute('aria-expanded', 'false');
          more.addEventListener('click', function () {
            strip.hidden = !strip.hidden;
            more.setAttribute('aria-expanded', String(!strip.hidden));
            if (!strip.hidden && !strip.dataset.loaded) loadStrip(strip, it, pid);
          });
          row.appendChild(more);
        }
        box.appendChild(row);
        box.appendChild(strip);
      });
      if (!r.items.length) box.appendChild(h('div', 'muted', 'This playlist is empty.'));
      renderLists();
    } catch (e) { $('pcPlaylistNote').textContent = e.message; }
  }
  /* One item's cues in ITS arrangement: a chorus the arrangement repeats shows at each place, each with its own thumbnail. */
  async function loadStrip(strip, it, pid) {
    strip.dataset.loaded = '1';
    strip.textContent = '';
    try {
      const r = await call(BASE + '/playlists/' + encodeURIComponent(pid) + '/items/' + it.index + '/cues');
      r.cues.forEach(function (c) {
        const card = h('div', 'ppcue');
        if (c.color) card.style.setProperty('--pp', c.color);
        const img = h('img');
        img.loading = 'lazy';
        img.alt = '';
        img.src = BASE + '/playlists/' + encodeURIComponent(pid) + '/thumbnail/' + it.index + '/' + c.index + '?v=' + encodeURIComponent(r.rev);
        card.appendChild(img);
        const meta = h('div', 'meta');
        meta.appendChild(h('div', 'gn', (c.group || 'Slide') + ' · ' + (c.index + 1)));
        meta.appendChild(h('div', 'tx', c.text || c.label || '(blank)'));
        card.appendChild(meta);
        strip.appendChild(card);
      });
      if (!r.cues.length) strip.appendChild(h('div', 'muted', 'No slides.'));
    } catch (e) { strip.dataset.loaded = ''; strip.appendChild(h('div', 'muted', e.message)); }
  }
  /* What is in the playlist and what is wrong with it. */
  async function runDiag() {
    const out = $('pcDiagOut');
    if (!playlistId) return;
    out.hidden = false;
    out.textContent = 'Checking...';
    try {
      const r = await call(BASE + '/playlists/' + encodeURIComponent(playlistId) + '/diagnostics');
      out.textContent = '';
      const types = Object.keys(r.types).map(function (k) { return r.types[k] + ' ' + k; }).join(', ');
      out.appendChild(h('div', '', r.count + ' items (' + (types || 'none') + ')' + (r.hidden ? ', ' + r.hidden + ' hidden' : '')
        + '. ' + (r.problems ? r.problems + ' with no matching presentation.' : 'Every presentation was found.')));
      const t = h('table');
      const head = h('tr');
      ['#', 'Type', 'Name', 'Presentation', 'Item ID', 'Check'].forEach(function (x) { head.appendChild(h('th', '', x)); });
      t.appendChild(head);
      const words = { ok: 'found', missing: 'NOT FOUND', none: 'NO PRESENTATION', unknown: 'could not check', unchecked: 'not checked', '': '' };
      r.items.forEach(function (i) {
        const tr = h('tr', i.status === 'missing' || i.status === 'none' ? 'bad' : '');
        [String(i.index + 1), i.type + (i.hidden ? ' (hidden)' : ''), i.name, i.presentation, i.uuid, words[i.status] || i.status].forEach(function (x, n) {
          tr.appendChild(h('td', n === 3 || n === 4 ? 'id' : '', x));
        });
        t.appendChild(tr);
      });
      out.appendChild(t);
    } catch (e) { out.textContent = e.message; }
  }

  /* ---- looks, macros, timers, messages ---- */
  async function loadLooks() {
    const box = $('pcLooks');
    try {
      const r = await call(BASE + '/looks');
      box.textContent = '';
      r.looks.forEach(function (l) {
        const b = h('button', '', l.name);
        b.type = 'button';
        b.dataset.uuid = l.uuid;
        b.addEventListener('click', function () { act(function () { return send('/looks/' + encodeURIComponent(l.uuid) + '/trigger'); }); });
        box.appendChild(b);
      });
      if (!r.looks.length) box.appendChild(h('span', 'muted', 'No looks.'));
      renderLists();
    } catch (e) { box.textContent = e.message; }
  }
  async function loadMacros() {
    const box = $('pcMacros');
    try {
      const r = await call(BASE + '/macros');
      box.textContent = '';
      r.macros.forEach(function (m) {
        const b = h('button', '', m.name);
        b.type = 'button';
        b.dataset.macro = '1';
        if (m.color) b.style.borderColor = m.color;
        b.addEventListener('click', function () { act(function () { return send('/macros/' + encodeURIComponent(m.uuid) + '/trigger'); }); });
        box.appendChild(b);
      });
      $('pcMacroNote').textContent = r.macros.length ? '' : (r.mode === 'all' ? 'There are no macros.' : 'No macros are in the operator-safe selection yet.');
      renderLists();
    } catch (e) { box.textContent = ''; $('pcMacroNote').textContent = e.message; }
  }
  async function loadMacroPicker() {
    const list = $('pcMacroList');
    try {
      const r = await call(BASE + '/macros?all=true');
      $('pcMacroAll').checked = r.mode === 'all';
      list.textContent = '';
      r.macros.forEach(function (m) {
        const l = h('label', 'check');
        const c = h('input');
        c.type = 'checkbox';
        c.value = m.uuid;
        c.checked = m.selected;
        l.appendChild(c);
        l.appendChild(h('span', '', ' ' + m.name));
        list.appendChild(l);
      });
      if (!r.macros.length) list.appendChild(h('div', 'muted', 'ProPresenter has no macros.'));
    } catch (e) { showErr(e.message); }
  }
  async function loadTimers() {
    const box = $('pcTimers');
    try {
      timerDefs = (await call(BASE + '/timers')).timers;
      box.textContent = '';
      timerEls = {};
      timerDefs.forEach(function (t) {
        const row = h('div', 'pptimer');
        row.appendChild(h('span', 'nm', t.name));
        const tm = h('span', 'tm', '--:--:--');
        row.appendChild(tm);
        ['start', 'stop', 'reset'].forEach(function (op) {
          const b = h('button', '', op.charAt(0).toUpperCase() + op.slice(1));
          b.type = 'button';
          b.dataset.timerOp = '1';
          b.addEventListener('click', function () { act(function () { return send('/timers/' + encodeURIComponent(t.uuid) + '/' + op); }); });
          row.appendChild(b);
        });
        box.appendChild(row);
        timerEls[t.uuid] = tm;
      });
      if (!timerDefs.length) box.appendChild(h('div', 'muted', 'No timers.'));
      renderLists();
    } catch (e) { box.textContent = e.message; }
  }
  function refreshSoon() { setTimeout(refreshMessageState, 600); }
  async function loadMessages() {
    const box = $('pcMessages');
    try {
      const r = await call(BASE + '/messages');
      box.textContent = '';
      r.messages.forEach(function (m) {
        const card = h('div', 'ppmsg' + (m.active ? ' active' : ''));
        card.appendChild(h('div', 'mn', m.name));
        card.appendChild(h('div', 'mt', m.message));
        const inputs = [];
        m.tokens.forEach(function (t) {
          if (t.kind !== 'text') return;
          const row = h('div', 'tokrow');
          const id = 'pcTok' + m.uuid + t.name;
          const lab = h('label', '', t.name);
          lab.htmlFor = id;
          const inp = h('input');
          inp.id = id;
          inp.value = t.text;
          inp.maxLength = 500;
          inp.autocomplete = 'off';
          row.appendChild(lab);
          row.appendChild(inp);
          card.appendChild(row);
          inputs.push([t.name, inp]);
        });
        const ctl = h('div', 'ctl');
        const show = h('button', 'primary', 'Show');
        show.type = 'button';
        show.dataset.msgOp = '1';
        show.addEventListener('click', function () {
          act(function () {
            return send('/messages/' + encodeURIComponent(m.uuid) + '/trigger',
              { tokens: inputs.map(function (p) { return { name: p[0], text: p[1].value }; }) });
          }, refreshSoon);
        });
        const clr = h('button', '', 'Clear');
        clr.type = 'button';
        clr.dataset.msgOp = '1';
        clr.addEventListener('click', function () { act(function () { return send('/messages/' + encodeURIComponent(m.uuid) + '/clear'); }, refreshSoon); });
        ctl.appendChild(show);
        ctl.appendChild(clr);
        card.appendChild(ctl);
        box.appendChild(card);
      });
      if (!r.messages.length) box.appendChild(h('div', 'muted', 'No messages are prepared in ProPresenter.'));
      renderLists();
    } catch (e) { box.textContent = e.message; }
  }

  /* ---- stage layouts, props, video inputs ---- */
  /* Rebuilt only when ProPresenter's answer changes, so a choice being made is not lost to a refresh. */
  const shown = {};
  async function loadList(id, path, draw) {
    const box = $(id);
    try {
      const r = await call(BASE + path);
      const now = JSON.stringify(r);
      if (shown[id] === now) return;
      shown[id] = now;
      box.textContent = '';
      draw(box, r);
      renderLists();
    } catch (e) { shown[id] = ''; box.textContent = e.message; }
  }
  function cue(label, path) {
    const b = h('button', '', label);
    b.type = 'button';
    b.addEventListener('click', function () { act(function () { return send(path); }, loadExtras); });
    return b;
  }
  function loadExtras() {
    loadList('pcStage', '/stage-layouts', function (box, r) {
      r.screens.forEach(function (s) {
        const row = h('div', 'ctl');
        const label = h('label', '', s.name);
        const sel = h('select');
        sel.id = 'pcStage' + s.uuid;
        label.htmlFor = sel.id;
        r.layouts.forEach(function (l) {
          const o = h('option', '', l.name);
          o.value = l.uuid;
          sel.appendChild(o);
        });
        sel.value = s.layout;
        sel.addEventListener('change', function () {
          act(function () { return send('/stage-layouts/' + encodeURIComponent(s.uuid) + '/' + encodeURIComponent(sel.value)); }, loadExtras);
        });
        row.appendChild(label);
        row.appendChild(sel);
        box.appendChild(row);
      });
      if (!r.screens.length) box.appendChild(h('div', 'muted', 'ProPresenter has no stage screen.'));
    });
    loadList('pcProps', '/props', function (box, r) {
      r.props.forEach(function (p) {
        const row = h('div', 'pptimer');
        row.appendChild(h('span', 'nm', p.name));
        row.appendChild(relayUI.pill(p.active ? 'On' : 'Off', p.active ? 'on' : 'off'));
        const base = '/props/' + encodeURIComponent(p.uuid) + '/';
        row.appendChild(cue('Show', base + 'trigger'));
        row.appendChild(cue('Clear', base + 'clear'));
        box.appendChild(row);
      });
      if (!r.props.length) box.appendChild(h('div', 'muted', 'No props.'));
    });
    loadList('pcInputs', '/video-inputs', function (box, r) {
      r.inputs.forEach(function (i) { box.appendChild(cue(i.name, '/video-inputs/' + encodeURIComponent(i.uuid) + '/trigger')); });
      if (!r.inputs.length) box.appendChild(h('span', 'muted', 'No video inputs.'));
    });
  }

  /* ---- making and changing looks, timers, messages and props ---- */
  const LAYERS = [['slide', 'Slide'], ['media', 'Media'], ['video_input', 'Video'], ['props', 'Props'], ['messages', 'Messages'], ['announcements', 'Announcements']];
  function input(type, value, label) {
    const i = h('input');
    i.type = type;
    i.value = value;
    i.setAttribute('aria-label', label);
    i.autocomplete = 'off';
    return i;
  }
  /* A clock time as seconds of the day, and back. */
  function clock(seconds) {
    return [seconds / 3600, seconds / 60 % 60, seconds % 60].map(function (n) { return String(Math.floor(n)).padStart(2, '0'); }).join(':');
  }
  function ofClock(text) {
    return text.split(':').reduce(function (sum, n, i) { return sum + Number(n) * [3600, 60, 1][i]; }, 0);
  }
  /* The fields of one object; returns a function giving what to save. */
  function fields(card, kind, o) {
    const name = input('text', o.name || '', 'Name');
    name.maxLength = 100;
    name.placeholder = 'Name';
    card.appendChild(name);
    if (kind === 'messages') {
      const said = input('text', o.text || '', 'Message text');
      said.maxLength = 500;
      said.placeholder = 'Message, with {blanks} to fill in';
      card.appendChild(said);
      return function () { return { name: name.value, text: said.value }; };
    }
    if (kind === 'timers') {
      const type = h('select');
      type.setAttribute('aria-label', 'Timer type');
      [['countdown', 'Countdown'], ['until', 'Count down to a time'], ['elapsed', 'Count up']].forEach(function (t) {
        const opt = h('option', '', t[1]);
        opt.value = t[0];
        type.appendChild(opt);
      });
      type.value = o.type || 'countdown';
      const at = (o.seconds || 0) + (o.period === 'pm' ? 43200 : 0);
      const secs = input('number', o.type === 'until' ? 300 : (o.seconds || 0), 'Seconds');
      secs.min = 0;
      secs.className = 'ppsecs';
      const time = input('time', clock(o.type === 'until' ? at : 36000), 'Time of day');
      time.step = 1;
      const over = input('checkbox', '', 'Keep running past zero');
      over.checked = !!o.overrun;
      const overLabel = h('label', 'check');
      overLabel.appendChild(over);
      overLabel.appendChild(h('span', '', ' Run past zero'));
      function swap() { time.hidden = type.value !== 'until'; secs.hidden = !time.hidden; }
      type.addEventListener('change', swap);
      swap();
      [type, secs, time, overLabel].forEach(function (n) { card.appendChild(n); });
      return function () {
        const until = type.value === 'until';
        return { name: name.value, type: type.value, seconds: until ? ofClock(time.value) : Number(secs.value), period: until ? '24_hour' : undefined, overrun: over.checked };
      };
    }
    if (kind === 'looks' && o.screens) {
      const boxes = o.screens.map(function (screen, n) {
        const row = h('div', 'ctl');
        row.appendChild(h('span', 'muted', 'Screen ' + (n + 1)));
        const one = LAYERS.map(function (l) {
          const label = h('label', 'check');
          const box = input('checkbox', '', l[1]);
          box.checked = !!screen[l[0]];
          label.appendChild(box);
          label.appendChild(h('span', '', ' ' + l[1]));
          row.appendChild(label);
          return [l[0], box];
        });
        card.appendChild(row);
        return one;
      });
      return function () {
        return { name: name.value, screens: boxes.map(function (one) {
          const s = {};
          one.forEach(function (p) { s[p[0]] = p[1].checked; });
          return s;
        }) };
      };
    }
    return function () { return { name: name.value }; };
  }
  async function loadEdit() {
    const kind = $('pcEditKind').value;
    const list = $('pcEditList');
    /* What changed shows in the other tabs as well. */
    const done = function () { loadEdit(); loadLooks(); loadTimers(); loadMessages(); loadExtras(); };
    try {
      const r = await call(BASE + '/objects/' + kind);
      list.textContent = '';
      const all = kind === 'props' ? r.objects : r.objects.concat([{ fresh: true }]);
      all.forEach(function (o) {
        const card = h('div', 'ppmsg');
        if (o.fresh) card.appendChild(h('div', 'mn', 'New'));
        const read = fields(card, kind, o);
        const ctl = h('div', 'ctl');
        const save = h('button', 'primary', o.fresh ? 'Create' : 'Save');
        save.type = 'button';
        const path = '/objects/' + kind + (o.fresh ? '' : '/' + encodeURIComponent(o.uuid));
        save.addEventListener('click', function () { act(function () { return send(path, read()); }, done); });
        ctl.appendChild(save);
        if (!o.fresh) {
          const del = h('button', '', 'Delete');
          del.type = 'button';
          del.addEventListener('click', async function () {
            if (!await relayUI.confirm('Delete "' + o.name + '" from ProPresenter? This cannot be undone.')) return;
            act(function () { return request('DELETE', BASE + path); }, done);
          });
          ctl.appendChild(del);
        }
        card.appendChild(ctl);
        list.appendChild(card);
      });
    } catch (e) { list.textContent = e.message; }
  }

  /* ---- the pre-service check ---- */
  async function runCheck() {
    const out = $('pcCheckOut');
    out.textContent = 'Checking...';
    try {
      const r = await call(BASE + '/check');
      out.textContent = '';
      const words = { pass: 'Pass', fail: 'Fail', na: 'Not applicable' };
      const kinds = { pass: 'on', fail: 'off err', na: 'off' };
      r.rows.forEach(function (c) {
        const row = h('div', 'ppcheck');
        row.dataset.check = c.id;
        row.appendChild(relayUI.pill(words[c.status], kinds[c.status]));
        row.appendChild(h('strong', '', c.label));
        row.appendChild(h('span', 'muted', c.detail));
        if (c.items.length) {
          const list = h('ul');
          c.items.forEach(function (i) { list.appendChild(h('li', '', i)); });
          row.appendChild(list);
        }
        if (c.fix) row.appendChild(h('div', 'note', c.fix));
        out.appendChild(row);
      });
    } catch (e) { out.textContent = e.message; }
  }
  /* What the church expects ProPresenter to have, ticked from what it has now; a saved name it lost stays listed. */
  async function loadExpect() {
    const list = $('pcExpectList');
    list.textContent = 'Loading...';
    try {
      const want = body.settings.check;
      const got = await Promise.all([call(BASE + '/macros?all=true'), call(BASE + '/looks'), call(BASE + '/timers'), call(BASE + '/playlists')]);
      list.textContent = '';
      [['macros', 'Macros', got[0].macros], ['looks', 'Looks', got[1].looks], ['timers', 'Timers', got[2].timers]].forEach(function (g) {
        const names = g[2].map(function (x) { return x.name; });
        want[g[0]].forEach(function (n) { if (names.indexOf(n) === -1) names.push(n); });
        list.appendChild(h('h4', 'pph', g[1]));
        names.forEach(function (n) {
          const l = h('label', 'check');
          const box = h('input');
          box.type = 'checkbox';
          box.value = n;
          box.dataset.kind = g[0];
          box.checked = want[g[0]].indexOf(n) !== -1;
          l.appendChild(box);
          l.appendChild(h('span', '', ' ' + n));
          list.appendChild(l);
        });
        if (!names.length) list.appendChild(h('div', 'muted', 'None in ProPresenter.'));
      });
      const playlists = [];
      (function walk(all) { all.forEach(function (p) { if (p.type === 'group') walk(p.children); else playlists.push(p.name); }); })(got[3].playlists);
      if (want.playlist && playlists.indexOf(want.playlist) === -1) playlists.push(want.playlist);
      const sel = $('pcExpectPlaylist');
      sel.textContent = '';
      [''].concat(playlists).forEach(function (n) {
        const o = h('option', '', n || 'Any (tags of the active one)');
        o.value = n;
        sel.appendChild(o);
      });
      sel.value = want.playlist;
    } catch (e) { list.textContent = e.message; }
  }
  function saveExpect() {
    const check = { playlist: $('pcExpectPlaylist').value, macros: [], looks: [], timers: [] };
    $('pcExpectList').querySelectorAll('input:checked').forEach(function (b) { check[b.dataset.kind].push(b.value); });
    act(async function () { body = await send('', { check: check }); }, function () { $('pcExpect').hidden = true; runCheck(); });
  }

  /* What changes with every poll: enabled state, the running timers, which look and playlist item are live. */
  function renderLists() {
    const s = state();
    const on = enabled();
    const live = {};
    (s.timers || []).forEach(function (t) { live[t.id.uuid] = t; });
    Object.keys(timerEls).forEach(function (u) {
      const t = live[u];
      timerEls[u].textContent = t ? t.time : '--:--:--';
      timerEls[u].classList.toggle('running', !!(t && t.state === 'running'));
    });
    ['pcLooks', 'pcMacros', 'pcTimers', 'pcMessages', 'pcItems', 'pcStage', 'pcProps', 'pcInputs'].forEach(function (id) {
      $(id).querySelectorAll('button, select').forEach(function (b) { b.disabled = !on; });
    });
    $('pcLooks').querySelectorAll('button').forEach(function (b) { b.classList.toggle('primary', b.dataset.uuid === s.look_id); });
    const a = s.playlist_active && s.playlist_active.presentation;
    const items = $('pcItems');
    items.querySelectorAll('.ppitem').forEach(function (b) {
      b.classList.toggle('live', !!(a && a.playlist && a.item && a.playlist.uuid === items.dataset.pid && String(a.item.index) === b.dataset.index));
    });
    $('pcGoTo').disabled = !on;
  }

  /* Which message is showing, without rebuilding the cards (that would wipe what is being typed). */
  async function refreshMessageState() {
    if (!$('pcMessages').children.length) return;
    try {
      const r = await call(BASE + '/messages');
      const cards = $('pcMessages').querySelectorAll('.ppmsg');
      r.messages.forEach(function (m, i) { if (cards[i]) cards[i].classList.toggle('active', m.active); });
    } catch (e) { /* the next tick */ }
  }

  function loadAll() {
    if (!enabled() && !(state().configured && state().connected)) return;
    loadedOnce = true;
    loadPlaylists(); loadLooks(); loadMacros(); loadTimers(); loadMessages(); loadExtras();
  }

  /* ---- polling: the page twice as fast while open; the dock needs the layers on every page ---- */
  async function poll() {
    clearTimeout(pollTimer);
    try {
      body = await call(BASE);
      const s = state();
      if (pageOpen() && s.configured && s.connected && !loadedOnce) loadAll();
      if (!s.connected) loadedOnce = false;
      renderState();
      if (pageOpen() && ++ticks % 3 === 0) refreshMessageState();
      /* A layout or prop changed in ProPresenter shows here too. */
      if (pageOpen() && loadedOnce && ticks % 5 === 0) loadExtras();
    } catch (e) { /* the next tick */ }
    pollTimer = setTimeout(poll, pageOpen() ? 1000 : 3000);
  }

  /* ---- wiring ---- */
  $('pcPrev').addEventListener('click', function () { act(function () { return send('/step', { direction: 'previous' }); }); });
  $('pcNext').addEventListener('click', function () { act(function () { return send('/step', { direction: 'next' }); }); });
  $('pcNextPres').addEventListener('click', function () { act(function () { return send('/item', { direction: 'next' }); }); });
  $('pcPrevPres').addEventListener('click', function () { act(function () { return send('/item', { direction: 'previous' }); }); });
  $('pcDiag').addEventListener('click', runDiag);
  [['pcAud', 'audience'], ['pcStageScr', 'stage']].forEach(function (r) {
    $(r[0]).addEventListener('click', function () {
      const cur = (state().screens || {})[r[1]];
      if (typeof cur !== 'boolean') return;
      act(function () { return send('/screens', { kind: r[1], on: !cur }); });
    });
  });
  $('pcGridRefresh').addEventListener('click', function () { slidesFor = ''; loadSlides(); });
  $('pcPlaylist').addEventListener('change', function () { playlistId = $('pcPlaylist').value; loadItems(); });
  $('pcPlaylistRefresh').addEventListener('click', function () { thumbEpoch = Date.now(); loadPlaylists(); });
  $('pcGoTo').addEventListener('click', function () {
    act(function () { return send('/transport', { seconds: parseFloat($('pcSeconds').value) }); });
  });
  $('ppDock').addEventListener('click', function (ev) {
    const b = ev.target.closest('button[data-layer]');
    if (b && !b.disabled) act(function () { return send('/clear', { layer: b.dataset.layer }); });
  });
  $('pcMacroChoose').addEventListener('click', function () {
    const box = $('pcMacroPick');
    box.hidden = !box.hidden;
    if (!box.hidden) loadMacroPicker();
  });
  $('pcMacroSave').addEventListener('click', function () {
    const ids = Array.prototype.map.call($('pcMacroList').querySelectorAll('input:checked'), function (c) { return c.value; });
    act(function () { return send('', { macros_mode: $('pcMacroAll').checked ? 'all' : 'selected', macros_allowed: ids }); },
      function () { $('pcMacroPick').hidden = true; loadMacros(); });
  });
  $('pcCheckRun').addEventListener('click', runCheck);
  $('pcEditTab').addEventListener('click', loadEdit);
  $('pcEditKind').addEventListener('change', loadEdit);
  $('pcEditLoad').addEventListener('click', loadEdit);
  $('pcExpectChoose').addEventListener('click', function () {
    const box = $('pcExpect');
    box.hidden = !box.hidden;
    if (!box.hidden) loadExpect();
  });
  $('pcExpectSave').addEventListener('click', saveExpect);
  window.addEventListener('hashchange', function () {
    if (pageOpen()) { loadedOnce = false; slidesFor = ''; poll(); }
  });
  // The live and next slide as pictures, the same view the Slide view page shows.
  if (window.RelaySlideView) window.RelaySlideView.create($('pcView'), { base: BASE + '/live', active: pageOpen });
  // The tabs beside the slide grid: one panel shows at a time.
  $('ppControlTabs').addEventListener('click', function (ev) {
    const t = ev.target.closest('button[data-tab]');
    if (!t) return;
    $('ppControlTabs').querySelectorAll('button[data-tab]').forEach(function (b) {
      const on = b === t;
      b.classList.toggle('on', on);
      b.setAttribute('aria-selected', on ? 'true' : 'false');
      $(b.dataset.tab).hidden = !on;
    });
  });

  /* Arrow keys and Page Up / Page Down step the slide; Shift + the same keys step the playlist item. Only while
     this page is open and nothing is being typed. */
  document.addEventListener('keydown', function (ev) {
    if (!pageOpen() || ev.altKey || ev.ctrlKey || ev.metaKey) return;
    const t = ev.target;
    if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable)) return;
    const next = ['ArrowRight', 'ArrowDown', 'PageDown'].indexOf(ev.key) !== -1;
    const prev = ['ArrowLeft', 'ArrowUp', 'PageUp'].indexOf(ev.key) !== -1;
    if (!next && !prev) return;
    ev.preventDefault();
    if (!enabled()) return;
    const dir = next ? 'next' : 'previous';
    act(function () { return ev.shiftKey ? send('/item', { direction: dir }) : send('/step', { direction: dir }); });
  });

  poll();
})();
