/* Captions per building (#1025), on the Session health page while the church has several buildings: what each building's captions
   are doing and costing, their Start and Stop, viewer link and recordings, and what every building after the first captions.
   The first building is set up on the Captions pages, as before. Everything from the server is set as text. */
(function () {
  'use strict';
  const page = document.getElementById('page-health');
  const box = document.getElementById('buildingCaptions');
  if (!page || !box) return;
  const list = document.getElementById('buildingCaptionsList');
  const alert = document.getElementById('buildingCaptionsMsg');
  const request = relayUI.client({ cache: 'no-store', session: true });
  const el = relayUI.el;
  const POLL_MS = 5000;
  const LANES = 32;

  let host = '';
  let drawn = '';                 // which buildings the cards are for
  let cards = {};                 // building ref -> { row, state, cost, start, stop, setup }
  let schedules = [];
  let timer = 0;

  function problem(text) { relayUI.say(alert, text, true, { plain: true, hide: true }); }
  function of(ref) { return '?building=' + encodeURIComponent(ref); }

  // A refused change leaves its card `stale`, so the reload puts the saved value back.
  async function act(fn, card) {
    problem('');
    try { await fn(); } catch (e) { problem(e.message); if (card) card.stale = true; }
    await load();
  }

  function money(card) {
    const row = card.row;
    if (!row.running || !row.captions_running) return '';
    if (!row.price_per_hour) return 'No transcription price for this service.';
    const hours = row.started_at ? Math.max(0, Date.now() / 1000 - row.started_at) / 3600 : 0;
    return 'Transcription about $' + (row.price_per_hour * hours).toFixed(2) + ' so far, $' + row.price_per_hour.toFixed(2) + ' an hour. Translation is extra.';
  }

  function paint(card) {
    const row = card.row;
    card.state.textContent =row.running ? (row.captions_running ? 'Captioning' : 'Running, captions off') : 'Stopped';
    card.cost.textContent = [row.error || '', money(card)].filter(Boolean).join(' ');
    if (card.start) card.start.disabled = row.running;
    if (card.stop) card.stop.disabled = !row.running;
  }

  function tick(text, checked, disabled, onChange) {
    const input = el('input', { type: 'checkbox', checked: checked, disabled: disabled });
    input.addEventListener('change', function () { onChange(input.checked); });
    return el('label', 'chk', input, el('span', '', text));
  }

  function save(card, patch) {
    return act(function () { return request('PUT', '/api/admin/captions/buildings/' + encodeURIComponent(card.row.ref), patch); }, card);
  }

  function laneField(card) {
    const select = el('select', { disabled: !relayUI.can('audio.manage') }, new Option('Choose a lane', ''));
    for (let n = 1; n <= LANES; n++) select.appendChild(new Option('Lane ' + n, String(n)));
    select.value = card.row.audio_lane;
    select.addEventListener('change', function () { save(card, { audio_lane: select.value }); });
    return relayUI.field('Audio lane', select, 'bcapLane-' + card.row.ref);
  }

  function languages(card) {
    const set = el('fieldset', '', el('legend', '', 'Languages'));
    (card.row.targets || []).forEach(function (t) {
      set.appendChild(tick(t.label, t.enabled, !relayUI.can('targets.manage'), function (on) {
        act(function () { return request('POST', '/api/admin/target/' + encodeURIComponent(t.target) + of(card.row.ref), { enabled: on }); }, card);
      }));
    });
    return set;
  }

  function scheduleTicks(card) {
    const set = el('fieldset', '', el('legend', '', 'Start and stop by these schedules'));
    // What the boxes show, kept until the card is filled again, so two quick ticks are both sent.
    const picked = new Set(card.row.schedules);
    schedules.forEach(function (s) {
      set.appendChild(tick(s.name, picked.has(s.ref), !relayUI.can('schedules.manage'), function (on) {
        if (on) picked.add(s.ref); else picked.delete(s.ref);
        save(card, { schedules: Array.from(picked) });
      }));
    });
    if (!schedules.length) set.appendChild(el('p', 'note', 'No schedules yet. Make one on the Schedules page.'));
    return set;
  }

  async function cueField(card, into) {
    const answer = await request('GET', '/api/admin/schedules').catch(function () { return {}; });
    const cues = answer.cues || [];
    if (!cues.length && !card.row.cue) return;
    const select = el('select', { disabled: !relayUI.can('schedules.manage') }, new Option('Nothing', ''));
    cues.forEach(function (c) { select.appendChild(new Option(c.name, c.id)); });
    if (card.row.cue && !cues.some(function (c) { return c.id === card.row.cue; })) select.appendChild(new Option('Not offered now', card.row.cue));
    select.value = card.row.cue;
    select.addEventListener('change', function () { save(card, { cue: select.value }); });
    into.appendChild(relayUI.field('Start early when this is heard', select, 'bcapCue-' + card.row.ref));
  }

  async function recordings(card, into) {
    if (!relayUI.can('recordings.view')) return;
    const answer = await request('GET', '/api/admin/recordings' + of(card.row.ref));
    into.appendChild(el('h4', '', 'Recordings'));
    if (!answer.runs.length) into.appendChild(el('p', 'note', 'None yet.'));
    answer.runs.forEach(function (run) {
      const href = '/api/admin/recordings/' + encodeURIComponent(run.run_id) + '/export.zip' + of(card.row.ref);
      into.appendChild(el('p', '', el('a', { href: href, text: run.run_id + ' (' + (run.lines || 0) + ' lines)' })));
    });
  }

  // What a card's set-up part shows.
  function settingsOf(row) {
    return JSON.stringify([row.audio_lane, row.targets, row.schedules, row.cue, schedules]);
  }

  async function fill(card) {
    card.filled = settingsOf(card.row);
    card.stale = false;
    // A new box each time: an answer still on its way for the old one lands nowhere.
    const into = el('div');
    card.setup.replaceChild(into, card.setup.lastChild);
    into.append(laneField(card), languages(card), scheduleTicks(card));
    try {
      await cueField(card, into);
      await recordings(card, into);
    } catch (e) { problem(e.message); }
  }

  function viewerLink(row) {
    const href = host + '/' + (row.first ? '' : of(row.ref));
    const qr = el('div', 'qrbox');
    if (typeof qrcode === 'function') {
      const code = qrcode(0, 'M');
      code.addData(href);
      code.make();
      qr.innerHTML = code.createSvgTag({ cellSize: 2, margin: 1, scalable: true });   // drawn from our own link, no server text
    }
    return el('details', '', el('summary', '', 'Viewer link and QR code'), el('p', '', el('a', { href: href, text: href, target: '_blank', rel: 'noopener' })), qr);
  }

  function build(row) {
    const card = { row: row, state: el('span', 'muted'), cost: el('p', 'note') };
    const head = el('div', 'health-head', el('h3', '', row.name), card.state);
    if (relayUI.can('session.control')) {
      const run = function (what) { return function () { act(function () { return request('POST', '/api/admin/' + what + of(card.row.ref), {}); }); }; };
      card.start = relayUI.button('Start', run('start'), 'primary');
      card.stop = relayUI.button('Stop', run('stop'), 'danger');
      head.appendChild(el('div', 'ctl', card.start, card.stop));
    }
    const section = el('section', '', head, card.cost, viewerLink(row));
    if (row.first) {
      section.appendChild(el('p', 'note', 'Its audio lane, languages, schedules and recordings are on the Captions pages.'));
    } else {
      card.setup = el('details', '', el('summary', '', 'Set up and recordings'), el('div'));
      card.setup.addEventListener('toggle', function () { if (card.setup.open) fill(card); });
      section.appendChild(card.setup);
    }
    cards[row.ref] = card;
    return section;
  }

  async function load() {
    let frame;
    try { frame = await request('GET', '/api/admin/captions/buildings'); } catch (e) { problem(e.message); return; }
    box.hidden = !frame.several;
    if (!frame.several) return;
    schedules = frame.schedules;
    const which = JSON.stringify(frame.buildings.map(function (b) { return [b.ref, b.name]; }));
    if (which !== drawn) {
      drawn = which;
      cards = {};
      list.textContent = '';
      frame.buildings.forEach(function (row) { list.appendChild(build(row)); });
    }
    frame.buildings.forEach(function (row) {
      const card = cards[row.ref];
      card.row = row;
      paint(card);
      // An open card follows the saved settings. A change made elsewhere waits while one of its fields has focus.
      if (!card.setup || !card.setup.open) return;
      if (card.stale || (card.filled !== settingsOf(row) && !card.setup.lastChild.contains(document.activeElement))) fill(card);
    });
  }

  async function poll() {
    clearTimeout(timer);
    if (!page.hidden && !document.hidden) await load();
    clearTimeout(timer);
    timer = setTimeout(poll, POLL_MS);
  }

  async function start() {
    const state = await request('GET', '/api/admin/state').catch(function () { return {}; });
    // The LAN address, as on Viewer links: 127.0.0.1 works only on this machine.
    const urls = (state.urls || []).filter(function (u) { return u.indexOf('127.0.0.1') === -1; });
    host = (urls[0] || location.origin).replace(/\/+$/, '');
    poll();
  }

  window.addEventListener('hashchange', function () { setTimeout(poll, 0); });
  start();
}());
