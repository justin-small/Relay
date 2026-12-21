// The Racks page (#706): racks drawn to scale, from the same gear, ports and cables the Network page shows.
// The layout follows a rack planner: devices on the left, the rack in the middle, the picked device on the right.
(function () {
  'use strict';
  const ui = window.relayUI;
  const page = document.getElementById('page-racks');
  if (!ui || !page) return;
  const $ = (id) => document.getElementById(id);
  const el = ui.el;
  const BASE = '/api/admin/network/racks';
  const manage = ui.can('network.manage');
  const say = ui.note($('rkErr'));

  let data = null;
  let rack = 0;
  let face = 'front';
  let zoom = 1;
  let picked = 0;        // the gear shown on the right
  let armed = null;      // what a click on a unit places: {kind} or {gear}
  let cabling = false;
  let from = 0;          // the first port clicked in cabling mode
  const done = [];
  const undone = [];

  const byId = (list, id) => list.find((x) => x.id === id);
  const current = () => byId(data.racks, rack);
  const inRack = () => data.gear.filter((g) => g.rack === rack && g.unit);
  const cableOf = (port) => data.cables.find((c) => c.a === port || c.b === port);
  const portOwner = (port) => {
    for (const g of data.gear) {
      const p = g.ports.find((x) => x.id === port);
      if (p) return [g, p];
    }
    return [null, null];
  };

  async function send(method, path, body) {
    say('');
    try {
      const got = await ui.api(method, path, body);
      if (got.racks) data = got;
      else await load();
      draw();
      return true;
    } catch (e) {
      say(e.message);
      await load();
      draw();
      return false;
    }
  }

  // A change that can be taken back: how to do it, and how to undo it.
  async function change(forward, back) {
    if (await forward()) {
      done.push({ forward, back });
      undone.length = 0;
      draw();
    }
  }

  const put = (gear, unit, units, to) => send('POST', BASE + '/' + (to || rack) + '/gear', { gear, unit, units });

  function place(what, unit) {
    armed = null;
    if (what.kind) {
      send('POST', BASE + '/' + rack + '/gear', { kind: what.kind, unit });
      return;
    }
    const g = byId(data.gear, what.gear);
    if (!g) return;
    const was = { rack: g.rack, unit: g.unit };
    const to = rack;
    change(() => put(g.id, unit, g.units, to),
      () => (was.rack && was.unit ? put(g.id, was.unit, g.units, was.rack) : put(g.id, null, g.units, to)));
  }

  function cable(port) {
    if (!from) { from = port; draw(); return; }
    const a = from;
    from = 0;
    if (a === port) { draw(); return; }
    if (cableOf(a) || cableOf(port)) { say('A port takes one cable here. Remove it first.'); draw(); return; }
    const add = () => send('POST', '/api/admin/network/cables', { a: 'port:relay:' + a, b: 'port:relay:' + port });
    change(add, () => {
      const c = cableOf(a);
      return c ? send('DELETE', '/api/admin/network/cables/' + c.id) : Promise.resolve(true);
    });
  }

  function uncable(c) {
    const a = 'port:relay:' + c.a;
    const b = 'port:relay:' + c.b;
    change(() => {
      const now = cableOf(c.a);
      return now ? send('DELETE', '/api/admin/network/cables/' + now.id) : Promise.resolve(true);
    }, () => send('POST', '/api/admin/network/cables', { a, b, note: c.note }));
  }

  function dragged(node, what) {
    if (!manage) return node;
    node.draggable = true;
    node.addEventListener('dragstart', (e) => e.dataTransfer.setData('text/plain', JSON.stringify(what)));
    return node;
  }

  function dropInto(node, unit) {
    node.addEventListener('dragover', (e) => e.preventDefault());
    node.addEventListener('drop', (e) => {
      e.preventDefault();
      let what = null;
      try { what = JSON.parse(e.dataTransfer.getData('text/plain')); } catch (_) { return; }
      place(what, unit);
    });
    node.addEventListener('click', () => { if (armed) place(armed, unit); });
  }

  // Manual gear has no reported model. Keep personal artwork separate from
  // shared inventory, the rack's unit count and the real port definitions.
  const chosenArt = new Map();
  const artKey = id => 'relay.rack.art.' + window.RELAY_ME?.user?.id + '.' + id;
  function illustration(g) {
    if (!chosenArt.has(g.id)) {
      let name;
      try { name = localStorage.getItem(artKey(g.id)); } catch { /* storage disabled */ }
      chosenArt.set(g.id, name && ui.deviceModels().includes(name) ? name : '');
    }
    return ui.deviceFace(chosenArt.get(g.id), g.model, g.name);
  }

  function artField(g) {
    const models = ui.deviceModels();
    if (!models.length) return null;
    const select = el('select', {}, el('option', { value: '' }, 'Automatic'));
    for (const model of models) select.appendChild(el('option', { value: model }, model));
    select.value = chosenArt.get(g.id) || '';
    select.onchange = () => {
      const value = select.value;
      if (value && !models.includes(value)) return;
      chosenArt.set(g.id, value);
      try {
        if (value) localStorage.setItem(artKey(g.id), value);
        else localStorage.removeItem(artKey(g.id));
      } catch { /* keep the choice for this session */ }
      frame();
      library();
      preview.replaceChildren();
      const img = illustration(g);
      if (img) preview.append(img);
    };
    const preview = el('div', 'rk-preview', illustration(g));
    return el('div', 'rk-art', preview, ui.field('Illustration on this browser', select, 'rkModel'));
  }

  function library() {
    const q = $('rkFind').value.trim().toLowerCase();
    const item = (label, small, what, gear) => {
      const on = armed && JSON.stringify(armed) === JSON.stringify(what);
      const b = el('button', { type: 'button', className: 'rk-item', ariaPressed: String(!!on) }, el('span', {}, label), el('small', {}, small));
      const img = gear && illustration(gear);
      if (img) b.prepend(img);
      b.addEventListener('click', () => { armed = on ? null : what; library(); });
      return dragged(b, what);
    };
    const lib = data.library.filter((l) => l.kind.toLowerCase().includes(q)).map((l) => item(l.kind, l.units + 'U', { kind: l.kind }));
    const loose = data.gear.filter((g) => !(g.rack && g.unit) && [g.name, g.model].join(' ').toLowerCase().includes(q)).slice(0, 100)
      .map((g) => item(g.name, g.kind || 'gear', { gear: g.id }, g));
    $('rkLib').replaceChildren(...lib);
    $('rkLoose').replaceChildren(...(loose.length ? loose : [el('p', { className: 'note' }, 'Everything is in a rack.')]));
  }

  function portBox(g, p) {
    const c = cableOf(p.id);
    const mine = c && g.id === picked;
    const cls = 'rk-port' + (c ? ' used' : '') + (mine ? ' link' : '') + (from === p.id ? ' from' : '') + (p.up ? ' up' : '');
    const b = el('button', { type: 'button', className: cls, title: g.name + ' ' + p.shown, ariaLabel: g.name + ' port ' + p.shown + (c ? ', cabled' : ', free') });
    b.addEventListener('click', (e) => {
      e.stopPropagation();
      if (cabling) cable(p.id);
      else { picked = g.id; draw(); }
    });
    return b;
  }

  function frame() {
    const r = current();
    const box = $('rkFrame');
    if (!r) {
      box.replaceChildren(el('p', { className: 'note' }, manage ? 'No racks yet. Make one with New rack.' : 'No racks yet.'));
      $('rkStat').textContent = '';
      return;
    }
    const grid = el('div', { className: 'rk-rack' });
    grid.style.gridTemplateRows = 'repeat(' + r.height + ', var(--rk-u))';
    for (let u = r.height; u >= 1; u -= 1) {
      const row = String(r.height - u + 1);
      const no = el('div', { className: 'rk-no' }, String(u));
      no.style.gridRow = row;
      const slot = el('div', { className: 'rk-slot', ariaLabel: 'Unit ' + u });
      slot.style.gridRow = row;
      if (manage) dropInto(slot, u);
      grid.append(no, slot);
    }
    for (const g of inRack()) {
      const power = (p) => p.kind === 'iec' || p.kind === 'dc';
      const ports = g.ports.filter((p) => (face === 'back' ? power(p) : !power(p)));
      const dev = el('div', { className: 'rk-dev' + (g.id === picked ? ' on' : ''), tabIndex: 0, role: 'group', ariaLabel: g.name },
        el('span', { className: 'rk-name' }, g.name), el('span', { className: 'rk-ports' }, ...ports.map((p) => portBox(g, p))));
      const img = face === 'front' && illustration(g);
      if (img) dev.insertBefore(img, dev.lastChild);
      dev.style.gridRow = (r.height - (g.unit + g.units - 1) + 1) + ' / span ' + g.units;
      const open = () => { picked = g.id; draw(); };
      dev.addEventListener('click', open);
      dev.addEventListener('keydown', (e) => { if (e.target === dev && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); open(); } });
      grid.append(dragged(dev, { gear: g.id }));
    }
    grid.dataset.zoom = String(zoom);
    box.replaceChildren(grid);
    const used = inRack().reduce((n, g) => n + g.units, 0);
    $('rkStat').textContent = used + ' of ' + r.height + ' U used · ' + inRack().length + ' devices';
  }

  function panel() {
    const g = byId(data.gear, picked);
    const side = $('rkSide');
    if (!g || !g.rack || !current()) {
      side.replaceChildren(el('h3', {}, 'Device settings'), el('p', { className: 'note' }, 'Pick a device in the rack.'));
      return;
    }
    const r = byId(data.racks, g.rack);
    const dl = el('dl', { className: 'kv' });
    ui.kv(dl, 'ID', 'gear:relay:' + g.id);
    ui.kv(dl, 'Type', g.kind);
    ui.kv(dl, 'Model', g.model);
    ui.kv(dl, 'Position', g.unit ? 'U' + g.unit + (g.units > 1 ? ' to U' + (g.unit + g.units - 1) : '') : '');
    ui.kv(dl, 'Where', r.place + ' / ' + r.name);
    const size = el('select', { id: 'rkSize', disabled: !manage });
    for (let n = 1; n <= data.max_units; n += 1) size.append(el('option', { value: String(n), selected: n === g.units }, n + 'U'));
    size.addEventListener('change', () => {
      const was = g.units;
      const now = Number(size.value);
      change(() => put(g.id, g.unit, now, g.rack), () => put(g.id, g.unit, was, g.rack));
    });
    const cables = g.ports.map((p) => {
      const c = cableOf(p.id);
      if (!c) return null;
      const [og, op] = portOwner(c.a === p.id ? c.b : c.a);
      const where = og && og.rack ? byId(data.racks, og.rack) : null;
      return el('div', { className: 'rk-cable' },
        el('b', {}, p.shown), el('span', {}, c.label + ' to ' + (og ? og.name + ' ' + op.shown : 'a port')),
        el('small', { className: 'muted' }, where ? where.place + ' / ' + where.name : ''),
        c.reported ? el('small', { className: 'muted' }, 'reported by ' + c.by) : (manage ? ui.button('Remove', () => uncable(c)) : null));
    }).filter(Boolean);
    const acts = [];
    if (manage) {
      acts.push(ui.button('Remove from rack', () => {
        const unit = g.unit;
        const to = g.rack;
        picked = 0;
        change(() => put(g.id, null, g.units, to), () => put(g.id, unit, g.units, to));
      }));
      if (g.manual) {
        acts.push(ui.button('Delete', async () => {
          if (await ui.confirm('Delete ' + g.name + ' and its cables? This cannot be undone.')) {
            picked = 0;
            await send('DELETE', '/api/admin/network/gear/' + g.id);
          }
        }, 'danger'));
      }
    }
    const art = artField(g);
    side.replaceChildren(el('h3', {}, g.name), ...(art ? [art] : []), dl, ui.field('Size', size, 'rkSize'), el('div', { className: 'ctl' }, ...acts),
      el('h4', {}, 'Ports (' + g.ports.length + ')'),
      ...(cables.length ? cables : [el('p', { className: 'note' }, 'No cables. Turn on Cabling mode, then click two ports.')]));
  }

  function draw() {
    if (!data) return;
    if (!current()) rack = data.racks.length ? data.racks[0].id : 0;
    $('rkRack').replaceChildren(...data.racks.map((r) => el('option', { value: String(r.id), selected: r.id === rack }, r.name + ' · ' + r.place)));
    library();
    frame();
    panel();
    if ($('rkUndo')) {
      $('rkUndo').disabled = !done.length;
      $('rkRedo').disabled = !undone.length;
    }
  }

  async function load() {
    try { data = await ui.api('GET', BASE); } catch (e) { say(e.message); }
  }

  async function open() {
    await load();
    draw();
  }

  function form(existing) {
    const box = $('rkForm');
    const name = el('input', { id: 'rkName', maxLength: 40, value: existing ? existing.name : '' });
    const where = el('input', { id: 'rkPlace', maxLength: 40, value: existing ? existing.place : '' });
    where.setAttribute('list', 'rkPlaces');
    const height = el('select', { id: 'rkHeight' }, ...data.heights.map((h) => el('option', { value: String(h), selected: h === (existing ? existing.height : 42) }, h + ' units')));
    box.replaceChildren(
      el('datalist', { id: 'rkPlaces' }, ...data.places.map((p) => el('option', { value: p }))),
      ui.field('Name', name, 'rkName'), ui.field('Location', where, 'rkPlace'), ui.field('Height', height, 'rkHeight'),
      el('div', { className: 'ctl' },
        ui.button(existing ? 'Save rack' : 'Create rack', async () => {
          const body = { id: existing ? existing.id : null, name: name.value, place: where.value, height: Number(height.value) };
          if (await send('POST', BASE, body)) {
            const made = data.racks.find((r) => r.name.toLowerCase() === name.value.trim().toLowerCase());
            if (made) rack = made.id;
            box.hidden = true;
            draw();
          }
        }, 'primary'),
        ui.button('Cancel', () => { box.hidden = true; })));
    box.hidden = false;
    name.focus();
  }

  $('rkRack').addEventListener('change', (e) => { rack = Number(e.target.value); picked = 0; draw(); });
  $('rkFind').addEventListener('input', () => { if (data) library(); });
  $('rkFace').addEventListener('click', (e) => {
    const b = e.target.closest('button');
    if (!b) return;
    face = b.dataset.v;
    $('rkFace').querySelectorAll('button').forEach((x) => x.classList.toggle('on', x === b));
    draw();
  });
  const zoomTo = (z) => { zoom = Math.min(3, Math.max(1, z)); draw(); };
  $('rkIn').addEventListener('click', () => zoomTo(zoom + 1));
  $('rkOut').addEventListener('click', () => zoomTo(zoom - 1));
  $('rkFit').addEventListener('click', () => zoomTo(1));
  if (manage) {
    $('rkNew').addEventListener('click', () => { if (data) form(null); });
    $('rkEdit').addEventListener('click', () => { if (data && current()) form(current()); });
    $('rkDelete').addEventListener('click', async () => {
      const r = data && current();
      if (r && await ui.confirm('Delete ' + r.name + '? Its gear stays in ' + r.place + ', out of any rack.')) await send('DELETE', BASE + '/' + r.id);
    });
    $('rkCabling').addEventListener('click', (e) => {
      cabling = !cabling;
      from = 0;
      e.currentTarget.setAttribute('aria-pressed', String(cabling));
      draw();
    });
    $('rkUndo').addEventListener('click', async () => {
      const step = done.pop();
      if (step && await step.back()) undone.push(step);
      draw();
    });
    $('rkRedo').addEventListener('click', async () => {
      const step = undone.pop();
      if (step && await step.forward()) done.push(step);
      draw();
    });
  }
  window.addEventListener('hashchange', () => { if (location.hash === '#racks') open(); });
  if (location.hash === '#racks') open();
}());
