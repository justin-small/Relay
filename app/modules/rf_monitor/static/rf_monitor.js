/* The RF monitor page (#360): live mic meters, the band sweep and waterfall, baselines, the receivers' cross-check and
   the dropout clips. Loaded by admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-rf_monitor')) return;
  const $ = R.$;
  const ui = window.relayUI;
  const el = ui.el;
  const BASE = '/api/admin/rf-monitor';
  const showError = ui.note('rfErr');
  // What stands until it is put right, on its own line so a poll never wipes what an action said.
  const showStanding = ui.note('rfNet');
  const act = ui.buttons(function (m) { showError(m); });
  const STATUS = { on: ['on', 'on air'], quiet: ['warn', 'quiet'], off: ['idle', 'off'], dropout: ['err', 'dropout'], nosignal: ['idle', 'no reading'] };
  const SWEEPS_KEPT = 40;
  const manage = ui.can('rf_monitor.manage');
  const control = ui.can('rf_monitor.control');

  let state = null;          // the last view from the server
  let draft = null;          // { devices, mics } being edited
  let editing = false;
  let people = [];
  let picks = [];
  let notify = [];
  let sweeps = [];           // recent sweeps, newest last: the waterfall
  let history = { lines: {} };
  let formSaved = '';        // the saved settings the forms were built from
  const radios = new Map();  // SDR id to where its state is shown

  function id() { return Math.random().toString(36).slice(2, 8); }
  function edit() { editing = true; }

  function input(value, attrs, on) {
    const i = el('input', Object.assign({ value: value === null || value === undefined ? '' : value, autocomplete: 'off', disabled: !manage }, attrs || {}));
    i.oninput = function () { edit(); on(i.value); };
    return i;
  }

  // ---- live mics -------------------------------------------------------------------------------------------------
  function css(name) { return getComputedStyle(document.documentElement).getPropertyValue(name).trim(); }

  function size(canvas) {
    const ratio = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(canvas.clientWidth * ratio)), h = Math.max(1, Math.round(canvas.clientHeight * ratio));
    if (canvas.width !== w) canvas.width = w;
    if (canvas.height !== h) canvas.height = h;
    return canvas.getContext('2d');
  }

  function spark(canvas, line, margin) {
    const g = size(canvas), w = canvas.width, h = canvas.height;
    g.clearRect(0, 0, w, h);
    if (!line || line.length < 2) return;
    const top = Math.max(margin * 2, Math.max.apply(null, line), 1);
    g.strokeStyle = css('--border'); g.lineWidth = 1;
    const y = function (v) { return h - Math.min(1, Math.max(0, v / top)) * h; };
    g.beginPath(); g.moveTo(0, y(margin)); g.lineTo(w, y(margin)); g.stroke();
    g.strokeStyle = css('--primary'); g.lineWidth = 2; g.beginPath();
    line.forEach(function (v, i) { const x = i * w / (line.length - 1); if (i) g.lineTo(x, y(v)); else g.moveTo(x, y(v)); });
    g.stroke();
  }

  function drawMics() {
    const box = $('rfMics');
    const mics = state.mics;
    if (!mics.length) { box.replaceChildren(el('p', 'note', 'No mic is watched yet. Add each wireless mic and its frequency below.')); return; }
    const margin = state.settings.margin_db;
    box.replaceChildren(...mics.map(function (m) {
      const st = STATUS[m.status] || STATUS.nosignal;
      const meter = el('meter', { min: 0, max: 60, low: margin, high: 60, optimum: 60, value: m.over === null ? 0 : Math.max(0, m.over) });
      const line = el('canvas', 'rfspark');
      line.setAttribute('aria-label', 'Last minutes of ' + m.name);
      const row = el('div', 'rfmic ' + (m.status === 'dropout' ? 'bad' : ''),
        el('div', '', el('strong', '', m.name), ' ', el('span', 'note', m.mhz + ' MHz' + (m.position ? ' · ' + m.position : ''))),
        ui.pill(st[1], st[0]),
        meter,
        el('span', 'mono', m.over === null ? '—' : m.over.toFixed(0) + ' dB'),
        line,
        control ? act('Clear', async function () { state = await ui.api('POST', BASE + '/forget', { mic: m.id }); drawMics(); }, 'sm quiet') : null);
      requestAnimationFrame(function () { spark(line, history.lines[m.id], margin); });
      return row;
    }));
  }

  function drawPre() {
    const p = state.preflight;
    if (!p) { $('rfPreOut').replaceChildren(); return; }
    $('rfPreMsg').textContent = new Date(p.at * 1000).toLocaleTimeString() + (p.checklist ? ' · written to the audio position\'s Crew checklist' : '');
    $('rfPreOut').replaceChildren(...p.mics.map(function (m) {
      return el('div', 'lrow tight', el('span', '', ui.pill(m.ok ? 'good' : 'problem', m.ok ? 'on' : 'err'), ' ', el('strong', '', m.name)),
        el('span', 'note', m.detail));
    }));
  }

  function drawEvents() {
    $('rfEvents').replaceChildren(...(state.events.length ? state.events.slice(0, 40).map(function (e) {
      return el('div', 'lrow tight', el('span', '', new Date(e.at * 1000).toLocaleString() + ' · ' + e.name), el('span', 'note', e.text));
    }) : [el('p', 'note', 'Nothing since Relay started watching.')]));
  }

  function drawSummary() {
    const bad = state.mics.filter(function (m) { return m.status === 'dropout'; }).length;
    const failed = state.devices.some(function (d) { return d.state === 'failed'; });
    let t = '';
    if (failed) t = 'an SDR needs attention';
    else if (bad) t = bad + ' dropped out';
    else if (state.strangers.length) t = 'unknown carrier at ' + state.strangers.join(', ') + ' MHz';
    else if (state.devices.length && state.mics.length) t = 'all well';
    $('rfSum').textContent = t;
    showStanding([state.network, state.button_problem].filter(Boolean).join(' '));
  }

  // ---- band sweep ------------------------------------------------------------------------------------------------
  function drawSpectrum() {
    const canvas = $('rfSpectrum'), g = size(canvas), w = canvas.width, h = canvas.height;
    g.clearRect(0, 0, w, h);
    const last = sweeps[sweeps.length - 1];
    if (!last || !last.points.length) return;
    const a = last.points[0][0], b = last.points[last.points.length - 1][0];
    const lo = last.floor - 5, hi = Math.max(last.floor + 20, Math.max.apply(null, last.points.map(function (p) { return p[1]; })) + 3);
    const x = function (mhz) { return (mhz - a) / (b - a || 1) * w; };
    const y = function (db) { return h - (db - lo) / (hi - lo) * h; };
    g.strokeStyle = css('--border'); g.lineWidth = 1;
    g.beginPath(); g.moveTo(0, y(last.floor)); g.lineTo(w, y(last.floor)); g.stroke();
    g.strokeStyle = css('--info'); g.setLineDash([4, 4]);
    state.mics.forEach(function (m) { g.beginPath(); g.moveTo(x(m.mhz), 0); g.lineTo(x(m.mhz), h); g.stroke(); });
    g.setLineDash([]);
    g.strokeStyle = css('--primary'); g.lineWidth = 2; g.beginPath();
    last.points.forEach(function (p, i) { if (i) g.lineTo(x(p[0]), y(p[1])); else g.moveTo(x(p[0]), y(p[1])); });
    g.stroke();
    g.fillStyle = css('--muted'); g.font = Math.round(h / 12) + 'px ' + css('--mono');
    g.fillText(a.toFixed(0) + ' MHz', 4, h - 4);
    g.textAlign = 'right'; g.fillText(b.toFixed(0) + ' MHz', w - 4, h - 4);
    g.textAlign = 'left';
  }

  function drawWaterfall() {
    const canvas = $('rfWaterfall'), g = size(canvas), w = canvas.width, h = canvas.height;
    g.clearRect(0, 0, w, h);
    if (!sweeps.length) return;
    const row = h / SWEEPS_KEPT;
    g.fillStyle = css('--primary');
    sweeps.forEach(function (sw, r) {
      const a = sw.points[0][0], b = sw.points[sw.points.length - 1][0];
      const step = Math.max(1, Math.floor(sw.points.length / w));
      for (let i = 0; i < sw.points.length; i += step) {
        const p = sw.points[i];
        g.globalAlpha = Math.min(1, Math.max(0, (p[1] - sw.floor) / 40));
        g.fillRect((p[0] - a) / (b - a || 1) * w, (SWEEPS_KEPT - sweeps.length + r) * row, Math.max(1, w / sw.points.length * step), Math.ceil(row));
      }
    });
    g.globalAlpha = 1;
  }

  function drawPeaks() {
    const last = sweeps[sweeps.length - 1];
    if (!last) { $('rfPeaks').replaceChildren(); return; }
    const list = (last.peaks || []).slice(0, 12);
    $('rfPeaks').replaceChildren(el('p', 'note', 'Swept ' + new Date(last.at * 1000).toLocaleTimeString() + ' in ' + last.seconds + ' s. Floor ' + last.floor.toFixed(1) + ' dBFS.'),
      ...(list.length ? list.map(function (p) {
        const mic = state.mics.find(function (m) { return Math.abs(m.mhz - p.mhz) < 0.1; });
        return el('div', 'lrow tight', el('span', 'mono', p.mhz.toFixed(3) + ' MHz'),
          el('span', 'note', p.over.toFixed(0) + ' dB over the floor' + (mic ? ' · ' + mic.name : '')));
      }) : [el('p', 'note', 'No carrier stands out.')]),
      (last.strangers || []).length ? el('div', 'notice warn', 'Not in the roster and not ignored: ' + last.strangers.map(function (s) { return s.mhz.toFixed(3) + ' MHz'; }).join(', ')) : null);
  }

  function drawSweeps() { drawSpectrum(); drawWaterfall(); drawPeaks(); }

  function keep(sweep) {
    if (!sweep || !sweep.points || !sweep.points.length) return;
    if (sweeps.length && sweeps[sweeps.length - 1].at === sweep.at) { sweeps[sweeps.length - 1] = sweep; return; }
    sweeps.push(sweep);
    if (sweeps.length > SWEEPS_KEPT) sweeps.shift();
  }

  async function sweepNow() {
    ui.say('rfSweepMsg', 'Sweeping…');
    const out = await ui.api('POST', BASE + '/sweep', {});
    keep(out);
    ui.say('rfSweepMsg', '');
    drawSweeps();
    cleanUp();
  }

  async function findClean() {
    const out = await ui.api('POST', BASE + '/clean', { count: +$('rfCount').value || 4, spacing_khz: +$('rfSpacing').value || 400 });
    $('rfCleanOut').replaceChildren(...(out.mhz.length ? out.mhz.map(function (f) {
      return el('div', 'lrow tight', el('span', 'mono', f.toFixed(3) + ' MHz'),
        manage ? ui.button('Add as a mic', function () { addMic(f); }, 'sm') : null);
    }) : [el('p', 'note', 'No clean channel fits. Try fewer, or closer together.')]),
    out.mhz.length < out.asked ? el('p', 'note', 'Found ' + out.mhz.length + ' of ' + out.asked + '.') : null);
  }
  function cleanUp() { $('rfCleanOut').replaceChildren(); }

  // ---- baselines, receivers and clips ----------------------------------------------------------------------------
  async function drawBases() {
    const out = await ui.api('GET', BASE + '/baselines');
    $('rfBases').replaceChildren(...(out.baselines.length ? out.baselines.map(function (b) {
      const used = !!state && state.settings.baseline === b.id;
      return el('div', 'lrow tight', el('span', '', el('strong', '', b.name), ' ', used ? ui.pill('used for alerts', 'on') : null, ' ',
        el('span', 'note', new Date(b.at * 1000).toLocaleDateString() + (b.start_mhz ? ' · ' + b.start_mhz.toFixed(0) + '–' + b.stop_mhz.toFixed(0) + ' MHz' : ''))),
      el('span', 'ctl',
        act('Compare with the last sweep', async function () {
          const c = await ui.api('GET', BASE + '/baselines/' + encodeURIComponent(b.id) + '/compare');
          $('rfBaseOut').replaceChildren(el('p', 'note', 'New since "' + c.baseline + '": ' + (c.new.length ? '' : 'nothing.')),
            ...c.new.map(function (n) { return el('div', 'lrow tight', el('span', 'mono', n.mhz.toFixed(3) + ' MHz'), el('span', 'note', '+' + n.rise_db + ' dB')); }));
        }, 'sm'),
        manage ? act(used ? 'Stop using' : 'Use for alerts', async function () {
          state = await ui.api('POST', BASE + '/baseline', { id: used ? '' : b.id });
          drawBases();
        }, 'sm') : null,
        manage ? act('Delete', async function () {
          if (!await ui.confirm('Delete the baseline "' + b.name + '"?', { danger: true })) return;
          await ui.api('DELETE', BASE + '/baselines/' + encodeURIComponent(b.id));
          drawBases();
        }, 'sm quiet') : null));
    }) : [el('p', 'note', 'No baseline saved yet.')]));
  }

  async function drawCross() {
    if (!state) return;
    const c = await ui.api('GET', BASE + '/crosscheck');
    if (!c.available) { $('rfCross').replaceChildren(el('p', 'note', 'Turn on the Wireless mics module to compare the SDR with each receiver.')); return; }
    $('rfCross').replaceChildren(
      el('p', 'note', c.matched + ' of ' + state.mics.length + ' mics matched a receiver by name' + (c.offset_db === null ? '.' : '. The SDR reads ' + c.offset_db.toFixed(0) + ' dB from the receivers\' dBm.')),
      ...c.findings.map(function (f) { return el('div', 'notice ' + (f.level === 'bad' ? 'err' : 'warn'), el('strong', '', f.name + ': '), f.text); }),
      (c.offline || []).length ? el('p', 'note', 'Receiver offline, so not compared: ' + c.offline.join(', ')) : null);
  }

  async function drawClips() {
    const out = await ui.api('GET', BASE + '/clips');
    $('rfClips').replaceChildren(...(out.clips.length ? out.clips.map(function (c) {
      return el('div', 'lrow tight', el('span', '', new Date(c.at * 1000).toLocaleString() + ' · ' + c.mic + ' · ' + Math.round(c.bytes / 1024) + ' KiB'),
        el('span', 'ctl', ui.link('Download', BASE + '/clips/' + encodeURIComponent(c.id)),
          manage ? act('Delete', async function () {
            if (!await ui.confirm('Delete this clip?', { danger: true })) return;
            await ui.api('DELETE', BASE + '/clips/' + encodeURIComponent(c.id));
            drawClips();
          }, 'sm quiet') : null));
    }) : [el('p', 'note', 'No dropout has been recorded.')]));
  }

  // ---- the forms -------------------------------------------------------------------------------------------------
  function addMic(mhz) {
    draft.mics.push({ id: id(), name: '', mhz: mhz || '', device: (draft.devices[0] || {}).id || '', position: '', expected_db: null });
    editing = true;
    drawForm();
  }

  function showRadio(node, key) {
    const live = state.devices.find(function (x) { return x.id === key; }) || {};
    node.replaceChildren(ui.pill(live.state === 'reading' ? 'reading' : (live.detail || 'starting'), live.state === 'reading' ? 'on' : (live.state === 'failed' ? 'err' : 'warn')));
  }

  function deviceRow(d, at) {
    const shown = el('span');
    radios.set(d.id, shown);
    showRadio(shown, d.id);
    const gain = el('select', { disabled: !manage }, el('option', { value: '', text: 'Tuner automatic' }),
      ...state.gains.map(function (g) { return el('option', { value: g, text: (g / 10).toFixed(1) + ' dB' }); }));
    gain.value = d.gain === null || d.gain === undefined ? '' : String(d.gain);
    gain.onchange = function () { edit(); d.gain = gain.value === '' ? null : +gain.value; };
    const remote = d.source === 'remote';
    return el('div', 'rfdev',
      el('div', 'row',
        ui.field('Name', input(d.name, { maxLength: 40 }, function (v) { d.name = v; })),
        remote ? ui.field('Address', input(d.host, { maxLength: 253, spellcheck: false, placeholder: '192.168.1.40' }, function (v) { d.host = v; }))
          : ui.field('Serial (empty: the first one)', input(d.serial, { maxLength: 40 }, function (v) { d.serial = v; })),
        remote ? ui.field('Port', input(d.port, { type: 'number', min: 1, max: 65535 }, function (v) { d.port = +v || 1234; })) : null,
        ui.field('Gain', gain),
        ui.field('Correction (ppm)', input(d.ppm, { type: 'number', min: -200, max: 200 }, function (v) { d.ppm = +v || 0; }))),
      el('div', 'ctl', shown,
        manage ? act('Find the best gain', async function () {
          if (editing) throw new Error('Save your changes first.');
          const out = await ui.api('POST', BASE + '/autogain', { device: d.id });
          ui.say('rfFound', 'Gain set to ' + out.gain_db.toFixed(1) + ' dB.');
        }, 'sm') : null,
        manage ? ui.button('Remove', function () { draft.devices.splice(at, 1); edit(); drawForm(); }, 'sm quiet') : null));
  }

  function micRow(m, at) {
    const dev = el('select', { disabled: !manage }, ...draft.devices.map(function (d) { return el('option', { value: d.id, text: d.name || 'SDR' }); }));
    dev.value = m.device;
    dev.onchange = function () { edit(); m.device = dev.value; };
    return el('div', 'row',
      ui.field('Name (as the receiver calls it)', input(m.name, { maxLength: 40 }, function (v) { m.name = v; })),
      ui.field('Frequency (MHz)', input(m.mhz, { type: 'number', step: 0.025, min: 24, max: 1766 }, function (v) { m.mhz = +v; })),
      ui.field('Position', input(m.position, { maxLength: 40 }, function (v) { m.position = v; })),
      ui.field('Expected (dB over the floor)', input(m.expected_db, { type: 'number', min: 0, max: 80 }, function (v) { m.expected_db = v === '' ? null : +v; })),
      ui.field('SDR', dev),
      manage ? ui.button('Remove', function () { draft.mics.splice(at, 1); edit(); drawForm(); }, 'sm quiet') : null);
  }

  function drawNotify() {
    $('rfNotify').replaceChildren(...(people.length ? people.map(function (p) {
      const box = el('input', { type: 'checkbox', checked: notify.indexOf(p.id) >= 0, disabled: !manage });
      box.onchange = function () { edit(); notify = notify.filter(function (x) { return x !== p.id; }); if (box.checked) notify.push(p.id); };
      return el('label', 'rfpick', box, ' ' + p.name);
    }) : [el('p', 'note', manage ? 'No accounts to tell.' : 'Only an administrator can choose who is told.')]));
  }

  // A saved position the list does not hold (no Planning Center just now) keeps an option, so saving does not lose it.
  function drawAudio(saved) {
    const listed = !saved.ref || picks.some(function (p) { return p.ref === saved.ref; });
    const shown = listed ? picks : picks.concat({ ref: saved.ref, label: saved.name || 'The saved position', name: saved.name });
    ui.picker($('rfAudio'), shown, saved, 'None');
    $('rfAudio').disabled = !manage;
  }
  function chosenAudio() { return { ref: $('rfAudio').value, name: ui.pickedName($('rfAudio')) }; }

  function drawForm() {
    radios.clear();
    $('rfDevices').replaceChildren(...(draft.devices.length ? draft.devices.map(deviceRow) : [el('p', 'note', 'No SDR yet. Plug an RTL-SDR into this computer and add it.')]));
    $('rfRoster').replaceChildren(...draft.mics.map(micRow));
    ['rfAddLocal', 'rfAddRemote', 'rfAddMic'].forEach(function (k) { $(k).disabled = !manage; });
  }

  function fillSettings() {
    const s = state.settings;
    $('rfBandStart').value = s.band.start_mhz; $('rfBandStop').value = s.band.stop_mhz;
    $('rfMargin').value = s.margin_db; $('rfDrop').value = s.dropout_s; $('rfUnknown').value = s.unknown_db;
    $('rfScan').value = s.scan_min; $('rfAlerts').value = s.alerts_on ? '1' : '0';
    const missing = s.button && !state.button_id;
    $('rfButton').replaceChildren(el('option', { value: '', text: 'None' }),
      ...(state.buttons || []).map(function (b) { return el('option', { value: b.id, text: b.name }); }),
      ...(missing ? [el('option', { value: s.button, text: s.button + ' (no such button)' })] : []));
    $('rfButton').value = state.button_id || s.button;
    $('rfIgnore').value = s.ignore_mhz.join(', ');
    notify = (s.notify || []).slice();
    drawAudio(s.audio);
    ['rfBandStart','rfBandStop', 'rfMargin', 'rfDrop', 'rfUnknown', 'rfScan', 'rfButton', 'rfAlerts', 'rfIgnore'].forEach(function (k) { $(k).disabled = !manage; });
  }

  function savedForm() {
    return {
      devices: state.devices.map(function (d) { return { id: d.id, name: d.name, source: d.source, serial: d.serial || '', host: d.host || '', port: d.port || 1234, gain: d.gain === undefined ? null : d.gain, ppm: d.ppm || 0 }; }),
      mics: state.mics.map(function (m) { return { id: m.id, name: m.name, mhz: m.mhz, device: m.device, position: m.position || '', expected_db: m.expected_db === undefined ? null : m.expected_db }; }),
    };
  }
  // What the forms show: a poll that leaves this alone leaves the forms alone.
  function formKey() { return JSON.stringify([savedForm(), state.settings, state.buttons, state.button_id]); }

  function load() {
    draft = savedForm();
    formSaved = formKey();
    fillSettings(); drawNotify(); drawForm();
  }

  async function save() {
    const num = function (k) { return +$(k).value; };
    const ignore = $('rfIgnore').value.split(',').map(function (t) { return parseFloat(t); }).filter(function (f) { return isFinite(f); });
    state = await ui.api('PUT', BASE + '/settings', {
      devices: draft.devices, mics: draft.mics,
      band: { start_mhz: num('rfBandStart'), stop_mhz: num('rfBandStop') },
      alerts_on: $('rfAlerts').value === '1', dropout_s: num('rfDrop'), margin_db: num('rfMargin'), unknown_db: num('rfUnknown'),
      scan_min: num('rfScan'), button: $('rfButton').value.trim(), notify: notify, audio: chosenAudio(), ignore_mhz: ignore, baseline: state.settings.baseline,
    });
    editing = false;
    load(); drawLive();
  }

  function drawLive() { drawSummary(); drawMics(); drawPre(); drawEvents(); }

  async function refresh() {
    try {
      const first = !state;
      state = await ui.api('GET', BASE, undefined, { cache: 'no-store' });
      if (first || (!editing && formKey() !== formSaved)) load();
      else radios.forEach(showRadio);
      drawLive();
    } catch (e) { showStanding(e.message); }
  }

  async function refreshHistory() {
    try { history = await ui.api('GET', BASE + '/history?points=120', undefined, { cache: 'no-store' }); if (state) drawMics(); } catch (e) { /* the next poll tries again */ }
  }

  // A page button that stays off while its job runs, then goes back to what the permission allows.
  function wire(name, allowed, job) {
    const b = $(name);
    b.disabled = !allowed;
    b.onclick = async function () {
      showError(''); b.disabled = true;
      try { await job(); } catch (e) { showError(e.message); ui.say('rfSweepMsg', ''); }
      b.disabled = !allowed;
    };
  }
  wire('rfPre', control, async function () { state.preflight = await ui.api('POST', BASE + '/preflight'); drawPre(); });
  wire('rfForget', control, async function () { state = await ui.api('POST', BASE + '/forget', {}); drawLive(); });
  wire('rfSweep', control, sweepNow);
  wire('rfSpurs', manage, async function () {
    if (!await ui.confirm('Is the SDR\'s antenna unplugged? Every carrier it sees now will be ignored from here on.')) return;
    ui.say('rfSweepMsg', 'Sweeping…');
    const out = await ui.api('POST', BASE + '/spurs', {});
    state = out.view; load(); drawLive();
    ui.say('rfSweepMsg', out.found + ' carriers learned.');
  });
  wire('rfClean', control, findClean);
  wire('rfBaseSave', manage, async function () {
    await ui.api('POST', BASE + '/baselines', { name: $('rfBaseName').value });
    $('rfBaseName').value = '';
    drawBases();
  });
  wire('rfSave', manage, save);
  $('rfAddLocal').onclick = function () {
    draft.devices.push({ id: id(), name: 'SDR ' + (draft.devices.length + 1), source: 'local', serial: '', host: '', port: 1234, gain: null, ppm: 0 });
    edit(); drawForm();
    ui.api('GET', BASE + '/found').then(function (f) {
      ui.say('rfFound', f.found.length ? 'On this computer: ' + f.found.map(function (x) { return x.name + (x.serial ? ' (' + x.serial + ')' : ''); }).join(', ') : 'No SDR is plugged into this computer.');
    }).catch(function () {});
  };
  $('rfAddRemote').onclick = function () {
    draft.devices.push({ id: id(), name: 'Remote SDR', source: 'remote', serial: '', host: '', port: 1234, gain: null, ppm: 0 });
    edit(); drawForm();
  };
  $('rfAddMic').onclick = function () { addMic(''); };
  $('rfAudio').onchange = edit;
  ['rfBandStart', 'rfBandStop', 'rfMargin', 'rfDrop', 'rfUnknown', 'rfScan', 'rfButton', 'rfAlerts', 'rfIgnore'].forEach(function (k) { $(k).oninput = edit; });

  if (manage) ui.api('GET', BASE + '/people').then(function (p) {
    people = p.people; picks = p.picks || []; drawNotify();
    // The saved choice, unless one is being made.
    if (state && !editing) drawAudio(state.settings.audio);
  }).catch(function () {});
  ui.api('GET', BASE + '/sweep/last').then(function (s) { keep(s); drawSweeps(); }).catch(function () {});
  function compareReceivers() {
    drawCross().catch(function (e) { showError(e.message); });
  }
  const page = $('rfMics').closest('.page');
  // The baselines are drawn after the first view, which says which one alerts use.
  refresh().then(function () { compareReceivers(); drawBases(); });
  refreshHistory(); drawClips();
  window.addEventListener('resize', function () { if (state && ui.shown($('rfSpectrum'))) drawSweeps(); });
  setInterval(function () { if (ui.shown(page)) refresh(); }, 1000);
  setInterval(function () { if (ui.shown(page)) { refreshHistory(); compareReceivers(); } }, 5000);
  setInterval(function () { if (ui.shown(page)) { drawClips(); } }, 15000);
})();
