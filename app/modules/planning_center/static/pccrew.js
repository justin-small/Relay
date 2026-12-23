/* The crew page's Chart tab (#814): the chart and lyrics of the item that is live, moving with LIVE. Another item can be looked at
   without losing the place; "Back to live" returns. Read only while the tab is in front. */
(function () {
  'use strict';
  const box = document.getElementById('pcChart');
  if (!box) return;
  const $ = function (id) { return document.getElementById(id); };
  const el = relayUI.el;
  let picked = '';          // the item being looked at, or "" to follow LIVE
  let type = '';            // the service type chosen, or "" to follow LIVE's
  let shown = '';           // what is drawn, so an unchanged answer does not move the page
  let busy = false;

  function options(sel, list, value) {
    const sig = JSON.stringify(list);
    if (sel.dataset.sig !== sig) {
      sel.dataset.sig = sig;
      sel.textContent = '';
      list.forEach(function (o) { const opt = el('option', '', o[1]); opt.value = o[0]; sel.appendChild(opt); });
    }
    sel.value = value;
  }

  function draw(d) {
    options($('pcChartType'), d.types.map(function (t) { return [t.id, t.name]; }), d.type || '');
    $('pcChartType').hidden = d.types.length < 2;
    options($('pcChartItem'), d.items.map(function (i) { return [i.id, (i.id === d.live ? 'Live: ' : '') + i.title]; }), d.item ? d.item.id : '');
    $('pcChartItem').hidden = !d.items.length;
    $('pcChartLive').hidden = !(type || (picked && d.live && picked !== d.live));
    const it = d.item;
    $('pcChartBox').hidden = !it;
    $('pcChartState').textContent = !d.plan ? 'There is no plan for today.'
      : !it ? 'The plan has no items yet.' : !d.live ? 'Services LIVE is not running, so this does not move by itself.' : '';
    if (!it) { shown = ''; return; }
    const sig = JSON.stringify([d.type, it]);
    if (sig === shown) return;
    shown = sig;
    $('pcChartTitle').textContent = it.title;
    $('pcChartKey').textContent = it.key ? 'Key ' + it.key : '';
    const notes = [];
    if (it.type !== 'song') notes.push('This item is not a song.');
    else {
      if (it.arrangement) notes.push(it.arrangement);
      // The chart is shown as stored: say so when the service is in another key.
      if (it.chart && it.chart_key && it.key && it.chart_key !== it.key) notes.push('The chart is written in ' + it.chart_key + ', the service is in ' + it.key + '.');
      if (!it.chart && !it.lyrics && !it.files.length) notes.push('This song has no chart or lyrics in Planning Center.');
    }
    $('pcChartNote').textContent = notes.join(' · ');
    const files = $('pcChartFiles');
    files.textContent = '';
    (it.files || []).forEach(function (f) {
      files.appendChild(relayUI.link(f.name, '/api/crew/planning-center/chart/file?' + new URLSearchParams({ type: d.type, item: it.id, file: f.ref })));
    });
    $('pcChartText').textContent = it.chart || it.lyrics || '';
  }

  async function load() {
    const panel = box.closest('[role=tabpanel]');
    if (busy || (panel && panel.hidden) || document.hidden) return;
    busy = true;
    const q = new URLSearchParams();
    if (type) q.set('type', type);
    if (picked) q.set('item', picked);
    try {
      draw(await relayUI.api('GET', '/api/crew/planning-center/chart?' + q));
    } catch (e) {
      $('pcChartState').textContent = e.message;
    }
    busy = false;
  }

  $('pcChartItem').addEventListener('change', function () { picked = $('pcChartItem').value; load(); });
  $('pcChartType').addEventListener('change', function () { type = $('pcChartType').value; picked = ''; load(); });
  $('pcChartLive').addEventListener('click', function () { type = ''; picked = ''; load(); });
  document.addEventListener('crew:tab', function () { setTimeout(load, 0); });
  setInterval(load, 3000);
})();
