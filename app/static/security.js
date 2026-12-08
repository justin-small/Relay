/* The Security page (#691): which protections the server has on, the limits it holds requests to, who is locked out and what it
   has refused. Read-only. Loaded after admin.js and uses what it shares (window.RelayAdmin). Everything from the server is
   set as text. The page refreshes while it is open. */
(function () {
  const A = window.RelayAdmin;
  const g = function (id) { return document.getElementById(id); };
  if (!A || !g('page-security')) return;
  const el = A.el;
  const EVERY = 10000;
  let timer = 0;

  function size(n) {
    if (n >= 1073741824) return (n / 1073741824) + ' GiB';
    if (n >= 1048576) return (n / 1048576) + ' MiB';
    if (n >= 1024) return (n / 1024) + ' KiB';
    return n + ' bytes';
  }

  function rate(r) { return r.count + ' per ' + (r.seconds % 60 === 0 ? (r.seconds / 60) + ' min' : r.seconds + ' s'); }

  function rows(body, list, cols, empty) {
    body.textContent = '';
    if (!list.length) {
      const td = el('td', 'muted', empty);
      td.colSpan = cols;
      const tr = el('tr');
      tr.appendChild(td);
      body.appendChild(tr);
      return;
    }
    list.forEach(function (cells) {
      const tr = el('tr');
      cells.forEach(function (c) { tr.appendChild(typeof c === 'string' ? el('td', '', c) : c); });
      body.appendChild(tr);
    });
  }

  function when(sec) { return new Date(sec * 1000).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'medium' }); }

  function show(d) {
    rows(g('secProtections'), d.protections.map(function (p) {
      return [p.label, el('td', p.on ? '' : 'failed', p.on ? 'On' : 'Off'), p.detail];
    }), 3, '');
    const l = d.limits;
    rows(g('secLimits'), [
      ['Request body', size(l.body_bytes)],
      ['Upload', size(l.upload_bytes) + ' on ' + l.upload_prefixes.join(', ')],
      ['Request headers', size(l.header_bytes) + '; ' + l.header_timeout_s + ' s to send them, and the same idle'],
      ['Body with no data', l.body_timeout_s + ' s'],
      ['Connections', l.conns_per_peer + ' per address, ' + l.conns_total + ' in all'],
      ['Sign-in', rate(l.rate.login) + ' per address'],
      ['Refused API tokens', rate(l.rate.token) + ' per address'],
      ['Pairing', rate(l.rate.pairing) + ' per address'],
      ['Page files', rate(l.rate.static) + ' per address'],
      ['Every other route', rate(l.rate.default) + ' per address'],
      ['Signed-in Owner or Admin, on top of that', rate(l.rate.operator) + ' per address'],
      ['Host names answered', d.hosts.join(', ')],
      ['Other sites allowed', l.allowed_origins.length ? l.allowed_origins.join(', ') : 'None']
    ], 2, '');
    rows(g('secLockouts'), d.lockouts.map(function (k) {
      return [k.who, k.kind === 'account' ? 'Account' : 'Address', Math.ceil(k.seconds / 60) + ' min'];
    }), 3, 'Nobody.');
    const r = d.rejections;
    g('secCounts').textContent = r.total ? r.counts.filter(function (c) { return c.count; })
      .map(function (c) { return c.label + ': ' + c.count; }).join(' · ') + ' (since Relay started)' : 'Nothing has been refused since Relay started.';
    rows(g('secRecent'), r.recent.map(function (e) { return [when(e.at), e.label, e.peer, e.path]; }), 4, 'Nothing refused.');
  }

  async function load() {
    try { show(await A.api('/api/admin/security')); } catch (e) { A.alertMsg(e.message); }
  }

  function tick() {
    clearTimeout(timer);
    if (location.hash === '#security') { load(); timer = setTimeout(tick, EVERY); }
  }

  window.addEventListener('hashchange', tick);
  tick();
})();
