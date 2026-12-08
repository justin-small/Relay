/* The Panel buttons admin page (#223): the buttons a caption panel shows. Loaded by admin.html only while the module is
   on. Tells the Panels page there are buttons to offer through RelayAdmin.panelHooks. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-buttonsurface')) return;
  const $ = R.$;
  const ui = window.relayUI;
  const el = ui.el;
  const api = ui.client({ cache: 'no-store', session: true });
  const MAX = 12;
  const COLOURS = [['', 'Plain'], ['green', 'Green'], ['amber', 'Amber'], ['red', 'Red'], ['blue', 'Blue']];
  const showError = ui.note('bsErr');
  let rows = [];          // what the form shows
  let saved = 0;          // how many buttons Relay holds
  let dirty = false;

  R.panelHooks.buttonsOn = function () { return saved > 0; };

  function edited() { dirty = true; ui.say('bsMsg', '', false, { plain: true }); }

  function input(row, key, attrs) {
    const n = el('input', attrs);
    n.value = row[key] === undefined ? '' : row[key];
    n.addEventListener('input', function () {
      row[key] = n.type === 'number' ? (n.value === '' ? null : Number(n.value)) : n.value;
      edited();
    });
    return n;
  }

  function select(row, key, options, onChange) {
    const n = el('select');
    options.forEach(function (o) {
      const opt = el('option', '', o[1]);
      opt.value = o[0];
      n.appendChild(opt);
    });
    n.value = row[key] || '';
    n.addEventListener('change', function () { row[key] = n.value; edited(); if (onChange) onChange(); });
    return n;
  }

  function draw() {
    const manage = ui.can('button_surface.manage');
    const list = $('bsList');
    list.textContent = '';
    rows.forEach(function (row, i) {
      const id = 'bs' + i;
      const line = el('div', 'row',
        ui.field('Name', input(row, 'label', { maxLength: 24 }), id + 'label'),
        ui.field('Colour', select(row, 'colour', COLOURS), id + 'colour'),
        ui.field('Does', select(row, 'type', [['companion', 'Presses Companion'], ['webhook', 'Calls a webhook']], draw), id + 'type'));
      if (row.type === 'webhook') {
        line.appendChild(ui.field('Address', input(row, 'url', { placeholder: 'https://…', maxLength: 500, spellcheck: false }), id + 'url'));
      } else {
        [['page', 'Page', 1], ['row', 'Row', 0], ['column', 'Column', 0]].forEach(function (f) {
          line.appendChild(ui.field(f[1], input(row, f[0], { type: 'number', min: f[2] }), id + f[0]));
        });
      }
      const tools = el('div', 'ctl',
        ui.button('Move up', function () { rows.splice(i - 1, 0, rows.splice(i, 1)[0]); edited(); draw(); }, 'sm quiet'),
        ui.button('Remove', function () { rows.splice(i, 1); edited(); draw(); }, 'sm danger'),
        ui.button('Press now', async function () {
          if (dirty || !row.id) throw new Error('Save first.');
          const r = await api('POST', '/api/admin/button-surface/press/' + encodeURIComponent(row.id));
          if (!r.ok) throw new Error(r.detail);
          ui.say('bsMsg', r.detail, false, { plain: true });
        }, { cls: 'sm', error: showError }));
      tools.firstChild.disabled = i === 0;
      list.appendChild(line);
      list.appendChild(tools);
      if (!manage) list.querySelectorAll('input, select, button').forEach(function (n) { n.disabled = true; });
    });
    $('bsNone').hidden = rows.length > 0;
    $('bsCompanion').disabled = $('bsSave').disabled = !manage;
    $('bsAdd').disabled = !manage || rows.length >= MAX;
  }

  function fill(cfg) {
    rows = (cfg.buttons || []).map(function (b) { return Object.assign({}, b); });
    saved = rows.length;
    dirty = false;
    $('bsCompanion').value = cfg.companion || '';
    $('bsSum').textContent = saved ? saved + (saved === 1 ? ' button' : ' buttons') : '';
    showError(cfg.last_error);
    draw();
  }

  async function refresh() {
    if (dirty) return;   // a half-typed button is not thrown away
    try { fill(await api('GET', '/api/admin/button-surface')); } catch (e) { /* the page keeps what it had */ }
  }

  $('bsCompanion').addEventListener('input', edited);
  $('bsAdd').addEventListener('click', function () {
    rows.push({ label: '', colour: '', type: 'companion', page: 1, row: 0, column: 0 });
    edited();
    draw();
  });
  $('bsSave').addEventListener('click', async function () {
    showError('');
    try {
      fill(await api('POST', '/api/admin/button-surface', { companion: $('bsCompanion').value.trim(), buttons: rows }));
      ui.say('bsMsg', 'Saved', false, { plain: true });
    } catch (e) { showError(e.message); }
  });

  document.addEventListener('relay:config', refresh);
  refresh();
})();
