/* Live data for a board's widgets (#156), shared by the board screen (/board/<slug>) and the board preview on the
   Boards page. Captions and the livestream come from the existing feeds (/stream); a module's widgets, which page
   to show, and the board's revision from /board/<slug>/_/data, asked every few seconds.

   const live = RelayBoardLive.start({
     base: '/board/lobby',             // the board's address
     items: function () { return [...]; },   // the items drawn now: their feeds are opened, others closed
     apply: function (id, data) {},    // feed one item live data (RelayLayout.update)
     screen: 'abc123…',                // optional: this screen's own id, so the Boards page lists it
     onPoll: function (answer) {},     // optional: the whole answer ({items, page, rotate, now, rev, reload})
     onHealth: function (state) {},    // optional: '' answered, 'lost' no good answer for a while, 'gone' a 404
   });
   live.refresh();                     // the items changed: open and close feeds to match
   live.stop();

   Every value from the server reaches the page as text (RelayLayout.update sets text only). */
(function () {
  'use strict';
  const POLL_MS = 3000;
  const LOST_MS = 10000;

  function start(opts) {
    const capFeeds = {};      // language -> {es, lines, open}
    let statusEs = null, stopped = false, timer = 0;
    let building = null;      // whose captions (#1025), from the first answer; '' is the first building

    let good = Date.now(), health = '';
    function report(state) {
      if (state === health || stopped) return;
      health = state;
      if (opts.onHealth) opts.onHealth(state);
    }

    function items() { return opts.items() || []; }
    function capLines(f) { return f.lines.concat(f.open ? [f.open] : []); }
    function pushCaptions(lang) {
      const f = capFeeds[lang];
      items().forEach(function (it) { if (it.type === 'captions' && (it.props || {}).lang === lang) opts.apply(it.id, { lines: capLines(f) }); });
    }
    function wanted() {
      const langs = {}; let status = false;
      items().forEach(function (it) {
        if (it.type === 'captions') langs[(it.props || {}).lang || 'SOURCE'] = true;
        if (it.type === 'stream' || it.type === 'spl' || it.type === 'rta') status = true;
      });
      return { langs: langs, status: status };
    }
    function openCaptions(lang) {
      const f = capFeeds[lang] = capFeeds[lang] || { lines: [], open: '', es: null };
      const qs = lang === 'SOURCE' ? 'stream=transcription' : 'stream=translation&lang=' + encodeURIComponent(lang);
      // A new stream after any error starts again with a snapshot.
      f.es = relayUI.stream('/stream?' + qs + (building ? '&building=' + encodeURIComponent(building) : ''), {
        fresh: true, wait: 1000, max: 10000,
        message: function (ev) {
          let m; try { m = JSON.parse(ev.data); } catch (e) { return; }
          if (m.type === 'targets') return;
          if (m.type === 'snapshot') {
            f.lines = (m.lines || []).map(function (l) { return l.text; }).slice(-8); f.open = m.open || '';
          } else if (m.final) {
            f.lines = f.lines.concat([m.text]).slice(-8); f.open = '';
          } else {
            f.open = m.text !== undefined ? m.text : f.open + (m.delta || '');
          }
          pushCaptions(lang);
        },
      });
    }
    function openStatus() {
      statusEs = relayUI.stream('/stream?stream=status&sound=1', {
        message: function (ev) {
          let m; try { m = JSON.parse(ev.data); } catch (e) { return; }
          const on = (m.streams || []).filter(function (s) { return s.on_air; });
          const since = on.map(function (s) { return s.live_since; }).filter(Boolean);
          const viewers = on.map(function (s) { return s.viewers; }).filter(function (v) { return typeof v === 'number'; });
          const d = { on_air: m.on_air, live_since: since.length ? Math.min.apply(null, since) : 0,
            viewers: viewers.length ? viewers.reduce(function (a, b) { return a + b; }, 0) : null };
          items().forEach(function (it) {
            if (it.type === 'stream') opts.apply(it.id, d);
            if (it.type === 'spl' || it.type === 'rta') opts.apply(it.id, { sound: m.sound || null });
          });
        },
      });
    }
    function refresh() {
      if (stopped) return;
      const w = wanted();
      Object.keys(capFeeds).forEach(function (l) {
        if (!w.langs[l] && capFeeds[l].es) { capFeeds[l].es.close(); capFeeds[l].es = null; }
      });
      if (building !== null) Object.keys(w.langs).forEach(function (l) { if (!capFeeds[l] || !capFeeds[l].es) openCaptions(l); else pushCaptions(l); });
      if (w.status && !statusEs) openStatus();
      if (!w.status && statusEs) { statusEs.close(); statusEs = null; }
    }
    async function poll() {
      if (stopped) return;
      if (!document.hidden || building === null) {
        try {
          const q = opts.screen ? '?screen=' + encodeURIComponent(opts.screen) : '';
          const res = await fetch(opts.base + '/_/data' + q, { cache: 'no-store', credentials: 'same-origin',
            signal: window.AbortSignal && AbortSignal.timeout ? AbortSignal.timeout(LOST_MS) : undefined });
          if (res.status === 404) report('gone');
          if (res.ok && !stopped) {
            const got = await res.json();
            good = Date.now(); report('');
            if ((got.building || '') !== building) {
              // Another building's words must not stay on the screen.
              Object.keys(capFeeds).forEach(function (l) { if (capFeeds[l].es) capFeeds[l].es.close(); delete capFeeds[l]; });
              building = got.building || '';
              refresh();
            }
            const its = got.items || {};
            Object.keys(its).forEach(function (id) { opts.apply(id, its[id]); });
            if (opts.onPoll) opts.onPoll(got);
          }
        } catch (e) { /* the next tick tries again */ }
        if (health !== 'gone' && Date.now() - good >= LOST_MS) report('lost');
      } else good = Date.now();   // a hidden page does not ask, so it has not lost anything
      if (!stopped) timer = setTimeout(poll, POLL_MS);
    }
    function stop() {
      stopped = true; clearTimeout(timer);
      Object.keys(capFeeds).forEach(function (l) { if (capFeeds[l].es) capFeeds[l].es.close(); capFeeds[l].es = null; });
      if (statusEs) { statusEs.close(); statusEs = null; }
    }
    refresh(); poll();
    return { refresh: refresh, stop: stop };
  }

  // The page a rotation shows at a moment: every screen works it out from the clock, so they turn together.
  // `offset` is the server's clock less this one's, in seconds.
  function rotation(rotate, offset) {
    if (!rotate || !rotate.pages || !rotate.pages.length) return null;
    const t = Date.now() / 1000 + (offset || 0);
    return rotate.pages[Math.floor(t / Math.max(1, rotate.every)) % rotate.pages.length];
  }

  window.RelayBoardLive = { start: start, rotation: rotation };
})();
