/* The Power page (#1142): each Furman sequencer's outlets and readings, the sequence buttons and which connection is used. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-furman')) return;
  const $ = R.$;
  const { api, el } = relayUI;
  const control = relayUI.can('furman.control');
  const manage = relayUI.can('furman.manage');
  const showError = relayUI.note($('furmanErr'));
  let editing = false;
  let loaded = false;   // the choices on the page are the saved ones: until then Save would replace them with nothing

  const has = (v, unit) => (v === null || v === undefined ? '' : v + unit);

  async function send(body, question) {
    if (question && !await relayUI.confirm(question, { danger: true })) return;
    await api('POST', '/api/admin/furman/control', body);
    await refresh();
  }
  const act = relayUI.buttons(showError);
  const sequence = (unit, where) => [
    act('Sequence on', () => send({ action: 'sequence_on', unit: unit })),
    ' ',
    act('Sequence off', () => send({ action: 'sequence_off', unit: unit }, 'Sequence ' + where + ' off? Its outlets lose power.')),
    ' ',
    act('All off', () => send({ action: 'all_off', unit: unit }, 'Switch every outlet on ' + where + ' off at once?'), 'danger'),
  ];

  function state(u) {
    if (u.lost) return relayUI.pill('not answering', 'warn');
    if (u.protect_fault) return relayUI.pill('protection fault: ' + u.protect, 'warn');
    if (u.forced_off) return relayUI.pill('forced off', 'warn');
    if (u.key_out) return relayUI.pill('key switch: ' + u.key, 'warn');
    return u.waiting ? relayUI.pill('not asked yet') : relayUI.pill('ready', 'on');
  }

  function unitBox(u) {
    const facts = [u.model, has(u.volts, ' V'), has(u.amps, ' A'), has(u.watts, ' W'),
      u.serial && 'serial ' + u.serial, u.firmware && 'firmware ' + u.firmware].filter(Boolean).join(' · ');
    const outlets = u.outlets.map(function (on, i) {
      const n = i + 1;
      const word = on === null ? 'unknown' : (on ? 'on' : 'off');
      const line = el('div', { class: 'ctl' }, relayUI.pill('DELAY ' + n + ': ' + word, on ? 'on' : ''));
      if (control) {
        line.append(' ', act('On', () => send({ action: 'bank_on', unit: u.unit, outlet: n })), ' ',
          act('Off', () => send({ action: 'bank_off', unit: u.unit, outlet: n }, 'Switch DELAY ' + n + ' on ' + u.name + ' off?')));
      }
      return line;
    });
    const box = el('div', {}, el('div', { class: 'ctl' }, el('strong', {}, u.name), ' ', state(u), ' ' + facts), outlets);
    if (control) box.append(el('div', { class: 'ctl' }, sequence(u.unit, u.name)));
    return box;
  }

  function draw(s) {
    const chosen = !!s.connection;
    $('furmanChain').replaceChildren(...(control && s.units.length > 1 ? [el('strong', {}, 'Whole chain'), ' ', ...sequence(null, 'the whole chain')] : []));
    let empty = 'No sequencer has answered yet.';
    if (!chosen) empty = 'Choose the connection the sequencer is on.';
    else if (s.missing) empty = 'The chosen connection no longer exists.';
    else if (s.lost) empty = 'No sequencer is answering. Check the cable and serial server, DIP switch 8 and the key switch. ' + (s.link_error || '');
    $('furmanUnits').replaceChildren(...(s.units.length ? s.units.map(unitBox) : [el('p', { class: 'note' }, empty)]));
    const bad = s.units.filter((u) => u.lost || u.protect_fault || u.forced_off || u.key_out).length;
    $('furmanSum').textContent = !s.units.length ? '' : (bad ? bad + ' need attention' : 'all well');
    const said = s.events.map((e) => ({ at: e.at, text: e.name + ' ' + e.what }))
      .concat(s.device_events.map((e) => ({ at: e.at, text: 'The sequencer said: ' + e.line }))).sort((a, b) => b.at - a.at);
    $('furmanEvents').replaceChildren(...(said.length ? said.map((e) =>
      el('div', {}, new Date(e.at * 1000).toLocaleString() + ' — ' + e.text)) : [el('p', { class: 'note' }, 'Nothing since Relay started watching.')]));
    const trouble = [s.network, s.line_wrong ? 'The serial port is not set to 19200 8N1 with no flow control.' : ''].filter(Boolean).join(' ');
    if (trouble) showError(trouble);
    $('furmanNoButton').textContent = s.button_missing ? 'There is no alert button named ' + s.button + ', so nothing flashes. Choose one below.' : '';
    $('furmanNoButton').hidden = !s.button_missing;
    if (editing) return;
    loaded = true;
    const connections = s.connections.map((c) => el('option', { value: c.id }, c.name));
    if (s.missing) connections.push(el('option', { value: s.connection }, 'A connection that was deleted'));
    $('furmanConnection').replaceChildren(el('option', { value: 0 }, 'None'), ...connections);
    $('furmanConnection').value = s.connection;
    $('furmanEvery').value = s.interval_s;
    const names = s.buttons.some((n) => n.toLowerCase() === s.button.toLowerCase()) || !s.button ? s.buttons : s.buttons.concat(s.button);
    $('furmanButton').replaceChildren(el('option', { value: '' }, 'None'), ...names.map((n) => el('option', { value: n }, n)));
    $('furmanButton').value = names.find((n) => n.toLowerCase() === s.button.toLowerCase()) || '';
    ['furmanConnection', 'furmanEvery', 'furmanButton', 'furmanSave', 'furmanDiscover', 'furmanEnumerate'].forEach(function (id) { $(id).disabled = !manage; });
  }

  async function refresh() {
    try { draw(await api('GET', '/api/admin/furman')); } catch (e) { showError(e.message); }
  }
  ['furmanConnection', 'furmanEvery', 'furmanButton'].forEach(function (id) { $(id).oninput = function () { editing = true; }; });
  $('furmanSave').onclick = async function () {
    if (!loaded) return showError('The settings have not loaded yet.');
    showError('');
    try {
      const s = await api('PUT', '/api/admin/furman/settings', { connection: +$('furmanConnection').value,
        interval_s: +$('furmanEvery').value, button: $('furmanButton').value });
      editing = false;
      draw(s);
    } catch (e) { showError(e.message); }
  };
  $('furmanDiscover').onclick = async function () {
    showError('');
    try { draw(await api('POST', '/api/admin/furman/discover')); } catch (e) { showError(e.message); }
  };
  $('furmanEnumerate').onclick = async function () {
    if (!await relayUI.confirm('Give every sequencer in the chain its number again? Do this after rewiring the chain.')) return;
    showError('');
    try { draw(await api('POST', '/api/admin/furman/enumerate')); } catch (e) { showError(e.message); }
  };
  refresh();
  setInterval(function () { if (!document.hidden && !$('page-furman').hidden) refresh(); }, 3000);
})();
