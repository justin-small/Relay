/* The Spare server page (#1136): pair a second computer that copies this Relay and takes over by itself, see how it is,
   switch to it, and set what the two share. Loaded after admin.js. Everything from the server is set as text. */
(function () {
  const U = window.relayUI;
  const g = function (id) { return document.getElementById(id); };
  if (!U || !g('page-spare')) return;
  const el = U.el;
  const api = U.client({});
  const msg = g('spareMsg');
  const fail = function (text) { U.say(msg, text, !!text, { hide: true }); };
  const tell = function (text) { U.say(msg, text, false, { hide: true }); };
  const act = U.buttons(fail);
  let filled = false;

  function when(at) {
    if (!at) return 'Not yet';
    const s = Date.now() / 1000 - at;
    return s < 60 ? 'Less than a minute ago' : new Date(at * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
  }

  function state(peer) {
    if (!peer.online) return U.pill('Does not answer', 'err');
    if (!peer.ready) return U.pill('Copying', 'warn');
    return peer.problems.length ? U.pill('Ready, with problems', 'warn') : U.pill('Ready to take over', 'on');
  }

  /* What would not work on one computer, and the command that clears it. */
  function problems(who, side) {
    if (!side.problems.length) return null;
    return el('div', '', el('b', '', who),
      el('ul', 'sub', side.problems.map(function (p) { return el('li', '', p); })),
      side.permit ? el('p', 'mono', side.permit) : null);
  }

  const swap = act('Switch to the spare', async function () {
    if (!(await U.confirm('Switch to the spare now? Captions and every connection stop for some seconds, then go on there. This computer becomes the spare.'))) return;
    await api('POST', '/api/admin/spare/switch', {});
    tell('Switching. This page comes back when the other computer is in charge.');
  });

  function draw(d) {
    const peer = d.peer;
    g('sparePair').hidden = !!peer;
    g('spareNow').hidden = !peer;
    if (peer) {
      const dl = g('spareFacts');
      dl.textContent = '';
      U.kv(dl, 'Spare', peer.name);
      U.kv(dl, 'State', state(peer));
      U.kv(dl, 'Address', peer.addresses.join(', '));
      U.kv(dl, 'Version', peer.version);
      U.kv(dl, 'Last whole copy', when(peer.copied));
      U.kv(dl, 'Network check', d.witness ? 'Answers' : 'Does not answer');
    }
    const wrong = g('spareProblems');
    wrong.textContent = '';
    [problems('On ' + d.me.name, d.me), peer ? problems('On ' + peer.name, peer) : null].forEach(function (n) { if (n) wrong.appendChild(n); });
    wrong.hidden = !wrong.childNodes.length;
    if (!filled) fill(d.settings);
  }

  function deviceRow(one, other) {
    const input = function (label, value) { return el('input', { type: 'text', maxLength: 200, 'aria-label': label, value: value }); };
    const row = el('div', 'ctl', input('Device on one computer', one), input('Device on the other computer', other));
    row.appendChild(act('Remove', function () { row.remove(); }, 'sm'));
    g('spareDevices').appendChild(row);
  }

  function fill(s) {
    filled = true;
    g('spareAddress').value = s.address;
    g('spareWitnesses').value = s.witnesses.join(', ');
    g('spareDevices').textContent = '';
    s.devices.forEach(function (p) { deviceRow(p[0], p[1]); });
  }

  async function load() {
    try { draw(await api('GET', '/api/admin/spare')); }
    catch (e) { fail(e.message); }
  }

  g('spareActs').append(swap, act('Remove the spare', async function () {
    if (!(await U.confirm('Remove the spare? Nothing takes over from this computer any more. The other computer sets its copy aside and starts as a new install.', { danger: true }))) return;
    await api('DELETE', '/api/admin/spare');
    load();
  }, 'danger'));

  g('spareCodeActs').appendChild(act('Make a pairing code', async function () {
    const made = await api('POST', '/api/admin/spare/code', {});
    // A page open on this computer has an address no other computer can use.
    const own = /^(127\.|localhost$|\[?::1\]?$)/.test(location.hostname);
    g('spareCode').textContent = made.code;
    g('spareCodeNote').textContent = 'Address: ' + (own && made.address ? made.address : location.host) + '. Use the code within ' +
      Math.round(made.expires_in / 60) + ' minutes. It works once.';
    g('spareCodeBox').hidden = false;
  }, 'primary'));

  g('spareSetActs').append(
    act('Add a pair of devices', function () { deviceRow('', ''); }),
    act('Save', async function () {
      const devices = Array.from(g('spareDevices').children).map(function (row) {
        return Array.from(row.querySelectorAll('input')).map(function (i) { return i.value.trim(); });
      }).filter(function (p) { return p[0] || p[1]; });
      const witnesses = g('spareWitnesses').value.split(',').map(function (w) { return w.trim(); }).filter(Boolean);
      const d = await api('POST', '/api/admin/spare/settings', { address: g('spareAddress').value.trim(), witnesses: witnesses, devices: devices });
      filled = false;
      draw(d);
      tell('Saved.');
    }, 'primary'));

  const here = function () { return location.hash === '#spare'; };
  window.addEventListener('hashchange', function () { if (here()) load(); });
  setInterval(function () { if (here() && !document.hidden) load(); }, 3000);
  if (here()) load();
})();
