/* The network discovery page (#709): the ranges searched, and every device that has answered with when it last did. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-discovery')) return;
  const $ = R.$;
  const { api, el } = relayUI;
  const manage = relayUI.can('network_discovery.manage');
  let editing = false;

  function showError(text) { $('ndErr').textContent = text || ''; $('ndErr').hidden = !text; }

  function device(d) {
    const heard = d.neighbours.map((n) => 'port ' + n.port + ': ' + (n.name || 'unnamed') + (n.their ? ' (' + n.their + ')' : '')).join(', ');
    return el('div', {}, el('strong', {}, d.name || d.ips[0] || d.macs[0] || 'Unnamed'), ' ', d.ips.join(', '),
      el('div', { class: 'note' }, [d.descr, d.macs[0], heard && 'LLDP ' + heard, d.note,
        'last seen ' + new Date(d.last * 1000).toLocaleString()].filter(Boolean).join(' · ')));
  }

  function draw(s) {
    $('ndSum').textContent = s.searching ? 'searching' : (s.found.length ? s.found.length + ' devices' : '');
    $('ndFound').replaceChildren(...(s.found.length ? s.found.map(device) : [el('p', { class: 'note' }, 'Nothing has answered yet.')]));
    showError(s.network || (s.left_out ? s.left_out + ' addresses in these ranges are past what Relay searches. Narrow the ranges.' : ''));
    ['ndRanges', 'ndCommunity', 'ndEvery', 'ndSave', 'ndSearch', 'ndForget'].forEach(function (id) { $(id).disabled = !manage; });
    if (editing) return;
    $('ndRanges').value = s.ranges.join('\n');
    $('ndEvery').value = s.every_min;
    $('ndCommunity').placeholder = s.has_community ? 'saved (leave empty to keep it)' : 'public';
  }

  async function send(method, path, body) {
    try { draw(await api(method, path, body)); return true; } catch (e) { showError(e.message); return false; }
  }
  const refresh = () => send('GET', '/api/admin/discovery');

  ['ndRanges', 'ndCommunity', 'ndEvery'].forEach(function (id) { $(id).oninput = function () { editing = true; }; });
  $('ndSave').onclick = async function () {
    const body = { ranges: $('ndRanges').value.split(/[\s,]+/).filter(Boolean), community: $('ndCommunity').value, every_min: +$('ndEvery').value };
    editing = false;
    if (await send('PUT', '/api/admin/discovery/settings', body)) $('ndCommunity').value = '';
    else editing = true;
  };
  $('ndSearch').onclick = () => send('POST', '/api/admin/discovery/search', {});
  $('ndForget').onclick = async function () {
    if (await relayUI.confirm('Forget every device discovery has found?')) send('DELETE', '/api/admin/discovery/found');
  };
  refresh();
  setInterval(function () { if (!document.hidden && !$('page-discovery').hidden) refresh(); }, 3000);
})();
