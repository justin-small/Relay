/* The stage timer's admin page (#930). Loaded by admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-stagetimer')) return;
  const $ = R.$;
  const can = relayUI.can;
  const send = relayUI.api;
  const base = '/api/admin/stage-timer';
  let view = null;
  let skew = 0;
  let editingTimes = false;

  function showError(text) { $('stErr').textContent = text || ''; $('stErr').hidden = !text; }

  function words(seconds) {
    let s = Math.abs(seconds);
    const m = Math.floor(s / 60);
    s -= m * 60;
    return (seconds < 0 ? '+' : '') + m + ':' + (s < 10 ? '0' : '') + s;
  }

  function draw() {
    if (!view) return;
    const nowS = Date.now() / 1000 + skew;
    const seconds = !view.running ? view.held
      : (view.kind === 'up' ? Math.floor(nowS - view.at) : Math.ceil(view.at - nowS));
    $('stSum').textContent = view.running ? 'running' : 'stopped';
    $('stNow').textContent = (view.label ? view.label + ': ' : '') + words(seconds)
      + (view.kind === 'up' ? ' counted' : (seconds < 0 ? ' over' : ' left'));
    const m = view.message;
    $('stShowing').textContent = m && (m.until === null || m.until > nowS) ? 'On stage now: ' + m.text : 'No message is showing.';
  }

  function take(next) {
    view = next;
    skew = next.server_time - Date.now() / 1000;
    if (!editingTimes) { $('stWarn').value = next.warn; $('stAlert').value = next.alert; }
    const control = can('stage_timer.control');
    $('stFollowRow').hidden = !next.can_follow;
    $('stFollow').checked = !!next.follow;
    // Only what is in the sections: the tabs and the display link are for everyone who can see the page.
    const manage = can('stage_timer.manage');
    document.querySelectorAll('#page-stagetimer section').forEach(function (s) {
      const may = s.contains($('stTimes')) ? manage : control;
      s.querySelectorAll('button, input, select').forEach(function (b) { b.disabled = !may; });
    });
    $('stReadOnly').hidden = control;
    $('stTimesNote').hidden = manage;
    draw();
  }

  async function act(action, body) {
    showError('');
    try { take(await send('POST', base + '/do/' + action, body || {})); } catch (e) { showError(e.message); }
  }

  /* The next time today (or tomorrow) the clock reads HH:MM, as epoch seconds. */
  function at(hhmm) {
    const parts = hhmm.split(':');
    const d = new Date();
    d.setHours(+parts[0], +parts[1], 0, 0);
    // The moment named is the same whatever this computer's clock says; the difference only decides today or tomorrow.
    if (d.getTime() <= Date.now() + skew * 1000) d.setDate(d.getDate() + 1);
    return d.getTime() / 1000;
  }

  $('stFollow').onchange = function () { act('follow', { on: $('stFollow').checked }); };
  $('stSet').onclick = function () {
    const label = $('stLabel').value;
    const until = $('stUntil'), minutes = $('stMinutes');
    minutes.removeAttribute('aria-invalid');
    if (until.validity.badInput) { showError('Finish the time to count to, or clear it.'); until.focus(); return; }
    if (until.value) { act('set', { until: at(until.value), label: label }); return; }
    // The server refuses these too; asking here names the field. Text that is not a number reads as blank.
    const length = minutes.value === '' ? NaN : Number(minutes.value);
    if (!(length >= 0 && length <= Number(minutes.max))) {
      showError('Enter from 0 to ' + minutes.max + ' minutes. The clock was not changed.');
      minutes.setAttribute('aria-invalid', 'true');
      minutes.focus();
      return;
    }
    act('set', { seconds: Math.round(length * 60), label: label });
  };
  $('stUp').onclick = function () { act('set', { kind: 'up', label: $('stLabel').value }); };
  $('stStart').onclick = function () { act('start'); };
  $('stPause').onclick = function () { act('pause'); };
  $('stReset').onclick = function () { act('reset'); };
  document.querySelectorAll('[data-st-add]').forEach(function (b) {
    b.onclick = function () { act('add', { seconds: +b.dataset.stAdd }); };
  });
  $('stSend').onclick = function () { act('message', { text: $('stText').value, seconds: +$('stFor').value }); };
  $('stClear').onclick = function () { act('clear'); };
  $('stWarn').oninput = $('stAlert').oninput = function () { editingTimes = true; };
  $('stTimes').onclick = async function () {
    showError('');
    try {
      editingTimes = false;
      take(await send('PUT', base + '/times', { warn_s: +$('stWarn').value, alert_s: +$('stAlert').value }));
    } catch (e) { showError(e.message); }
  };

  // A stage screen opens the viewer address, which has no certificate to accept.
  send('GET', '/api/admin/urls').then(function (r) {
    const link = $('stScreen');
    if (r.urls && r.urls[0]) link.href = new URL(link.getAttribute('href'), r.urls[0]).href;
  }).catch(function () { /* the link stays on this page's own address, which works too */ });
  $('stCopy').onclick = async function () {
    const address = $('stScreen').href;
    try {
      await navigator.clipboard.writeText(address);
      relayUI.say('stCopied', 'Copied', false, { ms: 2000 });
    } catch (e) { relayUI.ask('Copy this link', address); }   // no clipboard, or not allowed to use it
  };

  async function refresh() {
    try { take(await send('GET', base)); } catch (e) { /* the page keeps what it shows */ }
  }
  refresh();
  setInterval(function () { if (!document.hidden && !$('page-stagetimer').hidden) draw(); }, 250);
  setInterval(function () { if (!document.hidden && !$('page-stagetimer').hidden) refresh(); }, 2000);
})();
