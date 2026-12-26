/* The Signal map admin page (#262): the pasted patch list against the live Dante routing.
   Loaded by admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-signalmap')) return;
  const $ = R.$;
  const el = relayUI.el;
  const can = relayUI.can;
  const send = relayUI.client({ cache: 'no-store' });
  const showError = relayUI.note('smErr');
  const button = relayUI.buttons(showError);

  const STATE = {
    ok: ['received', 'on'], unsubscribed: ['nobody receives it', 'warn'], broken: ['cannot resolve', 'err'],
    offline: ['device silent', 'err'], missing: ['not on Dante', 'err'], unknown: ['not checked', 'idle'],
    ambiguous: ['more than one match', 'warn']
  };

  let view = 'table';
  let opened = false;  // a file is in the box and not saved yet
  const EDGE = { ok: 'ok', unsubscribed: 'warn', broken: 'err', offline: 'err', missing: 'err', unknown: '', ambiguous: 'warn' };

  function node(cls, title, sub) { return el('div', 'smnode ' + cls, el('b', '', title), sub ? el('small', '', sub) : ''); }
  function edge(cls, text) { return el('div', 'smedge ' + cls, text ? el('small', '', text) : ''); }

  function via(live) {
    const v = live.via;
    return v ? v.switch + ' port ' + v.port + (v.label ? ' (' + v.label + ')' : '') : '';
  }

  function heardBy(list) { return list.map(function (x) { return x.device + ' ' + x.channel; }).join(', '); }

  /* What tells one channel of an ambiguous name from another: its device, address, switch port and who receives it. */
  function candidate(c) {
    return [c.source, c.ips.join(', '), c.model, via(c), c.missed ? 'not found by the last look' : c.reachable === false ? 'does not answer' : '',
      c.receivers.length ? 'received by ' + heardBy(c.receivers) : 'nobody receives it'].filter(Boolean).join(' · ');
  }

  function when(epoch) { return epoch ? new Date(epoch * 1000).toLocaleString() : 'at an unknown time'; }

  /* An imported list is the desk as it was when its show was read, so it says when that was. */
  function origin(o) {
    if (!o) return '';
    return 'From ' + o.name + '\'s show file' + (o.file ? ' ' + o.file : '') + ', read ' + when(o.read_at) + '. Changes on the desk since then are not in it. '
      + (o.newer ? 'A newer show has been read for this desk: click Use this patch to take it. ' : '');
  }

  /* One line per patched channel: patch -> Dante channel -> receivers. A receive channel that is set to the
     channel but cannot find it gets a red edge, so the break shows on the link where it is. */
  function graph(s) {
    const box = $('smGraph');
    box.replaceChildren();
    (s.rows || []).forEach(function (r) {
      const live = r.live;
      const st = STATE[live.state] || STATE.unknown;
      const src = node('', r.name, [r.ch ? 'CH ' + r.ch : '', r.port, r.socket, r.upstream].filter(Boolean).join(' / '));
      const cls = EDGE[live.state] || '';
      const tx = live.source ? node(cls, live.source, via(live)) : node(cls, st[0], live.why);
      const out = [src, edge(live.source ? 'ok' : cls), tx];
      if (live.candidates) {
        out.push(edge(cls), el('div', 'smcol', live.candidates.map(function (c) { return node(cls, c.source, candidate(c)); })));
      } else if (live.receivers.length) {
        const col = el('div', 'smcol');
        live.receivers.forEach(function (x) {
          const bad = x.status === 'unresolved';
          col.appendChild(el('div', 'smrow', edge(bad ? 'err' : 'ok', bad ? 'cannot find it' : ''),
            node((bad ? 'err' : 'ok') + (x.relay ? ' smrelay' : ''), x.device + ' ' + x.channel, x.relay ? 'Relay input' : '')));
        });
        out.push(col);
      } else if (live.source) {
        out.push(edge('warn', 'nobody receives it'), node('warn', 'No receiver', ''));
      }
      box.appendChild(el('div', 'smline', out));
    });
  }

  function draw(s) {
    const count = function (state) { return (s.rows || []).filter(function (r) { return r.live.state === state; }).length; };
    const unchecked = count('unknown'), ambiguous = count('ambiguous');
    const bad = (s.rows || []).length - count('ok') - unchecked - ambiguous;
    // Neither not checked nor ambiguous is good: each is counted apart from what was received.
    const sum = [bad ? bad + ' to look at' : '', ambiguous ? ambiguous + ' ambiguous' : '', unchecked ? unchecked + ' not checked yet' : ''].filter(Boolean).join(', ');
    $('smSum').textContent = !s.saved ? 'no list' : s.dante ? (sum || 'all received') : 'Dante off';
    const box = $('smText');
    if (document.activeElement !== box && s.saved && !opened) box.value = s.saved.text;
    $('smFile').disabled = !can('signalmap.manage');
    $('smSaved').textContent = (s.saved ? 'Saved ' + s.saved.at.replace('T', ' ').replace('Z', ' UTC') + (s.saved.by ? ' by ' + s.saved.by : '') + '. ' + origin(s.saved.origin) : '')
      + (s.problems || []).join(' ');
    $('smStatus').textContent = !s.saved ? 'Paste a patch list above.'
      : !s.dante ? 'The Dante module is off, so there is no live routing to compare.' : '';
    $('smImport').hidden = !(s.desks || []).length;
    const pick = $('smDesk');
    const known = JSON.stringify(s.desks || []);
    if (pick.dataset.sig !== known) {
      const chosen = pick.value;
      pick.replaceChildren();
      (s.desks || []).forEach(function (d) {
        pick.appendChild(el('option', '', d.name + ' (' + d.channels + ' channels' + (d.file ? ', ' + d.file : '') + ', read ' + when(d.read_at) + ')')).value = d.id;
      });
      if ((s.desks || []).some(function (d) { return d.id === chosen; })) pick.value = chosen;
      pick.dataset.sig = known;
    }
    $('smUse').disabled = !can('signalmap.manage');
    $('smGraph').hidden = view !== 'graph';
    $('smTable').hidden = view !== 'table';
    graph(s);
    const rows = $('smRows');
    rows.replaceChildren();
    (s.rows || []).forEach(function (r) {
      const st = STATE[r.live.state] || STATE.unknown;
      rows.appendChild(el('tr', '',
        el('td', '', r.ch), el('td', '', r.name), el('td', '', r.port), el('td', '', r.socket), el('td', '', r.upstream),
        el('td', '', relayUI.pill(st[0], st[1]), r.live.source ? ' ' + r.live.source : '', r.live.why ? el('small', '', r.live.why) : '',
          (r.live.candidates || []).map(function (c) { return el('div', 'note', candidate(c)); })),
        el('td', '', via(r.live)),
        el('td', '', heardBy(r.live.receivers))));
    });
    $('smUnpatched').textContent = !s.dante ? '' : (s.unpatched.length ? s.unpatched.join(', ')
      : unchecked ? 'Not checked yet: Dante has not finished looking.' : 'Nothing: every Dante channel is in the patch list.');
    $('smSave').disabled = !can('signalmap.manage');
    $('smClear').disabled = !can('signalmap.manage') || !s.saved;
  }

  async function refresh() {
    try { draw(await send('GET', '/api/admin/signalmap')); showError(''); } catch (e) { showError(e.message); }
  }

  $('smView').addEventListener('click', function (e) {
    const b = e.target.closest('button[data-view]');
    if (!b) return;
    view = b.dataset.view;
    $('smView').querySelectorAll('button').forEach(function (x) { x.setAttribute('aria-pressed', String(x === b)); });
    $('smGraph').hidden = view !== 'graph';
    $('smTable').hidden = view !== 'table';
  });
  const use = button('Use this patch', async function () {
    if (!(await relayUI.confirm('Replace the patch list with the one read from this desk\'s show file?'))) return;
    const got = await send('POST', '/api/admin/signalmap/import', { desk: $('smDesk').value });
    opened = false;
    draw(got);
  });
  // Typed or pasted text stays until it is saved or replaced.
  $('smText').addEventListener('input', function () { opened = true; });
  use.id = 'smUse';
  $('smUse').replaceWith(use);
  const save = button('Save patch list', async function () {
    const saved = await send('PUT', '/api/admin/signalmap/patch', { text: $('smText').value });
    opened = false;
    draw(saved);
  }, 'primary');
  // The file is only read into the box: Save patch list is what keeps it.
  $('smFile').addEventListener('change', async function () {
    const file = this.files[0];
    if (!file) return;
    if (file.size > 100000) { showError('That file is too large for a patch list.'); return; }
    $('smText').value = await file.text();
    opened = true;
    this.value = '';
    showError('');
  });
  save.id = 'smSave';
  $('smSave').replaceWith(save);
  const clear = button('Remove', async function () {
    if (!(await relayUI.confirm('Remove the patch list?'))) return;
    const got = await send('DELETE', '/api/admin/signalmap/patch');
    $('smText').value = '';
    opened = false;
    draw(got);
  }, 'danger');
  clear.id = 'smClear';
  $('smClear').replaceWith(clear);
  refresh();
  setInterval(function () { if (relayUI.shown($('page-signalmap'))) refresh(); }, 5000);
})();
