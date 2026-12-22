/* The UPS monitoring page (#710): each UPS's battery and load, and which ones are watched. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-ups')) return;
  const $ = R.$;
  const { api, el } = relayUI;
  const STATUS = { waiting: 'not asked yet', lost: 'not answering', low: 'battery low', battery: 'on battery',
    mains: 'mains', bypass: 'bypass', unknown: 'unknown' };
  const manage = relayUI.can('ups.manage');
  let editing = false;
  let loaded = false;   // the rows on the page are the saved ones: until then Save would replace them with nothing

  function showError(text) { $('upsErr').textContent = text || ''; $('upsErr').hidden = !text; }
  const has = (v, unit) => (v === null || v === undefined ? '' : v + unit);

  function unitRow(u) {
    const box = (name, label, value, attrs) => relayUI.field(label,
      el('input', Object.assign({ value: value, 'data-k': name }, attrs || {})), 'ups-' + name + '-' + Math.random().toString(36).slice(2, 8));
    const row = el('div', { class: 'row', 'data-unit': '1' }, box('name', 'Name', u.name || '', { maxlength: 60 }),
      box('host', 'Address', u.host || '', { maxlength: 253 }), box('port', 'Port', u.port || 161, { type: 'number', min: 1, max: 65535 }));
    if (manage) row.append(relayUI.button('Remove', function () { row.remove(); editing = true; }));
    row.addEventListener('input', function () { editing = true; });
    return row;
  }

  function draw(s) {
    $('upsNow').replaceChildren(...(s.units.length ? s.units.map(function (u) {
      const facts = [u.model, has(u.charge, '% charged'), has(u.minutes, ' min left'), has(u.load, '% load')].filter(Boolean).join(' · ');
      return el('div', { class: 'ctl' }, el('strong', {}, u.name), ' ',
        relayUI.pill(STATUS[u.status] || u.status, u.status === 'mains' ? 'ok' : (u.status === 'waiting' ? '' : 'warn')), ' ' + facts);
    }) : [el('p', { class: 'note' }, 'No UPS is being watched yet.')]));
    const bad = s.units.filter((u) => ['lost', 'low', 'battery'].includes(u.status)).length;
    $('upsSum').textContent = !s.units.length ? '' : (bad ? bad + ' need attention' : 'all well');
    $('upsEvents').replaceChildren(...(s.events.length ? s.events.map((e) =>
      el('div', {}, new Date(e.at * 1000).toLocaleString() + ' — ' + e.name + ' ' + e.what)) : [el('p', { class: 'note' }, 'Nothing since Relay started watching.')]));
    showError(s.network);
    $('upsNoButton').textContent = s.button_missing ? 'There is no alert button named ' + s.button + ', so nothing flashes. Choose one below.' : '';
    $('upsNoButton').hidden = !s.button_missing;
    if (editing) return;
    loaded = true;
    $('upsUnits').replaceChildren(...s.units.map(unitRow));
    $('upsEvery').value = s.interval_s;
    $('upsLow').value = s.low_pct;
    const names = s.buttons.some((n) => n.toLowerCase() === s.button.toLowerCase()) || !s.button ? s.buttons : s.buttons.concat(s.button);
    $('upsButton').replaceChildren(el('option', { value: '' }, 'None'), ...names.map((n) => el('option', { value: n }, n)));
    $('upsButton').value = names.find((n) => n.toLowerCase() === s.button.toLowerCase()) || '';
    $('upsCommunity').placeholder = s.has_community ? 'saved (leave empty to keep it)' : 'public';
    ['upsAdd', 'upsSave', 'upsEvery', 'upsLow', 'upsButton', 'upsCommunity', 'upsForget'].forEach(function (id) { $(id).disabled = !manage; });
  }

  async function refresh() {
    try { draw(await api('GET', '/api/admin/ups')); } catch (e) { showError(e.message); }
  }
  ['upsEvery', 'upsLow', 'upsButton', 'upsCommunity', 'upsForget'].forEach(function (id) { $(id).oninput = function () { editing = true; }; });
  $('upsAdd').onclick = function () { $('upsUnits').append(unitRow({})); editing = true; };
  $('upsSave').onclick = async function () {
    if (!loaded) return showError('The UPS settings have not loaded yet.');
    const units = Array.from($('upsUnits').querySelectorAll('[data-unit]'), function (row) {
      const read = (k) => row.querySelector('[data-k="' + k + '"]').value.trim();
      return { name: read('name'), host: read('host'), port: +read('port') || 161 };
    });
    try {
      const s = await api('PUT', '/api/admin/ups/settings', { units: units, community: $('upsCommunity').value, clear_community: $('upsForget').checked,
        interval_s: +$('upsEvery').value, low_pct: +$('upsLow').value, button: $('upsButton').value.trim() });
      editing = false;
      $('upsCommunity').value = '';
      $('upsForget').checked = false;
      draw(s);
    } catch (e) { showError(e.message); }
  };
  refresh();
  setInterval(function () { if (!document.hidden && !$('page-ups').hidden) refresh(); }, 3000);
})();
