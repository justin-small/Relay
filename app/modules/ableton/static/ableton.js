/* The Ableton Live page: what Live is doing, its song markers, scenes and mixer, and the controls. Ids start "abl":
   the admin page holds every module's page at once, and "ab" is the audio bus's. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-ableton')) return;
  const $ = R.$;
  const { api, el } = relayUI;
  const control = relayUI.can('ableton.control');
  const manage = relayUI.can('ableton.manage');
  const showError = relayUI.note($('ablErr'));
  let live = null;
  let editing = false;
  let setsAsked = false;

  const send = (op, args) => api('POST', '/api/admin/ableton/control', Object.assign({ op: op }, args || {}));
  const app = (action, name) => api('POST', '/api/admin/ableton/app', { action: action, name: name || '' });
  const button = relayUI.buttons(showError);
  // Live's beats are quarter notes: a bar of 6/8 is three of them.
  const beatsPerBar = () => { const s = live && live.song && live.song.sig; return (s && s[0] * 4 / s[1]) || 4; };
  const barOf = (beats) => 1 + Math.floor(beats / beatsPerBar() + 1e-6);

  function drawState(s) {
    const song = s.song || {};
    $('ablSum').textContent = s.bridge ? (s.live ? 'Live ' + s.live : '') + (s.set ? ' · ' + s.set : '') : '';
    const bits = [relayUI.pill(!s.helper ? 'no helper' : (s.bridge ? 'answering' : (s.running ? 'open, no script' : 'not open')),
      s.bridge ? 'on' : (s.helper ? 'warn' : 'idle'))];
    // Live can answer that it is there and still fail to describe the song.
    if (s.bridge && s.song) {
      bits.push(' ', relayUI.pill(song.is_playing ? 'playing' : 'stopped', song.is_playing ? 'on' : 'idle'),
        ' ' + song.tempo + ' BPM · ' + (song.sig || []).join('/'));
      bits.push(el('p', {}, el('strong', {}, 'Section: '), s.section || 'before the first marker',
        s.next ? ' · next: ' + s.next.name + ' at bar ' + barOf(s.next.beats) : ''));
    } else if (!s.helper) {
      bits.push(el('p', { class: 'note' }, 'No Relay Helper with Ableton Live is connected. Run relay-helper ableton on the Live computer.'));
    }
    $('ablState').replaceChildren(...bits);
    showError(s.helper ? s.error : '');
    if (!editing && document.activeElement !== $('ablTempo') && song.tempo) $('ablTempo').value = song.tempo;
  }

  function drawTransport(s) {
    const on = control && s.bridge;
    $('ablTransport').replaceChildren(
      button('Play', () => send('play'), 'primary'), button('Stop', () => send('stop')),
      button('Stop all clips', () => send('stop_all'), 'quiet'));
    $('ablApp').replaceChildren(
      button('Open Live', () => app('launch'), 'quiet'),
      button('Quit Live', async function () {
        if (await relayUI.confirm('Quit Ableton Live on its computer? It will ask there about unsaved work.')) await app('quit');
      }, 'danger'),
      button('Open this Set', function () {
        if (!$('ablSets').value) throw new Error('Choose a Set first.');
        return app('open', $('ablSets').value);
      }, 'quiet'));
    $('ablTransport').querySelectorAll('button').forEach((b) => { b.disabled = !on; });
    $('ablApp').querySelectorAll('button').forEach((b) => { b.disabled = !control || !s.helper; });
    $('ablTempo').disabled = !on;
  }

  function drawCues(s) {
    const cues = ((s.song && s.song.cues) || []).slice().sort((a, b) => a[1] - b[1]);
    // Of two markers with the section's name, the one the playhead has reached is "now".
    const time = (s.song || {}).time;
    const now = cues.reduce((found, c, i) => (c[0] === s.section && !(c[1] > time + 1e-6) ? i : found), -1);
    $('ablCues').replaceChildren(...(cues.length ? cues.map(function (c, i) {
      return el('div', { class: 'ctl' }, el('strong', {}, c[0]), ' bar ' + barOf(c[1]) + ' ',
        i === now ? relayUI.pill('now', 'on') : '',
        control ? button('Jump', () => send('jump_to_cue', { name: c[0], time: c[1] }), 'sm') : '');
    }) : [el('p', { class: 'note' }, s.bridge ? 'This Set has no markers yet.' : 'Live is not answering.')]));
    $('ablCueAdd').disabled = !control || !s.bridge;
  }

  function drawScenes(s) {
    const scenes = s.scenes || [];
    $('ablScenes').replaceChildren(...scenes.map((sc, i) => button(sc.name || 'Scene ' + (i + 1), () => send('fire_scene', { index: i }), 'sm')));
    $('ablScenes').querySelectorAll('button').forEach((b) => { b.disabled = !control; });
  }

  let dragging = false;
  function drawMixer(s) {
    // Not redrawn under a hand dragging a fader.
    if (dragging) return;
    $('ablMixer').replaceChildren(...(s.tracks || []).map(function (t, i) {
      const fader = el('input', { type: 'range', min: 0, max: 1, step: 0.01, value: t.volume, disabled: !control, 'aria-label': t.name + ' volume' });
      fader.addEventListener('input', () => { dragging = true; });
      fader.addEventListener('pointerdown', () => { dragging = true; });
      ['pointerup', 'pointercancel', 'blur'].forEach((type) => fader.addEventListener(type, () => { dragging = false; }));
      fader.addEventListener('change', () => {
        dragging = false;
        send('set_mixer', { track: i, volume: +fader.value }).catch((e) => showError(e.message));
      });
      const toggle = (key, label) => button(label, () => send('set_mixer', { track: i, [key]: !t[key] }), t[key] ? 'primary sm' : 'sm');
      return el('div', { class: 'ctl' }, el('strong', {}, t.name || 'Track ' + (i + 1)), ' ', fader,
        t.meter ? el('meter', { min: 0, max: 1, value: Math.max(t.meter[0], t.meter[1]) }) : '',
        t.mute === null ? '' : toggle('mute', 'Mute'), t.solo === null ? '' : toggle('solo', 'Solo'));
    }));
  }

  function draw(s) {
    live = s;
    if (s.helper && s.sets_folder && !setsAsked) { setsAsked = true; sets(); }
    drawState(s);
    drawTransport(s);
    drawCues(s);
    drawScenes(s);
    drawMixer(s);
    if (!editing) {
      $('ablEvery').value = s.poll_s;
      $('ablAnnounce').checked = !!s.announce;
    }
    ['ablEvery', 'ablAnnounce', 'ablSave'].forEach((id) => { $(id).disabled = !manage; });
  }

  async function sets() {
    try {
      const out = await api('GET', '/api/admin/ableton/sets');
      $('ablSets').replaceChildren(el('option', { value: '' }, 'Choose a Set'), ...out.sets.map((n) => el('option', { value: n }, n)));
    } catch (e) { setsAsked = false; showError(e.message); }   // asked again at the next refresh
  }

  async function refresh() {
    try { draw(await api('GET', '/api/admin/ableton')); } catch (e) { showError(e.message); }
  }
  $('ablTempo').onchange = () => send('set_tempo', { bpm: +$('ablTempo').value }).catch((e) => showError(e.message));
  $('ablCueAdd').onclick = () => send('add_cue', { name: $('ablCueName').value.trim(), time: ($('ablCueBar').value - 1) * beatsPerBar() })
    .then(() => { $('ablCueName').value = ''; }).catch((e) => showError(e.message));
  ['ablEvery', 'ablAnnounce'].forEach((id) => { $(id).oninput = () => { editing = true; }; });
  $('ablSave').onclick = async function () {
    try {
      draw(await api('PUT', '/api/admin/ableton/settings', { poll_s: +$('ablEvery').value, announce: $('ablAnnounce').checked }));
      editing = false;
    } catch (e) { showError(e.message); }
  };
  refresh();
  setInterval(function () { if (relayUI.shown($('page-ableton'))) refresh(); }, 2000);
})();
