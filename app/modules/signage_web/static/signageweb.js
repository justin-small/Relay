/* The Web & YouTube admin page (#210): save web page and YouTube links, with Relay's check of each. Loaded by
   admin.html only while the module is on. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-signageweb')) return;
  const $ = R.$, api = R.api, post = R.post;
  const can = relayUI.can;
  function showError(text) { $('swErr').textContent = text || ''; $('swErr').hidden = !text; }

  const KIND = { web: 'Web page', youtube: 'YouTube' };

  const send = relayUI.api;

  /* What Relay's check found, a line for each fact: whether the address answers and whether it may be framed are two
     questions, and an error page that may be framed is no success. */
  const TONE = { ok: 'ok', error: 'err', blocked: 'err', gone: 'err', offline: 'warn' };
  function line(state, text) { return relayUI.el('div', 'note ' + (TONE[state] || ''), text); }
  function found(link) {
    const c = link.check || {};
    if (c.http && c.frame) {
      return [line(c.http.state, 'Address: ' + c.http.note),
        line(c.frame.state === 'ok' && c.http.state !== 'ok' ? '' : c.frame.state, 'Framing: ' + c.frame.note)];
    }
    // A web page last checked by an older Relay, which called an error page that may be framed ok.
    return [line(link.kind === 'web' && c.state === 'ok' ? '' : c.state, c.note || 'Not checked yet.')];
  }

  function row(link, manage) {
    const d = document.createElement('div');
    d.className = 'lrow wraps';
    const info = document.createElement('div');
    info.className = 'grow';
    const name = document.createElement('div');
    name.textContent = link.name;
    name.className = 'strong';
    const meta = document.createElement('div');
    meta.className = 'note';
    meta.textContent = KIND[link.kind] + ' · ' + link.url;
    info.append(name, meta, ...found(link));
    d.appendChild(info);
    if (manage) {
      const check = document.createElement('button');
      check.type = 'button'; check.textContent = 'Check again';
      check.setAttribute('aria-label', 'Check again: ' + link.name);
      check.onclick = async function () {
        check.disabled = true; showError('');
        try { await send('POST', '/api/admin/signage-web/links/' + link.id + '/check'); await refresh(); }
        catch (e) { showError(e.message); check.disabled = false; }
      };
      const rename = document.createElement('button');
      rename.type = 'button'; rename.textContent = 'Rename';
      rename.setAttribute('aria-label', 'Rename ' + link.name);
      rename.onclick = async function () {
        const n = await relayUI.ask('Name for this link', link.name);
        if (n === null) return;
        showError('');
        try { await send('PUT', '/api/admin/signage-web/links/' + link.id, { name: n }); await refresh(); }
        catch (e) { showError(e.message); }
      };
      const del = document.createElement('button');
      del.type = 'button'; del.className = 'forget'; del.textContent = 'Remove';
      del.setAttribute('aria-label', 'Remove ' + link.name);
      del.onclick = async function () {
        if (!(await relayUI.confirm('Remove "' + link.name + '"? Playlists that use it will skip it.'))) return;
        showError('');
        try { await send('DELETE', '/api/admin/signage-web/links/' + link.id); await refresh(); }
        catch (e) { showError(e.message); }
      };
      d.appendChild(relayUI.el('div', 'ctl', check, rename, del));
    }
    return d;
  }

  async function refresh() {
    let data;
    try { data = await api('/api/admin/signage-web'); } catch (e) { return; }
    const manage = can('signage_web.manage');
    const list = $('swList');
    list.textContent = '';
    for (const l of data.links) list.appendChild(row(l, manage));
    $('swEmpty').hidden = data.links.length > 0;
    $('swSum').textContent = data.links.length ? data.links.length + ' saved' : '';
    $('swAdd').disabled = !manage;
  }

  $('swAdd').addEventListener('click', async function () {
    const url = $('swUrl').value.trim();
    if (!url) { showError('Enter a web address or a YouTube link.'); return; }
    showError('');
    $('swAdd').disabled = true; $('swAdd').textContent = 'Checking…';
    try {
      await send('POST', '/api/admin/signage-web/links', { url: url, name: $('swName').value.trim() });
      $('swUrl').value = ''; $('swName').value = '';
      await refresh();
    } catch (e) { showError(e.message); }
    finally { $('swAdd').disabled = !can('signage_web.manage'); $('swAdd').textContent = 'Add'; }
  });

  document.addEventListener('relay:config', refresh);
  refresh();
})();
