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
    $('stFollow').disabled = !control;
    document.querySelectorAll('#page-stagetimer button').forEach(function (b) { b.disabled = !control; });
    $('stTimes').disabled = !can('stage_timer.manage');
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
    const until = $('stUntil').value;
    act('set', until ? { until: at(until), label: label } : { seconds: Math.round((+$('stMinutes').value || 0) * 60), label: label });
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

  async function refresh() {
    try { take(await send('GET', base)); } catch (e) { /* the page keeps what it shows */ }
  }
  refresh();
  setInterval(function () { if (!document.hidden && !$('page-stagetimer').hidden) draw(); }, 250);
  setInterval(function () { if (!document.hidden && !$('page-stagetimer').hidden) refresh(); }, 2000);
})();
