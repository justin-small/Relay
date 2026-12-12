/* The Cameras admin page (#455): the saved cameras, adding one by address or ONVIF, and watching one. The picture is the camera's
   H.264 in fragmented MP4, fed to the browser's Media Source. Loaded by admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-cameras')) return;
  const $ = R.$;
  const manage = relayUI.can('cameras.manage');
  const showError = relayUI.note('camErr');
  const button = relayUI.buttons(showError);
  let editing = '';
  let watching = null;

  function stop() {
    if (!watching) return;
    watching.abort.abort();
    watching = null;
    $('camVideo').removeAttribute('src');
    $('camVideo').load();
    $('camView').hidden = true;
  }

  function once(target, name) {
    return new Promise(function (done) { target.addEventListener(name, done, { once: true }); });
  }

  /* Feeds the response into the video until the camera or the person stops, keeping it near live. */
  async function play(id, signal) {
    const video = $('camVideo');
    const Source = window.ManagedMediaSource || window.MediaSource;
    if (!Source) throw new Error('This browser cannot play the camera. Use a current Chrome, Edge, Firefox or Safari.');
    const res = await fetch('/cameras/stream/' + encodeURIComponent(id), { signal: signal, credentials: 'same-origin' });
    if (!res.ok) {
      const body = await res.json().catch(function () { return {}; });
      throw new Error(body.detail || 'The camera could not be opened.');
    }
    const type = 'video/mp4; codecs="' + res.headers.get('x-codec') + '"';
    if (!Source.isTypeSupported(type)) throw new Error('This browser cannot play this camera\'s video. Set the camera to H.264.');
    const source = new Source();
    const url = URL.createObjectURL(source);
    video.disableRemotePlayback = true;
    video.src = url;
    await once(source, 'sourceopen');
    URL.revokeObjectURL(url);
    const buffer = source.addSourceBuffer(type);
    const reader = res.body.getReader();
    $('camViewNote').textContent = '';
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) return;
      buffer.appendBuffer(chunk.value);
      await once(buffer, 'updateend');
      const ranges = buffer.buffered;
      if (!ranges.length) continue;
      const end = ranges.end(ranges.length - 1);
      if (video.currentTime < ranges.start(0) || end - video.currentTime > 3) video.currentTime = Math.max(ranges.start(0), end - 0.5);
      if (end - ranges.start(0) > 30) {
        buffer.remove(0, end - 10);
        await once(buffer, 'updateend');
      }
    }
  }

  async function watch(camera) {
    stop();
    const mine = { abort: new AbortController() };
    watching = mine;
    $('camView').hidden = false;
    $('camViewName').textContent = camera.name;
    $('camViewNote').textContent = 'Connecting…';
    $('camView').scrollIntoView({ block: 'nearest' });
    try {
      await play(camera.id, mine.abort.signal);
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
    $('camPass').value = '';
    $('camPass').placeholder = camera && camera.has_password ? 'Saved. Leave empty to keep it.' : '';
    $('camSave').textContent = camera ? 'Save changes' : 'Add camera';
    $('camCancel').hidden = !camera;
  }

  function typed() {
    const out = { name: $('camName').value, url: $('camUrl').value, username: $('camUser').value };
    if ($('camPass').value || !editing) out.password = $('camPass').value;
    return out;
  }

  function row(c) {
    const state = { idle: ['Not being watched', 'off'], connecting: ['Connecting', 'warn'], playing: ['Playing', 'ok'], failed: [c.detail, 'off'] }[c.state];
    const actions = [button('Watch', function () { watch(c); })];
    if (manage) {
      actions.push(button('Edit', function () { form(c); $('camName').focus(); }));
      actions.push(button('Remove', async function () {
        if (!await relayUI.confirm('Remove ' + c.name + '?')) return;
        draw(await relayUI.api('DELETE', '/api/admin/cameras/' + encodeURIComponent(c.id)));
      }));
    }
    return relayUI.el('div', { class: 'ctl' }, relayUI.el('strong', null, c.name), relayUI.pill(state[0], state[1]), actions);
  }

  let last = '';
  function draw(s) {
    last = JSON.stringify(s);
    $('camSum').textContent = s.problem ? 'problem' : s.cameras.length + (s.cameras.length === 1 ? ' camera' : ' cameras');
    showError(s.problem);
    $('camList').replaceChildren();
    if (!s.cameras.length) $('camList').append(relayUI.el('p', { class: 'note' }, 'No cameras yet.'));
    s.cameras.forEach(function (c) { $('camList').append(row(c)); });
    $('camAdd').hidden = !manage;
  }

  async function refresh() {
    try {
      const s = await relayUI.api('GET', '/api/admin/cameras');
      if (JSON.stringify(s) !== last) draw(s);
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
  act('camCancel', function () { form(null); });
  act('camSave', async function () {
    const s = editing
      ? await relayUI.api('PUT', '/api/admin/cameras/' + encodeURIComponent(editing), typed())
      : await relayUI.api('POST', '/api/admin/cameras', typed());
    form(null);
    draw(s);
  });
  act('camFind', async function () {
    $('camFound').textContent = 'Searching…';
    const found = (await relayUI.api('POST', '/api/admin/cameras/discover', {})).found;
    $('camFound').replaceChildren();
    if (!found.length) $('camFound').textContent = 'No ONVIF cameras answered. Add one by its RTSP address instead.';
    found.forEach(function (address) {
      $('camFound').append(relayUI.el('div', { class: 'ctl' }, relayUI.el('span', null, address), button('Add', async function () {
        draw(await relayUI.api('POST', '/api/admin/cameras/onvif', {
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
