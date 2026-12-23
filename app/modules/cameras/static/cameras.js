/* The Cameras admin page (#455): the saved cameras, adding one by address or ONVIF, watching one (player.js) and its share link.
   Loaded by admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-cameras')) return;
  const $ = R.$;
  const manage = relayUI.can('cameras.manage');
  const showError = relayUI.note('camErr');
  const button = relayUI.buttons(showError);
  let editing = '';
  let watching = null;

  function path(camera, more) { return '/api/admin/cameras/' + encodeURIComponent(camera.id) + (more || ''); }

  /* PTZ controls for the camera being watched. `override` lasts until another camera is chosen. */
  const control = relayUI.can('cameras.control');
  let moving = null, override = false;

  function ptzNote(text) { $('camPtzNote').textContent = text || ''; }

  /* True when the camera took it. A `repeat` of a held move never stops to ask. */
  async function command(camera, body, repeat) {
    try {
      const reply = await relayUI.api('POST', path(camera, '/ptz'), Object.assign({ override: override }, body));
      ptzNote(reply.warning);
      return true;
    } catch (e) {
      if (repeat || override || body.action === 'stop' || !/on Program/.test(e.message)) { ptzNote(e.message); return; }
      if (!await relayUI.confirm(e.message + ' Move it anyway?')) return;
      override = true;
      if (body.action === 'recall') await command(camera, body);
      else ptzNote('Override is on for this camera. Press the button again to move it.');
    }
  }

  /* A button that moves the camera for as long as it is held. The server ends a move it has not heard again for five seconds,
     so it is sent again every two. */
  function hold(label, pan, tilt, zoom) {
    const b = relayUI.el('button', { type: 'button' }, label);
    let down = false, again = null, sending = false;
    async function move(camera, repeat) {
      if (sending) return;
      sending = true;
      const taken = await command(camera, { action: 'move', pan: pan, tilt: tilt, zoom: zoom }, repeat);
      sending = false;
      if (!taken) clearInterval(again);
    }
    function start() {
      if (down || !moving) return;
      down = true;
      const camera = moving;
      move(camera, false);
      again = setInterval(function () {
        if (moving === camera) move(camera, true);
        else clearInterval(again);
      }, 2000);
    }
    function end() {
      clearInterval(again);
      if (!down || !moving) return;
      down = false;
      command(moving, { action: 'stop' });
    }
    b.addEventListener('pointerdown', start);
    ['pointerup', 'pointerleave', 'pointercancel', 'blur', 'keyup'].forEach(function (name) { b.addEventListener(name, end); });
    b.addEventListener('keydown', function (e) { if (!e.repeat && (e.key === 'Enter' || e.key === ' ')) start(); });
    return b;
  }

  function drawPtz(camera) {
    moving = camera && camera.ptz && control ? camera : null;
    $('camPtz').hidden = !moving;
    if (!moving) return;
    $('camMoves').replaceChildren(hold('Left', -0.5, 0, 0), hold('Right', 0.5, 0, 0), hold('Up', 0, 0.5, 0), hold('Down', 0, -0.5, 0),
      hold('Zoom in', 0, 0, 0.5), hold('Zoom out', 0, 0, -0.5));
    $('camPresets').replaceChildren(...camera.presets.map(function (p) {
      return button(p.number + '. ' + p.name, function () { return command(camera, { action: 'recall', preset: p.number }); });
    }));
    $('camPresetEdit').hidden = !manage;
    $('camPresetImport').hidden = camera.ptz !== 'onvif';
  }

  /* Saves, removes or imports presets, then redraws from what the server now has. */
  async function presets(method, more, body) {
    if (!moving) return;
    const id = moving.id;
    const s = await relayUI.api(method, path(moving, '/presets' + more), body);
    await show(s);
    drawPtz(s.cameras.find(function (c) { return c.id === id; }));
  }

  function stop() {
    override = false;
    drawPtz(null);
    ptzNote('');
    if (!watching) return;
    watching.abort.abort();
    watching = null;
    $('camVideo').removeAttribute('src');
    $('camVideo').load();
    $('camView').hidden = true;
  }

  async function watch(camera) {
    stop();
    const mine = { abort: new AbortController() };
    watching = mine;
    $('camView').hidden = false;
    $('camViewName').textContent = camera.name;
    $('camViewNote').textContent = 'Connecting…';
    $('camVideo').hidden = !camera.url;
    drawPtz(camera);
    $('camView').scrollIntoView({ block: 'nearest' });
    if (!camera.url) {
      $('camViewNote').textContent = 'This camera has no video address. Its picture is on the NDI page.';
      return;
    }
    try {
      await window.relayCameraPlay($('camVideo'), '/cameras/stream/' + encodeURIComponent(camera.id), mine.abort.signal,
        function () { $('camViewNote').textContent = ''; });
      if (watching === mine) $('camViewNote').textContent = 'The camera stopped. Choose Watch to try again.';
    } catch (e) {
      if (watching === mine) $('camViewNote').textContent = e.message;
    }
  }

  function form(camera) {
    editing = camera ? camera.id : '';
    $('camName').value = camera ? camera.name : '';
    $('camUrl').value = camera ? camera.url : '';
    $('camUser').value = camera ? camera.username : '';
    $('camTally').value = camera && camera.tally ? camera.tally : '';
    $('camPtzKind').value = camera ? camera.ptz : '';
    $('camPtzAddress').value = camera ? camera.ptz_address : '';
    $('camInterlock').value = camera ? camera.interlock : 'block';
    $('camPass').value = '';
    $('camPass').placeholder = camera && camera.has_password ? 'Saved. Leave empty to keep it.' : '';
    $('camSave').textContent = camera ? 'Save changes' : 'Add camera';
    $('camCancel').hidden = !camera;
  }

  function typed() {
    const out = { name: $('camName').value, url: $('camUrl').value, username: $('camUser').value, tally: +$('camTally').value || 0,
      ptz: $('camPtzKind').value, ptz_address: $('camPtzAddress').value, interlock: $('camInterlock').value };
    if ($('camPass').value || !editing) out.password = $('camPass').value;
    return out;
  }

  function row(c, sharePort, links) {
    const state = { idle: ['Not being watched', 'off'], connecting: ['Connecting', 'warn'], playing: ['Playing', 'ok'], failed: [c.detail, 'off'] }[c.state];
    const actions = [button(c.url ? 'Watch' : 'Control', function () { watch(c); })];
    let shared = null;
    if (manage) {
      actions.push(button('Edit', function () { form(c); $('camName').focus(); }));
      actions.push(button(c.shared ? 'Turn share link off' : 'Make a share link', async function () {
        if (c.shared && !await relayUI.confirm('Turn off the share link for ' + c.name + '? Pages and screens using it stop showing it.')) return;
        await show(await relayUI.api(c.shared ? 'DELETE' : 'PUT', path(c, '/share')));
      }));
      actions.push(button('Remove', async function () {
        if (!await relayUI.confirm('Remove ' + c.name + '?')) return;
        await show(await relayUI.api('DELETE', path(c)));
      }));
      if (links[c.id]) {
        const url = 'http://' + location.hostname + ':' + sharePort + links[c.id];
        const embed = '<iframe src="' + url + '" width="640" height="360" allow="autoplay"></iframe>';
        shared = relayUI.el('div', null,
          relayUI.field('Share link', relayUI.el('input', { readonly: '', value: url })),
          relayUI.field('To embed it in a web page', relayUI.el('input', { readonly: '', value: embed })));
      }
    }
    return relayUI.el('div', null, relayUI.el('div', { class: 'ctl' }, relayUI.el('strong', null, c.name), relayUI.pill(state[0], state[1]), actions), shared);
  }

  let last = '';
  /* Draws the list, asking for the share links (kept from people who only watch) when it changed. */
  async function show(s) {
    const now = JSON.stringify(s);
    if (now === last) return;
    const links = manage && s.cameras.some(function (c) { return c.shared; }) ? (await relayUI.api('GET', '/api/admin/cameras/shares')).links : {};
    last = now;
    draw(s, links);
  }

  function draw(s, links) {
    $('camSum').textContent = s.problem ? 'problem' : s.cameras.length + (s.cameras.length === 1 ? ' camera' : ' cameras');
    showError(s.problem);
    $('camList').replaceChildren();
    if (!s.cameras.length) $('camList').append(relayUI.el('p', { class: 'note' }, 'No cameras yet.'));
    s.cameras.forEach(function (c) { $('camList').append(row(c, s.share_port, links)); });
    $('camAdd').hidden = !manage;
  }

  async function refresh() {
    try {
      await show(await relayUI.api('GET', '/api/admin/cameras'));
    } catch (e) { /* the page keeps what it shows */ }
  }

  function act(id, fn) {
    $(id).onclick = async function () {
      showError('');
      $(id).disabled = true;
      try { await fn(); } catch (e) { showError(e.message); }
      $(id).disabled = false;
    };
  }

  act('camStop', stop);
  act('camPresetSave', function () {
    return presets('PUT', '', { number: +$('camPresetNumber').value, name: $('camPresetName').value });
  });
  act('camPresetForget', function () { return presets('DELETE', '/' + (+$('camPresetNumber').value || 0)); });
  act('camPresetImport', function () { return presets('POST', '/import', {}); });
  act('camCancel', function () { form(null); });
  act('camSave', async function () {
    const s = editing
      ? await relayUI.api('PUT', '/api/admin/cameras/' + encodeURIComponent(editing), typed())
      : await relayUI.api('POST', '/api/admin/cameras', typed());
    form(null);
    await show(s);
  });
  act('camFind', async function () {
    $('camFound').textContent = 'Searching…';
    const found = (await relayUI.api('POST', '/api/admin/cameras/discover', {})).found;
    $('camFound').replaceChildren();
    if (!found.length) $('camFound').textContent = 'No ONVIF cameras answered. Add one by its video address instead.';
    found.forEach(function (address) {
      $('camFound').append(relayUI.el('div', { class: 'ctl' }, relayUI.el('span', null, address), button('Add', async function () {
        await show(await relayUI.api('POST', '/api/admin/cameras/onvif', {
          address: address, name: $('camName').value, username: $('camUser').value, password: $('camPass').value }));
        form(null);
      })));
    });
  });

  refresh();
  setInterval(function () {
    const page = document.getElementById('page-cameras');
    if (page.hidden) stop();
    else if (!document.hidden) refresh();
  }, 2000);
})();
