/* The ProPresenter settings page (a module, #138/#157): the connection, the lyrics and timers switches, slide-note
   tags and the lobby. Loaded by admin.html only while the module is on; uses the admin page's helpers through
   window.RelayAdmin, and tells the Panels page about ProPresenter's timers through RelayAdmin.panelHooks. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-propresenter')) return;
  const $ = R.$, el = R.el, api = R.api, post = R.post, okMsg = R.okMsg, alertMsg = R.alertMsg;
  const clockText = R.clockText, timerPicker = R.timerPicker, timerPickerValue = R.timerPickerValue,
    timerThresholds = R.timerThresholds;
  // What this user may do here. Without the admin page's relayCan the server still refuses, so assume yes.
  const can = relayUI.can;

  /* Everything on this page but the stage message changes the setup, so it is for who holds propresenter.manage;
     the stage message is live control (propresenter.control). Fields are disabled and their buttons hidden for
     anyone else, and again after each render, which rebuilds some of them. */
  function applyAccess() {
    const manage = can('propresenter.manage'), control = can('propresenter.control');
    const page = $('page-propresenter');
    if (!manage) {
      page.querySelectorAll('section:not(#ppStage) input, section:not(#ppStage) select').forEach(function (n) { n.disabled = true; });
      page.querySelectorAll('section:not(#ppStage) button').forEach(function (n) { n.hidden = true; });
    }
    $('ppStageText').disabled = !control;
    if (!control) { $('ppStageSet').hidden = true; $('ppStageClear').hidden = true; }
    const note = $('ppAccessNote');
    note.hidden = manage;
    note.textContent = manage ? '' : control
      ? 'You can change the stage message here but not the setup.' : 'You can view this page but not change it.';
  }

  // A panel's timers form lists ProPresenter's timers and its global thresholds.
  R.panelHooks.timers = function () { return api('/api/admin/propresenter'); };
  // The Alerts page offers "also show on the stage display".
  R.panelHooks.stageDisplay = true;

  /* ---- ProPresenter (#138) ----
     The connection fields are filled from the server once and then left alone while the operator types; the
     status below them is refreshed every couple of seconds while the page is open. */
  let ppSettings = null, ppFilled = false, ppTimer = null;
  let ppComps = [], ppPrimary = '', ppCur = 0;   // the computers being edited (#483) and the one open in the form

  function ppReadComputer() {
    const c = ppComps[ppCur];
    if (!c) return;
    c.name = $('ppName').value.trim(); c.host = $('ppHost').value.trim();
    c.port = parseInt($('ppPort').value, 10) || 0;
    c.helper = $('ppVia').value;
  }

  /* A computer may be reached through the Relay Helper running on it instead of over the network (#497). */
  let ppHelpers = [], ppHelpersTick = 0;
  function ppHelperSays(h) {
    if (!h) return ['That helper is no longer paired. Pick another way to reach this computer.', 'err'];
    if (!h.online) return ['The helper on ' + h.name + ' is not connected.', 'err'];
    if (!h.usable) return ['Update the Relay Helper on ' + h.name + ' to use it this way.', 'err'];
    if (h.api_configured === false) return ['Tell the helper on ' + h.name + ' ProPresenter\'s port: relay-helper port <number>', 'err'];
    if (!h.api_reachable) return ['The helper on ' + h.name + ' is running, but ProPresenter is not answering it. Check ProPresenter is open with Network on.', 'err'];
    return ['The helper on ' + h.name + ' reaches ' + (h.version || 'ProPresenter') + '.', 'ok'];
  }
  function ppDrawVia() {
    const pick = $('ppVia'), chosen = (ppComps[ppCur] || {}).helper || '';
    if (document.activeElement !== pick) {
      pick.textContent = '';
      [{ id: '', name: '' }].concat(ppHelpers, chosen && !ppHelpers.some(function (h) { return h.id === chosen; }) ? [{ id: chosen, name: 'a removed computer' }] : [])
        .forEach(function (h) {
          const o = el('option', '', h.id ? 'Through the Relay Helper on ' + h.name : 'Over the network');
          o.value = h.id; pick.appendChild(o);
        });
      pick.value = chosen;
    }
    $('ppHostField').hidden = $('ppPortField').hidden = $('ppFind').hidden = !!pick.value;
    const note = $('ppViaNote');
    note.hidden = !pick.value;
    if (!pick.value) return;
    const says = ppHelperSays(ppHelpers.find(function (h) { return h.id === pick.value; }));
    note.textContent = says[0]; note.className = 'note ' + says[1];
  }
  async function ppAskHelpers() {
    if (!relayUI.can('propresenter.manage')) return; // the list is only for someone who manages
    try { ppHelpers = (await api('/api/admin/propresenter/helpers')).helpers; } catch (e) { return; /* asked again on the next draw */ }
    ppDrawVia();
  }
  $('ppVia').addEventListener('change', function () { ppReadComputer(); ppDrawVia(); });
  function ppShowComputer() {
    const c = ppComps[ppCur] || {};
    $('ppName').value = c.name || ''; $('ppHost').value = c.host || ''; $('ppPort').value = c.port || '';
    $('ppVia').value = c.helper || '';
    relayUI.buildingPicker($('ppConn'), { module: 'propresenter', list: 'computers', id: c.id });
    ppDrawVia();
    ppDrawComputers();
  }
  function ppDrawComputers() {
    const box = $('ppComputers');
    box.textContent = '';
    ppComps.forEach(function (c, i) {
      const b = el('button', i === ppCur ? 'on' : '', (c.name || 'ProPresenter') + (c.id === ppPrimary ? ' · primary' : ''));
      b.type = 'button'; b.setAttribute('aria-pressed', String(i === ppCur));
      b.addEventListener('click', function () { ppReadComputer(); ppCur = i; ppShowComputer(); });
      if (c.id) relayUI.buildingTag(b, 'propresenter', 'computers', c.id);
      box.appendChild(b);
    });
    $('ppMakePrimary').disabled = !ppComps[ppCur] || ppComps[ppCur].id === ppPrimary;
    $('ppRemove').disabled = !ppComps[ppCur];
  }

  function ppFill(s) {
    ppSettings = s;
    if (!ppFilled) {
      ppFilled = true;
      ppComps = JSON.parse(JSON.stringify(s.computers || [])); ppPrimary = s.primary || '';
      if (!ppComps.length) ppComps = [{ id: '', name: '', host: '', port: 0 }];
      ppCur = Math.max(0, ppComps.findIndex(function (c) { return c.id === ppPrimary; }));
      ppShowComputer();
      $('ppLibrary').value = s.songs_library || 'Songs';
      const tm = s.timers || { amber_s: 120, red_s: 30 };
      $('ppTmAmber').value = clockText(tm.amber_s);
      $('ppTmRed').value = clockText(tm.red_s);
    }
    [['ppEnabled', s.enabled], ['ppViewOnly', s.view_only], ['ppSongsOnly', s.songs_only],
      ['ppLyScreen', s.lyrics.screen], ['ppLyOverlay', s.lyrics.overlay], ['ppLyPanels', s.lyrics.panels],
      ['ppLyViewer', s.lyrics.viewer], ['ppTagsOn', (s.tags || {}).enabled]].forEach(function (p) {
      // A tick not yet saved stays as it was left.
      if (!$(p[0]).dataset.edited) $(p[0]).checked = !!p[1];
    });
    if (!ppTagsFilled) { ppTagsFilled = true; $('ppTagsSettle').value = (s.tags || {}).settle_s || 1.5; }
  }

  let ppTagsFilled = false;

  /* Slide-note tags: the slide that is up and what its notes say, what ran and when, and what Relay could not read. */
  function ppTagsRender(body) {
    const box = $('ppTagsSeen');
    box.innerHTML = '';
    const tg = body.tags || {}, on = !!(body.settings.tags || {}).enabled;
    if (!on) { box.appendChild(el('div', 'muted', 'Slide-note tags are off.')); return; }
    const seen = tg.seen;
    if (!seen) { box.appendChild(el('div', 'muted', 'Waiting for a slide. Tags are read once ProPresenter has one up.')); }
    else {
      const list = function (a) { return a && a.length ? a.join(', ') : 'none'; };
      box.appendChild(ppKv('Slide up', (seen.presentation || 'nothing') + (seen.slide ? ', slide ' + seen.slide : '')));
      box.appendChild(ppKv('Tags on the slide', list(seen.slide_tags)));
      box.appendChild(ppKv('Deck-wide tags', list(seen.deck_tags)));
      box.appendChild(ppKv('Runs for this slide', list(seen.resolved) + (seen.settling && seen.resolved.length ? ' (once it has settled)' : '')));
      (seen.warnings || []).forEach(function (w) { box.appendChild(ppKv('Warning', w, 'err')); });
    }
    // What tags have put on signage screens (signage-... tags); nothing is listed while signage is off.
    const sg = body.signage || {}, held = (sg.held || {}).held || [];
    if (held.length) {
      box.appendChild(el('div', 'note', 'On signage screens because of tags'));
      held.forEach(function (h) { box.appendChild(ppKv(h.name, 'plays ' + h.playlist)); });
    } else if (!(sg.held || {}).on && (seen && (seen.resolved || []).some(function (r) { return r.indexOf('signage-') === 0; }))) {
      box.appendChild(ppKv('Signage', 'is switched off, so its tags do nothing', 'err'));
    }
    const fired = tg.fired || [];
    box.appendChild(el('div', 'note', 'What ran'));
    if (!fired.length) box.appendChild(el('div', 'muted', 'Nothing yet.'));
    fired.slice(0, 8).forEach(function (r) {
      const when = new Date(r.at * 1000).toLocaleTimeString();
      box.appendChild(ppKv(when + '  ' + r.action + (r.value ? '=' + r.value : ''), r.result, r.ok ? '' : 'err'));
    });
  }

  /* Timer settings for panels (#138): thresholds as "m:ss" or seconds, and which timers. Used by the ProPresenter page
     (the global ones) and by a panel's card (its own). */
  let ppTimersKey = '';

  function ppTimersPick(body) {
    const list = body.state.timers || [];
    const key = JSON.stringify(list.map(function (t) { return [t.id && t.id.uuid, t.id && t.id.name]; }))
      + JSON.stringify((body.settings.timers || {}).show);
    const box = $('ppTmPick');
    if (key === ppTimersKey || box.contains(document.activeElement)) return;
    ppTimersKey = key;
    timerPicker(box, list, (body.settings.timers || {}).show || []);
  }

  function ppKv(label, value, cls) {
    const row = el('div', 'note' + (cls ? ' ' + cls : ''));
    row.style.marginTop = '0';
    row.appendChild(el('strong', '', label + ': '));
    row.appendChild(document.createTextNode(value));
    return row;
  }

  function ppRender(body) {
    ppFill(body.settings);
    ppTagsRender(body);
    ppTimersPick(body);
    const st = body.state;
    const failing = st.configured && !st.connected && !!st.error;
    $('ppSum').textContent = !st.configured ? '' : st.connected ? (st.view_only ? 'connected, view-only' : 'connected')
      : (failing ? 'not working' : 'connecting');
    $('ppState').textContent = !st.configured ? 'Off. Enter the address and port, then switch Follow ProPresenter on.'
      : st.connected ? 'Connected to ' + ((st.version && (st.version.host_description || st.version.name)) || 'ProPresenter')
        + (st.version && st.version.name ? ' on ' + st.version.name : '') + '.'
      : (st.error || 'Connecting...');
    $('ppState').className = 'note ' + (st.connected ? 'ok' : failing ? 'err' : '');
    const now = $('ppNow');
    now.innerHTML = '';
    if (!st.configured) { now.appendChild(el('div', 'muted', 'Not following ProPresenter.')); }
    else if (!st.connected) { now.appendChild(el('div', 'muted', 'Waiting for ProPresenter.')); }
    else {
      const p = st.presentation;
      now.appendChild(ppKv('Presentation', p ? p.name + (p.library ? ' (' + p.library + ')' : '') + (p.song ? ', a song' : '')
        : 'none on screen'));
      if (p) {
        now.appendChild(ppKv('Slide', (p.part ? p.part + ' · ' : '') + (st.slide_index === null ? '' : '#' + (st.slide_index + 1))));
        const cur = el('div', 'pcard');
        cur.appendChild(el('div', 'note', 'Current slide'));
        cur.appendChild(el('div', '', st.current.text || '(blank)')).style.whiteSpace = 'pre-line';
        cur.appendChild(el('div', 'note', 'Next slide'));
        const nx = cur.appendChild(el('div', 'muted', st.next.text || '(none)'));
        nx.style.whiteSpace = 'pre-line';
        now.appendChild(cur);
      }
      if (st.look) now.appendChild(ppKv('Look', st.look));
      if (st.layers) {
        const on = Object.keys(st.layers).filter(function (k) { return st.layers[k]; });
        now.appendChild(ppKv('Layers with content', on.length ? on.join(', ') : 'none'));
      }
    }
    $('ppStageNote').textContent = st.stage_message ? 'On the stage display now: ' + st.stage_message : '';
    $('ppStageClear').disabled = !st.stage_message;
    const blocked = st.view_only;
    $('ppStageSet').disabled = blocked || !st.connected;
    if (blocked) $('ppStageNote').textContent = 'View-only is on, so Relay will not change the stage display.';
    applyAccess();
  }

  async function ppPoll() {
    if ($('page-propresenter').hidden) return;
    // Each helper is asked about its ProPresenter, so not on every tick.
    if (ppHelpersTick++ % 5 === 0) ppAskHelpers();
    try { ppRender(await api('/api/admin/propresenter')); } catch (e) { /* next tick */ }
  }
  window.addEventListener('hashchange', function () { ppPoll(); });
  ppTimer = setInterval(ppPoll, 2000);
  setTimeout(ppPoll, 400);

  async function ppSave(extra) {
    ppReadComputer();
    const body = await post('/api/admin/propresenter', Object.assign({
      computers: ppComps, primary: ppPrimary, enabled: $('ppEnabled').checked
    }, extra || {}));
    // The server gave each new computer an id: take the lists back so the next save names them.
    ppComps = JSON.parse(JSON.stringify(body.settings.computers || [])); ppPrimary = body.settings.primary || '';
    if (!ppComps.length) ppComps = [{ id: '', name: '', host: '', port: 0 }];
    ppCur = Math.min(ppCur, ppComps.length - 1);
    ppShowComputer();
    ppRender(body);
    return body;
  }

  $('ppSave').addEventListener('click', async function () {
    try { await ppSave(); okMsg('Saved.'); } catch (e) { alertMsg(e.message); }
  });
  $('ppAdd').addEventListener('click', function () {
    ppReadComputer();
    ppComps.push({ id: '', name: '', host: '', port: 0 });
    ppCur = ppComps.length - 1; ppShowComputer();
  });
  $('ppMakePrimary').addEventListener('click', async function () {
    ppReadComputer();
    const c = ppComps[ppCur];
    if (!c || !c.id) { alertMsg('Save this computer first, then make it the primary.'); return; }
    ppPrimary = c.id;
    try { await ppSave(); okMsg(c.name + ' is the primary now.'); } catch (e) { alertMsg(e.message); }
  });
  $('ppRemove').addEventListener('click', async function () {
    const c = ppComps[ppCur];
    if (!c || !(await window.relayUI.confirm('Remove ' + (c.name || 'this computer') + '?'))) return;
    ppComps.splice(ppCur, 1);
    if (c.id === ppPrimary) ppPrimary = '';
    ppCur = 0;
    try { await ppSave(); okMsg('Removed.'); } catch (e) { alertMsg(e.message); }
  });
  $('ppEnabled').addEventListener('change', async function () {
    try { await ppSave(); alertMsg(''); } catch (e) { alertMsg(e.message); $('ppEnabled').checked = false; }
  });
  $('ppViewOnly').addEventListener('change', async function () {
    try { ppRender(await post('/api/admin/propresenter', { view_only: $('ppViewOnly').checked })); alertMsg(''); }
    catch (e) { alertMsg(e.message); }
  });
  // Switches saved by a button: a poll leaves a changed one alone until then.
  const PP_LYRIC_SWITCHES = ['ppSongsOnly', 'ppLyScreen', 'ppLyOverlay', 'ppLyPanels', 'ppLyViewer'];
  function ppSaved(ids) { ids.forEach(function (id) { delete $(id).dataset.edited; }); }
  PP_LYRIC_SWITCHES.concat('ppTagsOn').forEach(function (id) {
    $(id).addEventListener('change', function () { $(id).dataset.edited = '1'; });
  });
  $('ppTest').addEventListener('click', async function () {
    try {
      const r = await post('/api/admin/propresenter/test', { host: $('ppHost').value.trim(), port: parseInt($('ppPort').value, 10) || 0, helper: $('ppVia').value });
      okMsg('Reached ' + (r.version.host_description || 'ProPresenter') + ' on ' + (r.version.name || 'that machine')
        + ' (API ' + (r.version.api_version || '?') + ').');
    } catch (e) { alertMsg(e.message); }
  });
  $('ppFind').addEventListener('click', async function () {
    const btn = $('ppFind'), box = $('ppFound');
    btn.disabled = true; btn.textContent = 'Looking...';
    try {
      const r = await post('/api/admin/propresenter/discover');
      box.innerHTML = '';
      box.hidden = false;
      if (!r.found.length) box.appendChild(el('div', 'muted', 'Nothing answered. Check ProPresenter\'s Network setting is on, or type the address.'));
      r.found.forEach(function (f) {
        const b = el('button', '', f.name + ' · ' + (f.address || f.host) + ':' + f.port);
        b.type = 'button';
        b.addEventListener('click', function () {
          $('ppHost').value = f.address || f.host; $('ppPort').value = f.port; box.hidden = true;
        });
        box.appendChild(b);
      });
    } catch (e) { alertMsg(e.message); }
    btn.disabled = false; btn.textContent = 'Find on this network';
  });
  $('ppLyricsSave').addEventListener('click', async function () {
    try {
      const saved = await post('/api/admin/propresenter', {
        songs_library: $('ppLibrary').value.trim() || 'Songs', songs_only: $('ppSongsOnly').checked,
        lyrics: { screen: $('ppLyScreen').checked, overlay: $('ppLyOverlay').checked,
                  panels: $('ppLyPanels').checked, viewer: $('ppLyViewer').checked }
      });
      ppSaved(PP_LYRIC_SWITCHES);
      ppRender(saved);
      okMsg('Saved.');
    } catch (e) { alertMsg(e.message); }
  });
  $('ppTagsSave').addEventListener('click', async function () {
    const settle = parseFloat($('ppTagsSettle').value);
    if (!(settle >= 0.2 && settle <= 30)) { alertMsg('The settle time is a number of seconds from 0.2 to 30.'); return; }
    try {
      const saved = await post('/api/admin/propresenter', { tags: { enabled: $('ppTagsOn').checked, settle_s: settle } });
      ppSaved(['ppTagsOn']);
      ppRender(saved);
      okMsg('Saved.');
    } catch (e) { alertMsg(e.message); }
  });
  $('ppTimersSave').addEventListener('click', async function () {
    const th = timerThresholds($('ppTmAmber'), $('ppTmRed'));
    if (th.error) { alertMsg(th.error); return; }
    try {
      ppTimersKey = '';
      ppRender(await post('/api/admin/propresenter', {
        timers: { amber_s: th.amber_s, red_s: th.red_s, show: timerPickerValue($('ppTmPick')) }
      }));
      okMsg('Saved.');
    } catch (e) { alertMsg(e.message); }
  });
  $('ppStageSet').addEventListener('click', async function () {
    try {
      ppRender(await post('/api/admin/propresenter/stage', { text: $('ppStageText').value }));
      alertMsg('');
    } catch (e) { alertMsg(e.message); }
  });
  $('ppStageClear').addEventListener('click', async function () {
    try { ppRender(await api('/api/admin/propresenter/stage', { method: 'DELETE' })); alertMsg(''); }
    catch (e) { alertMsg(e.message); }
  });
  // The section list beside the page jumps to a section; buttons, not links, so the page's address stays put.
  document.querySelectorAll('.ppsnav button[data-job]').forEach(function (b) {
    b.addEventListener('click', function () { $(b.dataset.job).scrollIntoView({ behavior: 'smooth', block: 'start' }); });
  });
})();
