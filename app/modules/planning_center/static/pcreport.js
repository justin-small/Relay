/* The service timing report in admin (#816): past services, one service item by item, one item across services, and CSV.
   Loaded by admin.html only while the module is on. Read when its tab is in front. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('tmBox')) return;
  const $ = R.$, el = R.el, api = R.api;
  const URL_BASE = '/api/admin/planning-center/report';
  let drawn = '';          // the list as drawn, so a poll that changes nothing leaves an open choice alone

  // 754 -> "12:34"; a difference keeps its sign.
  function length(seconds, signed) {
    if (seconds === null || seconds === undefined) return '';
    const s = Math.abs(seconds);
    const sign = seconds < 0 ? '−' : signed && seconds > 0 ? '+' : '';
    return sign + Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
  }
  function when(iso) {
    return new Date(iso).toLocaleString(undefined, { weekday: 'short', month: 'short', day: 'numeric', year: 'numeric', hour: 'numeric', minute: '2-digit' });
  }
  function option(value, text) { const o = el('option', '', text); o.value = value; return o; }
  function table(heads, rows) {
    const t = $('tmTable');
    t.textContent = '';
    const head = el('tr');
    heads.forEach(function (h) { head.appendChild(el('th', '', h)); });
    t.appendChild(head);
    rows.forEach(function (cells) {
      const tr = el('tr');
      cells.forEach(function (c) { tr.appendChild(el('td', '', c)); });
      t.appendChild(tr);
    });
  }
  // A timed item shows its length; the others say why there is none, rather than a zero.
  function actual(i) { return i.status === 'timed' ? length(i.actual_s) : i.status === 'skipped' ? 'Skipped' : 'Not timed'; }

  async function show() {
    const id = $('tmService').value, item = $('tmItem').value;
    $('tmCsv').href = URL_BASE + '.csv' + (id && !item ? '?service=' + encodeURIComponent(id) : '');
    try {
      if (item) {
        const d = await api(URL_BASE + '?item=' + encodeURIComponent(item));
        table(['Service', 'Plan', 'Planned', 'Actual', 'Difference'], d.rows.map(function (r) {
          return [when(r.starts_at), r.plan, length(r.planned_s), actual(r), length(r.difference_s, true)];
        }));
      } else if (id) {
        const d = await api(URL_BASE + '?service=' + encodeURIComponent(id));
        table(['Item', 'Planned', 'Actual', 'Difference'], d.items.map(function (r) {
          return [r.title, length(r.planned_s), actual(r), length(r.difference_s, true)];
        }));
      }
      relayUI.say('tmMsg', '');
    } catch (e) { relayUI.say('tmMsg', e.message, true); }
  }

  async function load() {
    const pane = $('tmBox').closest('[data-pcpane]');
    const pc = R.cfg() && R.cfg().planning_center;
    const on = !!(pc && pc.connected) && !$('page-planningcenter').hidden;
    $('tmBox').hidden = !on;
    if (!on || pane.hidden || document.hidden) return;
    let d;
    try { d = await api(URL_BASE); } catch (e) { relayUI.say('tmMsg', e.message, true); return; }
    const sig = JSON.stringify(d);
    if (sig === drawn) return;
    drawn = sig;
    const service = $('tmService'), item = $('tmItem');
    const was = service.value, wasItem = item.value;
    service.textContent = '';
    d.services.forEach(function (s) {
      const timed = s.timed ? ', ' + length(s.actual_s) + ' against ' + length(s.planned_s) : '';
      service.appendChild(option(String(s.id), when(s.starts_at) + ' · ' + s.service_type + timed));
    });
    item.textContent = '';
    item.appendChild(option('', 'Every item of one service'));
    d.titles.forEach(function (t) { item.appendChild(option(t.title, t.title)); });
    if (d.services.some(function (s) { return String(s.id) === was; })) service.value = was;
    if (d.titles.some(function (t) { return t.title === wasItem; })) item.value = wasItem;
    $('tmEmpty').hidden = d.services.length > 0;
    $('tmBody').hidden = !d.services.length;
    if (d.services.length) await show();
  }

  $('tmService').addEventListener('change', function () { $('tmItem').value = ''; show(); });
  $('tmItem').addEventListener('change', show);
  // After the tab's own click handler has shown the pane.
  $('pcTabs').addEventListener('click', function () { setTimeout(load, 0); });
  window.addEventListener('hashchange', load);
  document.addEventListener('relay:config', load);
  setInterval(load, 15000);
})();
