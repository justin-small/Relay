/* The Tally Arbiter admin page (#244): the server's address, its connection and the cameras it serves. Loaded by
   admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-tallyarbiter')) return;
  const $ = R.$;
  const can = relayUI.can;
  function showError(text) { $('taErr').textContent = text || ''; $('taErr').hidden = !text; }

  const send = relayUI.api;
  const el = relayUI.el;
  const button = relayUI.buttons(showError);
  const PINS = '/api/admin/tally-arbiter/pins';

  let editing = false;
  function draw(state) {
    if (!editing) { $('taHost').value = state.host; $('taPort').value = state.port; }
    $('taSum').textContent = state.connected ? 'connected' : (state.configured ? 'not connected' : 'not set up');
    $('taStatus').textContent = state.connected ? 'Connected.'
      : (state.configured ? (state.error || 'Connecting…') : 'Enter the server\'s address to begin.');
    const list = $('taList');
    list.textContent = '';
    $('taEmpty').hidden = state.cameras.length > 0;
    state.cameras.forEach(function (c) {
      const row = document.createElement('div');
      row.className = 'lrow';
      const t = document.createElement('span');
      t.textContent = c.n + '. ' + c.name + (c.program ? ' · on program' : (c.preview ? ' · on preview' : ''));
      row.appendChild(t);
      list.appendChild(row);
    });
    const locked = !can('tally_arbiter.manage');
    $('taHost').disabled = $('taPort').disabled = $('taSave').disabled = locked;
    drawPins(state, locked);
  }

  function drawPins(state, locked) {
    $('taPins').replaceChildren.apply($('taPins'), state.pins.map(function (p) {
      const said = p.available ? relayUI.pill('pinned', 'on') : p.available === false ? relayUI.pill('unavailable', 'err') : relayUI.pill('not checked', 'idle');
      const off = button('Unpin', async function () { keep(await send('PUT', PINS, { n: p.n, device: '' })); });
      off.disabled = locked;
      off.setAttribute('aria-label', 'Unpin camera ' + p.n);
      return el('div', 'lrow', el('span', 'grow', p.n + '. ' + (p.name || 'No name'), ' ', el('small', '', 'Device ID ' + p.device)), said, off);
    }));
    $('taNoPins').hidden = state.pins.length > 0;
    // Drawn again only when the devices change, so a choice being made is not lost.
    const pick = $('taDevice'), sig = JSON.stringify(state.devices);
    if (pick.dataset.sig !== sig) {
      const chosen = pick.value;
      pick.dataset.sig = sig;
      pick.replaceChildren.apply(pick, [el('option', { value: '', text: 'Choose a device' })].concat(state.devices.map(function (d) {
        return el('option', { value: d.id, text: d.at + '. ' + (d.name || 'No name') + ' (ID ' + d.id + ')' });
      })));
      pick.value = state.devices.some(function (d) { return d.id === chosen; }) ? chosen : '';
    }
    $('taNumber').disabled = pick.disabled = $('taPin').disabled = locked || !state.devices.length;
  }

  let last = '';
  function keep(state) { last = JSON.stringify(state); draw(state); }
  $('taPin').onclick = async function () {
    showError('');
    // An empty device means unpin to the server, which is the Unpin button's job.
    if (!$('taDevice').value) { showError('Choose a device.'); return; }
    try { keep(await send('PUT', PINS, { n: +$('taNumber').value, device: $('taDevice').value })); } catch (e) { showError(e.message); }
  };
  async function refresh() {
    try {
      const state = await send('GET', '/api/admin/tally-arbiter');
      const sig = JSON.stringify(state);
      if (sig !== last) { last = sig; draw(state); }
    } catch (e) { /* the page keeps what it shows */ }
  }
  $('taHost').oninput = $('taPort').oninput = function () { editing = true; };
  $('taSave').onclick = async function () {
    showError('');
    try {
      const state = await send('PUT', '/api/admin/tally-arbiter/settings',
        { host: $('taHost').value, port: +$('taPort').value || 4455 });
      // Only now: a refused save keeps what was typed.
      editing = false;
      last = JSON.stringify(state); draw(state);
    } catch (e) { showError(e.message); }
  };
  refresh();
  setInterval(function () { if (!document.hidden && !document.getElementById('page-tallyarbiter').hidden) refresh(); }, 2000);
})();
