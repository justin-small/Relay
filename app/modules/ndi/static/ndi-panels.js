/* The "Video on room panels" card on the NDI page: which sources a 10 inch panel may show full screen. Panels have no
   sign-in, so what is ticked here can also be watched by anything on the network. */
(function () {
  const N = window.RelayNdi;
  if (!N || !document.getElementById('ndiPanelVideo')) return;
  const $ = function (id) { return document.getElementById(id); };
  const el = relayUI.el;
  const MAX = 8;
  let picked = null;                       // the sources ticked, until they are saved
  const form = N.draft([$('ndiPanelVideoPick')]);

  function draw() {
    const s = window.RelayNdiState && window.RelayNdiState();
    if (!s || !s.settings) return;
    const list = $('ndiPanelVideoPick');
    if (list.contains(document.activeElement) || form.edited()) return;    // a click on a checkbox does not focus it everywhere (Safari)
    const manage = N.can('ndi.manage');
    const chosen = (s.settings.panel_video || []).map(function (x) { return x.source; });
    picked = new Set(chosen);
    const names = s.sources.map(function (x) { return x.name; });
    chosen.forEach(function (n) { if (names.indexOf(n) < 0) names.push(n); });
    list.textContent = '';
    if (!names.length) list.appendChild(el('p', 'note', 'No sources found yet.'));
    names.forEach(function (n) {
      const lab = el('label', 'check'), box = el('input', { type: 'checkbox', checked: picked.has(n), disabled: !manage });
      box.onchange = function () { if (box.checked) picked.add(n); else picked.delete(n); };
      lab.appendChild(box); lab.appendChild(document.createTextNode(' ' + n)); list.appendChild(lab);
    });
    $('ndiPanelVideoSave').disabled = !manage;
  }
  $('ndiPanelVideoSave').onclick = async function () {
    N.showError('');
    const sources = Array.from(picked || []);
    if (sources.length > MAX) { N.showError('Choose at most ' + MAX + ' sources for panels.'); return; }
    const saved = form.saving();
    try {
      const s = await N.send('PUT', '/api/admin/ndi/panel-video', { sources: sources });
      saved(); N.draw(s);
    } catch (e) { N.showError(e.message); }
  };
  window.addEventListener('relay-ndi-state', draw);
  draw();
})();
