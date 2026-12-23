/* The Song key out admin page (#151): the last key sent, whether the links are up, and where keys go. Loaded by
   admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-songkey')) return;
  const $ = R.$;
  const can = relayUI.can;
  const send = relayUI.api;
  function showError(text) { $('skErr').textContent = text || ''; $('skErr').hidden = !text; }

  const BASE = '/api/admin/song-key';
  const FIELDS = ['skPc', 'skPro', 'skType', 'skOscHost', 'skOscPort', 'skMidi', 'skRtpHost', 'skRtpPort', 'skChannel', 'skCc'];
  const LINKS = { up: 'connected', waiting: 'waiting for it', refused: 'refused by the other machine', unreachable: 'not reachable' };
  let editing = false;

  function options(ports, chosen) {
    const names = [''].concat(ports);
    if (chosen && names.indexOf(chosen) < 0) names.push(chosen);
    $('skMidi').replaceChildren.apply($('skMidi'), names.map(function (n) {
      return relayUI.el('option', { value: n }, n || 'None');
    }));
    $('skMidi').value = chosen;
  }

  function draw(s) {
    const c = s.settings;
    if (!editing) {
      $('skPc').checked = c.planning_center; $('skPro').checked = c.propresenter; $('skType').value = c.service_type;
      $('skOscHost').value = c.osc_host; $('skOscPort').value = c.osc_port; $('skRtpHost').value = c.rtp_host;
      $('skRtpPort').value = c.rtp_port; $('skChannel').value = c.channel; $('skCc').value = c.cc === null ? '' : c.cc;
      options(s.midi_ports || [], c.midi_port);
    }
    const last = s.last;
    $('skSum').textContent = last ? last.key : 'nothing sent';
    $('skLast').textContent = (last
      ? last.key + (last.title ? ' for ' + last.title : '') + ', ' + last.source + ', ' + new Date(last.at * 1000).toLocaleTimeString()
      : 'No key has been sent.') + (last && last.missed && last.missed.length ? '. Not sent: ' + last.missed.join(', ') + '.' : '')
      + (s.unread ? ' ' + s.unread : '');
    const links = [];
    if (s.midi !== 'off') links.push('MIDI port: ' + LINKS[s.midi] + '.');
    if (s.rtp !== 'off') links.push('rtpMIDI: ' + LINKS[s.rtp] + '.');
    if (s.osc_problem) links.push(s.osc_problem);
    $('skLink').textContent = links.join(' ');
    FIELDS.concat(['skSave']).forEach(function (id) { $(id).disabled = !can('song_key.manage'); });
    $('skSend').disabled = $('skKey').disabled = !can('song_key.control');
  }

  let shown = '';
  function show(s) { shown = JSON.stringify(s); draw(s); }
  async function refresh() {
    try {
      const s = await send('GET', BASE);
      if (JSON.stringify(s) !== shown) show(s);
    } catch (e) { /* the page keeps what it shows */ }
  }
  FIELDS.forEach(function (id) { $(id).oninput = function () { editing = true; }; });
  $('skSave').onclick = async function () {
    showError('');
    try {
      const s = await send('PUT', BASE + '/settings', {
        planning_center: $('skPc').checked, propresenter: $('skPro').checked, service_type: $('skType').value,
        osc_host: $('skOscHost').value, osc_port: +$('skOscPort').value || 9000, midi_port: $('skMidi').value,
        rtp_host: $('skRtpHost').value, rtp_port: +$('skRtpPort').value || 5004, channel: +$('skChannel').value || 1,
        cc: $('skCc').value === '' ? null : +$('skCc').value });
      editing = false; show(s);
    } catch (e) { showError(e.message); }
  };
  $('skSend').onclick = async function () {
    showError('');
    try { show(await send('POST', BASE + '/send', { key: $('skKey').value })); } catch (e) { showError(e.message); }
  };
  refresh();
  setInterval(function () { if (!document.hidden && !$('page-songkey').hidden) refresh(); }, 2000);
})();
