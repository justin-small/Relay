/* The Screens page in the operator panel (#527): every physical display once, grouped by place, with what each shows
   now. A screen is a browser (a TV, a tablet) or a hardware panel; boards, signage and alerts attach to it, so the lobby
   TV is one tile here and one name everywhere. A tile shows what is on the screen; Edit sets its name, place and what it
   shows (a board or a signage playlist, switched by a named schedule), holds something on it by hand, or removes it.
   Everything from the server is set as text. */
(function () {
  'use strict';
  const page = document.getElementById('page-screens');
  if (!page) return;
  const el = relayUI.el;
  const canManage = relayUI.can('screens.manage');
  const api = relayUI.client({ session: true, cache: 'no-store' });
  const showError = relayUI.note('scErr');
  const button = relayUI.buttons(showError);
  const POLL_MS = 5000;

  let F = null;          // the last frame from the server
  let editing = 0;       // the id of the screen being edited
  let timer = 0;

  const $ = function (id) { return document.getElementById(id); };
  function plural(n, one, many) { return n + ' ' + (n === 1 ? one : many); }

  /* ---------------------------------------------------------------- what a screen shows */
  function contentLabel(kind, ref) {
    if (!kind) return '';
    const list = kind === 'board' ? F.boards : F.playlists;
    const hit = list.filter(function (x) { return x.id === ref; })[0];
    return (kind === 'board' ? 'Board: ' : 'Signage: ') + (hit ? hit.name : '(gone)');
  }

  /* A <select> of everything a screen can show; the value is "board:<id>" or "signage:<id>", empty for nothing. */
  function contentSelect(kind, ref, emptyLabel) {
    const sel = el('select');
    const none = el('option', '', emptyLabel); none.value = ''; sel.appendChild(none);
    const boards = el('optgroup'); boards.label = 'Boards';
    F.boards.forEach(function (b) { const o = el('option', '', b.name); o.value = 'board:' + b.id; boards.appendChild(o); });
    if (boards.children.length) sel.appendChild(boards);
    if (F.signage_on) {
      const lists = el('optgroup'); lists.label = 'Signage playlists';
      F.playlists.forEach(function (p) { const o = el('option', '', p.name); o.value = 'signage:' + p.id; lists.appendChild(o); });
      if (lists.children.length) sel.appendChild(lists);
    }
    const saved = kind ? kind + ':' + ref : '';
    sel.value = saved;
    if (sel.value !== saved) {
      // Kept as a choice of its own, so saving something else about the screen does not take it off.
      const kept = el('option', '', kind === 'board' ? 'Board that is gone'
        : (F.signage_on ? 'Playlist that is not listed' : 'Playlist, Signage is off'));
      kept.value = saved; sel.appendChild(kept); sel.value = saved;
    }
    return sel;
  }

  function picked(sel) {
    const at = sel.value.indexOf(':');
    return at < 0 ? { kind: '', ref: '' } : { kind: sel.value.slice(0, at), ref: sel.value.slice(at + 1) };
  }

  function seen(s) {
    if (s.online) return relayUI.pill('now', 'on');
    if (!s.last_seen) return relayUI.pill('never seen', 'idle');
    return relayUI.pill('last seen ' + new Date(s.last_seen).toLocaleString([], { month: 'short', day: 'numeric',
      hour: 'numeric', minute: '2-digit' }), 'idle');
  }

  /* ---------------------------------------------------------------- tiles */
  function tile(s) {
    const now = s.now;
    const what = s.kind === 'panel' ? 'Alerts only' : (now.label ? contentLabel(now.kind, now.ref) : 'Whatever it was opened on');
    const pic = el('div', 'sc-pic', el('strong', '', what));
    if (now.why) pic.appendChild(el('small', 'muted', now.why));
    const acts = el('div', 'ctl');
    if (canManage) {
      acts.appendChild(button('Edit', function () { edit(s.id); }, 'sm'));
      acts.appendChild(button('Flash', async function () {
        const got = await api('POST', '/api/admin/screens/' + s.id + '/flash');
        relayUI.say('scMsg', got.took ? 'Showed a test on ' + s.name + '.' : s.name + ' is not connected.', !got.took, { ms: 4000 });
      }, 'sm'));
      if (s.hold.kind) acts.appendChild(button('Back to schedule', function () { return send('DELETE', '/api/admin/screens/' + s.id + '/hold'); }, 'sm'));
    }
    return el('div', 'sc-tile' + (s.id === editing ? ' on' : ''), pic,
      el('div', 'sc-cap', el('strong', '', s.name), el('div', 'ctl', seen(s), el('span', 'muted', s.kind === 'panel' ? 'Panel' : 'Browser')),
        s.address ? el('small', 'muted mono', s.address) : null, acts));
  }

  function section(place, rows) {
    const head = el('div', 'ctl sc-head', el('h3', 'grow', place ? place.name : 'No place'));
    if (place && several()) {
      // The building this place is in; changing it moves the place, and its screens, gear and racks follow.
      const where = el('select', { disabled: !canManage });
      where.setAttribute('aria-label', 'Building of ' + place.name);
      B.buildings.forEach(function (b) { const o = el('option', '', b.name); o.value = String(b.id); where.appendChild(o); });
      where.value = String(place.building_id);
      where.addEventListener('change', function () {
        churchSend('PUT', '/api/admin/places/' + place.id + '/building', { building_id: Number(where.value) }).catch(function (e) { showError(e.message); where.value = String(place.building_id); });
      });
      head.appendChild(where);
    }
    if (place && canManage) {
      head.appendChild(button('Flash all', async function () {
        const got = await api('POST', '/api/admin/places/' + place.id + '/flash');
        relayUI.say('scMsg', plural(got.took, 'screen showed', 'screens showed') + ' a test.', !got.took, { ms: 4000 });
      }, 'sm'));
      head.appendChild(button('Rename', function () { return renamePlace(place); }, 'sm'));
      head.appendChild(button('Delete', function () { return deletePlace(place); }, 'sm danger'));
    }
    const grid = el('div', 'sc-tiles');
    if (rows.length) rows.forEach(function (s) { grid.appendChild(tile(s)); });
    else grid.appendChild(el('p', 'muted', 'No screens here yet. Set a screen’s place under Edit.'));
    return el('section', 'sc-place', head, grid);
  }

  function draw() {
    const main = $('scMain');
    main.textContent = '';
    if (!F.screens.length && !F.places.length) {
      main.appendChild(el('p', 'muted', 'No screens yet. A TV that opens a Relay board, a signage address or an alert link, and every panel that checks in, shows up here by itself.'));
      return;
    }
    const query = $('screenSearch').value.trim().toLowerCase();
    const state = $('screenState').value;
    const building = several() ? Number($('scBuilding').value) || 0 : 0;
    const order = function (p) { return B.buildings.findIndex(function (b) { return b.id === p.building_id; }); };
    const places = F.places.filter(function (p) { return !building || p.building_id === building; });
    if (several()) places.sort(function (a, b) { return order(a) - order(b); });
    for (const place of [...places, ...(building ? [] : [null])]) {
      const name = place ? place.name : 'No place';
      const rows = F.screens.filter(function (s) {
        if (place ? s.place_id !== place.id : s.place_id) return false;
        if (state === 'offline' && s.online || state === 'held' && !s.hold.kind) return false;
        return [name, s.name, s.address].join(' ').toLowerCase().includes(query);
      });
      if (rows.length || (place && !state && name.toLowerCase().includes(query))) main.appendChild(section(place, rows));
    }
    if (!main.children.length) main.appendChild(el('p', 'muted', 'No matching screens.'));
  }
  $('screenSearch').oninput = $('screenState').onchange = $('scBuilding').onchange = function () { if (F) draw(); };

  /* ---------------------------------------------------------------- editing one screen */
  function edit(id) {
    editing = id;
    const s = F.screens.filter(function (x) { return x.id === id; })[0];
    const box = $('scEdit');
    box.textContent = '';
    if (!s) { box.hidden = true; return draw(); }
    box.hidden = false;
    const name = el('input'); name.value = s.name; name.maxLength = F.limits.name;
    name.disabled = s.kind === 'panel';
    const place = el('select');
    const none = el('option', '', 'No place'); none.value = ''; place.appendChild(none);
    F.places.forEach(function (p) { const o = el('option', '', p.name); o.value = String(p.id); place.appendChild(o); });
    place.value = s.place_id ? String(s.place_id) : '';
    const form = el('div');
    form.appendChild(relayUI.field('Name', name));
    if (s.kind === 'panel') form.appendChild(el('p', 'note', 'A panel is renamed on the Panels page.'));
    else form.appendChild(el('p', 'note', 'Give this the name of another screen to join the two: it is one TV that two pages knew by different names.'));
    form.appendChild(relayUI.field('Place', place));

    let normal, during, sched, hold;
    if (s.kind === 'browser') {
      normal = contentSelect(s.normal.kind, s.normal.ref, 'Whatever it was opened on');
      during = contentSelect(s.during.kind, s.during.ref, 'Nothing different');
      sched = el('select');
      const nosched = el('option', '', 'No schedule'); nosched.value = ''; sched.appendChild(nosched);
      F.schedules.forEach(function (x) { const o = el('option', '', x.name); o.value = x.ref; sched.appendChild(o); });
      sched.value = s.schedule;
      if (sched.value !== s.schedule) {
        const gone = el('option', '', 'A schedule that was deleted'); gone.value = s.schedule; sched.appendChild(gone); sched.value = s.schedule;
      }
      form.appendChild(el('h3', '', 'Shows'));
      form.appendChild(relayUI.field('Normally', normal));
      form.appendChild(relayUI.field('During this schedule', sched));
      form.appendChild(relayUI.field('Then shows', during));
      if (!F.signage_on) form.appendChild(el('p', 'note', 'Signage is off, so a playlist falls back to the screen’s board.'));
      hold = contentSelect(s.hold.kind, s.hold.ref, 'Nothing held');
      form.appendChild(el('h3', '', 'Show now'));
      form.appendChild(relayUI.field('Hold on the screen until you return it to its schedule', hold));
    }
    if (s.links.length) form.appendChild(el('p', 'note mono', 'Addresses that still work: ' + s.links.join('  ')));

    const bar = el('div', 'ctl');
    bar.appendChild(button('Save', async function () {
      const body = { place_id: place.value ? Number(place.value) : null };
      if (s.kind === 'browser') {
        body.name = name.value;
        // Only what was changed: a part left out is kept as it is.
        const differs = function (p, was) { return p.kind !== was.kind || (!!p.kind && p.ref !== was.ref); };
        if (differs(picked(normal), s.normal)) body.normal = picked(normal);
        if (differs(picked(during), s.during)) body.during = picked(during);
        if (sched.value !== s.schedule) body.schedule = sched.value;
      }
      if (s.kind === 'panel') delete body.name;
      F = await api('PUT', '/api/admin/screens/' + s.id, body);
      const id = F.saved || s.id;   // another screen's name merges this one into it
      const h = hold ? picked(hold) : null;
      if (h && (h.kind !== s.hold.kind || h.ref !== s.hold.ref)) {
        F = h.kind ? await api('PUT', '/api/admin/screens/' + id + '/hold', h) : await api('DELETE', '/api/admin/screens/' + id + '/hold');
      }
      edit(F.screens.some(function (x) { return x.id === id; }) ? id : 0);
      draw();
    }, 'primary'));
    bar.appendChild(button('Close', function () { edit(0); }));
    bar.appendChild(button('Delete screen', async function () {
      if (!(await relayUI.confirm('Remove ' + s.name + ' from Relay? It comes back by itself the next time it opens a link or checks in.', { danger: true }))) return;
      F = await api('DELETE', '/api/admin/screens/' + s.id);
      edit(0);
    }, 'danger'));
    box.appendChild(el('h3', '', s.name));
    box.appendChild(form);
    box.appendChild(bar);
    draw();
    box.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  }

  /* ---------------------------------------------------------------- places */
  async function addPlace() {
    // With several buildings a new place goes in the one chosen in the filter, else the first.
    const building = several() ? Number($('scBuilding').value) || B.buildings[0].id : 0;
    const where = building ? ' in ' + B.buildings.filter(function (b) { return b.id === building; })[0].name : '';
    const name = await relayUI.ask('Name this place' + where + ' (Foyer, Stage, Kids)');
    if (!name) return;
    F = await api('POST', '/api/admin/places', building ? { name: name, building_id: building } : { name: name });
    draw();
  }

  async function renamePlace(p) {
    const name = await relayUI.ask('Rename this place', p.name);
    if (!name || name === p.name) return;
    F = await api('PUT', '/api/admin/places/' + p.id, { name: name });
    draw();
  }

  async function deletePlace(p) {
    if (!(await relayUI.confirm('Delete ' + p.name + '? Its screens stay, with no place.', { danger: true }))) return;
    F = await api('DELETE', '/api/admin/places/' + p.id);
    draw();
  }

  /* ---------------------------------------------------------------- loading */
  async function send(method, path, body) {
    F = await api(method, path, body);
    draw();
  }

  /* ---------------------------------------------------------------- the church and its buildings (#1028) */
  // The church's name is always here. Buildings are drawn only once there is more than one: until then a place has no building to show.
  const canChurch = relayUI.can('settings.manage');
  let B = null;          // GET /api/admin/buildings: the church and its buildings
  let moving = 0;        // the id of the building being removed, while its form is open
  const several = function () { return !!(B && B.several); };
  let churchDrawn = '';   // what the church box was last drawn from, so a refresh leaves typed text alone

  async function churchSend(method, path, body) {
    B = await api(method, path, body);
    F = await api('GET', '/api/admin/screens');
    drawChurch();
    draw();
  }

  function drawChurch() {
    const box = $('scChurch');
    box.textContent = '';
    if (!B) return;
    churchDrawn = JSON.stringify(B);
    const name = el('input', 'sm'); name.value = B.organization.name; name.maxLength = B.limits.name; name.disabled = !canChurch;
    const row = el('div', 'ctl', relayUI.field('Church name', name));
    if (canChurch) {
      row.appendChild(button('Save name', function () { return churchSend('PUT', '/api/admin/organization', { name: name.value }); }, 'sm'));
      row.appendChild(button('Add a building', async function () {
        const text = await relayUI.ask('Name this building (Main Sanctuary, Youth Sanctuary, Fellowship Hall)');
        if (text) await churchSend('POST', '/api/admin/buildings', { name: text });
      }, 'sm'));
    }
    box.appendChild(row);
    if (!B.several) return;
    B.buildings.forEach(function (b) {
      const line = el('div', 'ctl', el('strong', 'grow', b.name),
        el('small', 'muted', plural(b.places, 'place', 'places') + ', ' + plural(b.equipment, 'piece of equipment', 'pieces of equipment')));
      if (canChurch) {
        line.appendChild(button('Rename', async function () {
          const text = await relayUI.ask('Rename this building', b.name);
          if (text && text !== b.name) await churchSend('PUT', '/api/admin/buildings/' + b.id, { name: text });
        }, 'sm'));
        line.appendChild(button('Remove', async function () {
          if (b.places || b.equipment) { moving = b.id; return drawChurch(); }
          if (await relayUI.confirm('Remove ' + b.name + '?', { danger: true })) await churchSend('DELETE', '/api/admin/buildings/' + b.id);
        }, 'sm danger'));
      }
      box.appendChild(line);
      if (moving === b.id) {
        const to = el('select');
        B.buildings.filter(function (x) { return x.id !== b.id; }).forEach(function (x) { const o = el('option', '', x.name); o.value = String(x.id); to.appendChild(o); });
        box.appendChild(el('div', 'ctl', relayUI.field('Move its places and equipment to', to),
          button('Move and remove ' + b.name, async function () { moving = 0; await churchSend('DELETE', '/api/admin/buildings/' + b.id + '?move_to=' + to.value); }, 'sm danger'),
          button('Keep it', function () { moving = 0; drawChurch(); }, 'sm')));
      }
    });
  }

  // The toolbar's building filter: shown only with several buildings, and the building a new place goes in.
  function drawBuildingFilter() {
    const sel = $('scBuilding');
    const had = sel.value;
    sel.textContent = '';
    sel.hidden = !several();
    if (!several()) { sel.value = ''; return; }
    const all = el('option', '', 'All buildings'); all.value = ''; sel.appendChild(all);
    B.buildings.forEach(function (b) { const o = el('option', '', b.name); o.value = String(b.id); sel.appendChild(o); });
    sel.value = B.buildings.some(function (b) { return String(b.id) === had; }) ? had : '';
  }

  async function load() {
    try {
      F = await api('GET', '/api/admin/screens');
      B = await api('GET', '/api/admin/buildings');
      showError('');
      if (JSON.stringify(B) !== churchDrawn && !$('scChurch').contains(document.activeElement)) drawChurch();
      if (document.activeElement !== $('scBuilding')) drawBuildingFilter();
      draw();   // the open form is a separate card, so it keeps what is typed in it while the tiles move
    } catch (e) { showError(e.message); }
  }

  function tick() {
    clearTimeout(timer);
    if (relayUI.shown(page)) load();
    timer = setTimeout(tick, POLL_MS);
  }

  if (canManage) $('scAddPlace').addEventListener('click', function () { addPlace().catch(function (e) { showError(e.message); }); });
  else $('scAddPlace').hidden = true;
  page.addEventListener('relay:tab', load);
  tick();
})();
