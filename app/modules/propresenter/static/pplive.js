/* The slide view and lobby announcements pages (#138 stage 7), inside the admin page: the live and next slide
   as pictures with the countdown and video progress (slideview.js), and the lobby rotation's controls. Runs
   inside the admin page, so every call carries the admin session. Everything from the server is set as text. */
(function () {
  const $ = function (id) { return document.getElementById(id); };
  if (!$('page-pplive')) return;
  const BASE = '/api/admin/propresenter';
  // What this user may do here. Without the admin page's relayCan the server still refuses, so assume yes.
  const can = relayUI.can;
  let view = null, body = null, filled = false, timer = null, busy = false, actionErr = '';

  const h = relayUI.el;
  const request = relayUI.client({ cache: 'no-store', status: true });
  function call(path) { return request('GET', path); }
  function post(path, payload) { return request('POST', BASE + path, payload || {}); }
  function pageOpen() { return !$('page-pplive').hidden; }
  const say = relayUI.say;

  function flatten(items, out) {
    (items || []).forEach(function (p) {
      if (p.type === 'playlist') out.push(p);
      flatten(p.children, out);
    });
    return out;
  }
  // Which of ProPresenter's lists were read: one that failed is asked for again at the next poll.
  let listed = { playlists: false, timers: false };

  function choices(sel, none, rows, saved) {
    const chosen = sel.dataset.filled ? sel.value : (saved || '');
    sel.textContent = '';
    [{ uuid: '', name: none }].concat(rows || []).forEach(function (p) { const o = h('option', '', p.name); o.value = p.uuid; sel.appendChild(o); });
    // A saved choice that ProPresenter no longer lists is kept visible rather than silently dropped.
    if (chosen && !(rows || []).some(function (p) { return p.uuid === chosen; })) {
      const o = h('option', '', rows ? 'Saved choice (not found in ProPresenter)' : 'Saved choice');
      o.value = chosen;
      sel.appendChild(o);
    }
    sel.value = chosen;
    sel.dataset.filled = rows ? '1' : '';
  }

  async function fill() {
    const settings = (body && body.settings) || {};
    const lobby = settings.lobby || {}, view_ = settings.view || {}, sg = settings.signage || {};
    if (!filled) {
      $('lbInterval').value = lobby.interval_s || 8;
      $('lbLoop').checked = lobby.loop !== false;
      $('svPublic').checked = !!view_.public;
      listed = { playlists: false, timers: false };
      ['lbPlaylist', 'ppSgPlaylist', 'svTimer'].forEach(function (id) { $(id).dataset.filled = ''; });
      filled = true;
    }
    // Asked only while ProPresenter answers: with none set up, both reads can only fail.
    const up = !!(body && body.state && body.state.connected);
    if (!listed.playlists) {
      let pl = null;
      if (up) try { pl = flatten((await call(BASE + '/playlists')).playlists, []); } catch (e) { /* ProPresenter not answering */ }
      choices($('lbPlaylist'), 'Choose a playlist', pl, lobby.playlist);
      choices($('ppSgPlaylist'), 'Choose a playlist', pl, sg.playlist);
      listed.playlists = !!pl;
    }
    if (!listed.timers) {
      let timers = null;
      if (up) try { timers = (await call(BASE + '/timers')).timers || []; } catch (e) { /* the same */ }
      choices($('svTimer'), 'No countdown', timers, view_.timer);
      listed.timers = !!timers;
    }
  }

  function renderLobby(l) {
    const box = $('lbState');
    box.textContent = '';
    let line;
    if (l.finished) line = 'Finished: the last slide is still up.';
    else if (!l.running) line = 'Not running.';
    else if (l.waiting) line = 'Waiting for ProPresenter to come back. Nothing is changed meanwhile.';
    else if (l.paused === 'operator') line = 'Paused: something else is on the announcements layer. It carries on when you clear that.';
    else if (l.paused === 'cleared') line = 'Paused: announcements were cleared. Press Resume to start again, or Stop.';
    else line = 'Running: ' + l.item + ' (item ' + l.item_number + ' of ' + l.item_count + ', slide ' + l.cue + ').'
      + (l.next_in_s !== null ? ' Next step in ' + Math.ceil(l.next_in_s) + ' s.' : '');
    box.appendChild(h('div', 't' + (l.running ? '' : ' muted'), line));
    $('lbSum').textContent = l.running ? (l.paused ? 'paused' : 'running') : '';
    // Start, Resume and Stop run ProPresenter (propresenter.control); the playlist, time and loop are setup (.manage).
    const on = l.connected && !l.view_only && can('propresenter.control');
    const manage = can('propresenter.manage');
    ['lbPlaylist', 'lbInterval', 'lbLoop', 'svTimer', 'svPublic'].forEach(function (id) { $(id).disabled = !manage; });
    $('lbSave').hidden = !manage;
    $('svSave').hidden = !manage;
    const note = $('svAccessNote');
    note.hidden = manage;
    note.textContent = manage ? '' : can('propresenter.control')
      ? 'You can run the rotation but not change its settings.' : 'You can view this page but not change it.';
    $('lbStart').disabled = !on || !$('lbPlaylist').value;
    $('lbStart').textContent = l.running ? 'Restart' : 'Start';
    $('lbResume').hidden = !(l.running && l.paused);
    $('lbResume').disabled = !on;
    $('lbStop').disabled = !l.running || !can('propresenter.control');
    $('lbStopClear').disabled = !on;
    $('lbMsg').textContent = l.view_only ? 'View-only mode is on, so the rotation cannot change anything in ProPresenter.' : '';
    say('lbErr', actionErr || l.error, true, { hide: true });
  }

  function renderSignage(g) {
    const box = $('ppSgState');
    box.textContent = '';
    let line;
    if (!g.enabled) line = 'Off.';
    else if (g.error) line = g.error;
    else if (!g.synced_at) line = 'Waiting for the first copy.';
    else line = g.slides + ' slide' + (g.slides === 1 ? '' : 's') + ' in the signage playlist "' + g.playlist_name + '", copied '
      + new Date(g.synced_at * 1000).toLocaleTimeString() + '.';
    box.appendChild(h('div', 't' + (g.enabled && !g.error ? '' : ' muted'), line));
    $('ppSgSum').textContent = g.enabled ? (g.error ? 'needs attention' : 'on') : '';
    const manage = can('propresenter.manage');
    ['ppSgPlaylist', 'ppSgOn'].forEach(function (id) { if (document.activeElement !== $(id)) $(id).disabled = !manage; });
    $('ppSgSave').hidden = !manage;
    $('ppSgSync').hidden = !manage;
    $('ppSgSync').disabled = !g.enabled;
    // A tick not yet saved stays as it was left.
    if (!$('ppSgOn').dataset.edited) $('ppSgOn').checked = !!g.enabled;
  }

  async function poll() {
    clearTimeout(timer);
    if (pageOpen()) {
      try {
        body = await call(BASE);
        await fill();
        renderLobby(body.lobby || {});
        renderSignage(body.signage || {});
        const settings = body.settings || {};
        [['jobSv', (settings.view || {}).public ? 'Public' : 'Admin only', !!(settings.view || {}).public],
          ['jobLb', $('lbSum').textContent || 'Off', $('lbSum').textContent === 'running'],
          ['jobSg', $('ppSgSum').textContent || 'Off', $('ppSgSum').textContent === 'on']].forEach(function (r) {
          $(r[0]).textContent = r[1];
          $(r[0]).classList.toggle('ok', r[2]);
          $(r[0]).classList.toggle('muted', !r[2]);
        });
        const s = body.state || {};
        $('svSum').textContent = !s.configured ? 'not set up' : !s.connected ? 'waiting for ProPresenter' : '';
      } catch (e) { say('lbErr', e.message, true, { hide: true }); }
    }
    timer = setTimeout(poll, pageOpen() ? 1000 : 4000);
  }
  async function run(fn) {
    if (busy) return;
    busy = true;
    actionErr = '';
    try { await fn(); } catch (e) { actionErr = e.message; }
    busy = false;
    poll();
  }
  async function save(id, payload) {
    say(id, '');
    try {
      body = await post('', payload);
      say(id, 'Saved.');
    } catch (e) { say(id, e.message, true); }
    poll();
  }

  $('lbSave').addEventListener('click', function () {
    save('lbMsg', { lobby: { playlist: $('lbPlaylist').value, interval_s: Number($('lbInterval').value), loop: $('lbLoop').checked } });
  });
  $('ppSgOn').addEventListener('change', function () { $('ppSgOn').dataset.edited = '1'; });
  $('ppSgSave').addEventListener('click', function () {
    delete $('ppSgOn').dataset.edited;
    save('ppSgMsg', { signage: { enabled: $('ppSgOn').checked, playlist: $('ppSgPlaylist').value } });
  });
  $('ppSgSync').addEventListener('click', function () {
    run(async function () { body = await post('/signage/sync'); say('ppSgMsg', 'Copied.'); });
  });
  $('svSave').addEventListener('click', function () {
    save('svMsg', { view: { timer: $('svTimer').value, public: $('svPublic').checked } });
  });
  // Start uses what is on screen: it saves the playlist, time and loop first, so there is no unsaved choice.
  $('lbStart').addEventListener('click', function () {
    run(async function () {
      // Whoever may not change the settings starts the rotation with the ones already saved.
      if (can('propresenter.manage')) {
        body = await post('', { lobby: { playlist: $('lbPlaylist').value, interval_s: Number($('lbInterval').value), loop: $('lbLoop').checked } });
      }
      await post('/lobby/start');
    });
  });
  $('lbResume').addEventListener('click', function () { run(function () { return post('/lobby/resume'); }); });
  $('lbStop').addEventListener('click', function () { run(function () { return post('/lobby/stop', { clear: false }); }); });
  $('lbStopClear').addEventListener('click', function () { run(function () { return post('/lobby/stop', { clear: true }); }); });
  // The three tiles at the top jump to their section; a button, not a link, so the page's address stays put.
  document.querySelectorAll('.ppjobtile').forEach(function (t) {
    t.addEventListener('click', function () { $(t.dataset.job).dispatchEvent(new Event('relay:reveal', { bubbles: true })); $(t.dataset.job).scrollIntoView({ behavior: 'smooth', block: 'start' }); });
  });
  window.addEventListener('hashchange', function () { if (pageOpen()) { filled = false; poll(); } });
  view = window.RelaySlideView.create($('svRoot'), { base: BASE + '/live', active: pageOpen });
  poll();
})();
