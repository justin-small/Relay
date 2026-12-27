/* The shared layout renderer (#421). One drawing for the editor's canvas, boards (/board/<slug>, #156) and the
   lighting module's cue pages on /screen, so what the operator lays out is what the screen shows.

   window.RelayLayout.grid(root, {cols, rows, gap})      root becomes the grid
   window.RelayLayout.item(it)                          -> element for one item (kind, style, props, title)
   window.RelayLayout.draw(root, page, onPress)         -> {id: element}; page = {cols, rows, items}
   window.RelayLayout.update(element, data)             feed live data to an item (captions, lit, status...)

   An item's look (app/layout.py) is a shape, three #rrggbb colours, a label and an icon from ICONS; anything else
   falls back. Everything is set as text or a style property, never as markup. */
(function () {
  'use strict';
  const ICONS = {
    light: 'M9 18h6M10 21h4M12 3a6 6 0 0 0-4 10.5c.7.7 1 1.5 1 2.5h6c0-1 .3-1.8 1-2.5A6 6 0 0 0 12 3z',
    mic: 'M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3',
    cam: 'M3 7h12v10H3zM15 10l6-3v10l-6-3',
    star: 'M12 3l2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1L3.2 9.5l6.1-.9z',
    music: 'M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z',
    cc: 'M3 5h18v14H3zM10 10a2 2 0 1 0 0 4M17 10a2 2 0 1 0 0 4',
    clock: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2',
    arrow: 'M5 12h14M13 6l6 6-6 6',
    bell: 'M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15zM10 21h4',
    play: 'M7 4l13 8-13 8z',
    stop: 'M6 6h12v12H6z'
  };
  const ICON_NAMES = { '': 'None', light: 'Light', mic: 'Mic', cam: 'Camera', star: 'Star', music: 'Music', cc: 'Captions',
    clock: 'Clock', arrow: 'Arrow', bell: 'Bell', play: 'Play', stop: 'Stop' };
  const SHAPES = ['rounded', 'rect', 'pill', 'circle'];
  const HEX = /^#[0-9a-fA-F]{6}$/;

  const el = relayUI.el;
  function icon(name) {
    if (!Object.prototype.hasOwnProperty.call(ICONS, name)) return null;
    const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('class', 'rl-ico'); s.setAttribute('aria-hidden', 'true');
    const p = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    p.setAttribute('d', ICONS[name]); s.appendChild(p);
    return s;
  }
  function look(it) {
    const s = it.style || {};
    return { label: typeof s.label === 'string' ? s.label : '', shape: SHAPES.indexOf(s.shape) >= 0 ? s.shape : 'rounded',
      bg: HEX.test(s.bg) ? s.bg : '#18181b', fg: HEX.test(s.fg) ? s.fg : '#fafafa',
      pressed: HEX.test(s.pressed) ? s.pressed : '#3f3f46', icon: ICONS[s.icon] ? s.icon : '' };
  }
  function head(s, fallback) {
    const h = el('div', 'rl-hd');
    const i = icon(s.icon); if (i) h.appendChild(i);
    h.appendChild(el('span', '', s.label || fallback || ''));
    return h;
  }
  function two(n) { return (n < 10 ? '0' : '') + n; }
  function clockText(h24) { return new Date().toLocaleTimeString([], { hour: 'numeric', minute: '2-digit', hour12: !h24 }); }
  function untilText(at) {
    const m = /^(\d{1,2}):(\d{2})$/.exec(at || '');
    if (!m) return '--:--';
    const now = new Date(); const t = new Date(now); t.setHours(+m[1], +m[2], 0, 0);
    let s = Math.round((t - now) / 1000);
    if (s < 0) s = 0;
    const h = Math.floor(s / 3600);
    return (h ? h + ':' + two(Math.floor(s / 60) % 60) : Math.floor(s / 60)) + ':' + two(s % 60);
  }
  function since(t) {
    if (!t) return '';
    let s = Math.max(0, Math.round(Date.now() / 1000 - t));
    return Math.floor(s / 3600) + ':' + two(Math.floor(s / 60) % 60) + ':' + two(s % 60);
  }

  // Each kind draws its body once; update() changes only the parts that move.
  const KINDS = {
    button: function (w, it, s) {
      w.classList.add('rl-press'); w.setAttribute('role', 'button'); w.tabIndex = 0;
      const b = el('div', 'rl-big'); const i = icon(s.icon);
      if (i) b.appendChild(i);
      b.appendChild(el('span', '', s.label || it.title || ''));
      w.appendChild(b);
    },
    captions: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const c = el('div', 'rl-cap'); c.dataset.n = String(Math.max(1, Math.min(6, +(it.props || {}).lines || 3)));
      w.appendChild(c); w._rl.cap = c;
    },
    clock: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const b = el('div', 'rl-bigx'); b.dataset.rlClock = (it.props || {}).h24 ? '24' : '12'; b.textContent = clockText((it.props || {}).h24);
      w.appendChild(b);
    },
    countdown: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const b = el('div', 'rl-bigx'); b.dataset.rlUntil = (it.props || {}).at || ''; b.textContent = untilText(b.dataset.rlUntil);
      w.appendChild(b);
    },
    text: function (w, it) {
      w.classList.add('rl-textonly'); w.appendChild(el('div', 'rl-text', (it.props || {}).text || ''));
    },
    status: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const a = el('div', 'rl-air', 'Off air'); const v = el('div', 'rl-ln');
      w.appendChild(a); w.appendChild(v); w._rl.air = a; w._rl.airText = v;
    },
    spl: function (w, it, s) {
      const p = it.props || {};
      w.appendChild(head(s, it.title));
      const v = el('div', 'rl-bigx', '--'); const u = el('div', 'rl-ln'); const n = el('div', 'rl-ln rl-note');
      w.appendChild(v); w.appendChild(u); w.appendChild(n);
      w._rl.spl = { v: v, u: u, n: n, src: p.source || '', key: p.response === 'leq' ? 'leq_a' : (p.weighting === 'C' ? 'c' : 'a') + '_' + (p.response === 'fast' ? 'fast' : 'slow'),
        unit: p.response === 'leq' ? 'Leq dB(A), 1 min' : 'dB(' + (p.weighting === 'C' ? 'C' : 'A') + ') ' + (p.response === 'fast' ? 'Fast' : 'Slow') };
    },
    rta: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const c = document.createElement('canvas'); c.className = 'rl-rta';
      const wf = (it.props || {}).view === 'waterfall';
      c.width = wf ? 240 : 310; c.height = wf ? 31 : 120;
      const n = el('div', 'rl-ln rl-note');
      w.appendChild(c); w.appendChild(n); w._rl.rta = { c: c, n: n, wf: wf, src: (it.props || {}).source || '' };
    },
    lines: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const c = el('div', 'rl-cap rl-center'); w.appendChild(c); w._rl.lines = c;
    },
    list: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const c = el('div', 'rl-list'); w.appendChild(c); w._rl.list = c;
    },
    // Faders from a module (a desk's channels, #150): data {"strips": [{"id", "label", "pos" 0..1, "db" text, "muted"}]}.
    // Moving one sends {"strip", "pos"} and its mute button {"strip", "mute"}; a strip being touched is not redrawn.
    fader: function (w, it, s) {
      w.appendChild(head(s, it.title));
      const box = el('div', 'rl-faders'); w.appendChild(box);
      w._rl.fader = { box: box, ids: '', rows: {}, touched: {} };
    },
    // A live picture from a module: data {"image": "/path"} is a motion JPEG or a still on this site, {"tally":
    // "program" | "preview" | ""} puts a red or green border round it, {"note"} is a line over its corner.
    frame: function (w, it) {
      w.classList.add('rl-frame');
      const i = document.createElement('img'); i.alt = it.title || ''; i.hidden = true;
      i.onerror = function () { i.removeAttribute('data-src'); };   // the next data tick starts it again
      const n = el('div', 'rl-fnote');
      // {"page": "/path"} is a page on this site that draws the picture itself (a video), made only when one is sent.
      w.appendChild(i); w.appendChild(n); w._rl.frame = { i: i, n: n, p: null };
    }
  };

  function item(it) {
    const s = look(it);
    const w = el('div', 'rl-w');
    w._rl = {};
    w.dataset.shape = s.shape; w.dataset.kind = it.kind || 'text';
    w.style.background = s.bg; w.style.color = s.fg; w.style.setProperty('--rl-pressed', s.pressed);
    (KINDS[it.kind] || KINDS.text)(w, it, s);
    if (it.off) {
      w.classList.add('rl-off');
      const note = el('div', 'rl-offnote');
      note.title = it.off;
      note.appendChild(el('span', 'rl-off-full', it.off));
      note.appendChild(el('span', 'rl-off-short', 'Module off'));
      w.appendChild(note);
    }
    return w;
  }

  function update(w, d) {
    if (!w || !w._rl || !d) return;
    if (d.lit !== undefined) w.classList.toggle('rl-lit', !!d.lit);
    if (w._rl.cap && Array.isArray(d.lines)) {
      const n = +w._rl.cap.dataset.n || 3; w._rl.cap.textContent = '';
      d.lines.slice(-n).forEach(function (t) { w._rl.cap.appendChild(el('div', '', String(t))); });
    }
    if (w._rl.lines && Array.isArray(d.lines)) paintLines(w._rl.lines, d.lines.map(String));
    if (w._rl.list && Array.isArray(d.rows)) {
      w._rl.list.textContent = '';
      d.rows.slice(0, 12).forEach(function (r) { w._rl.list.appendChild(el('div', r && r.current ? 'rl-cur' : '', String(r && r.text || ''))); });
    }
    if (w._rl.fader && Array.isArray(d.strips)) paintFaders(w, d.strips);
    if (w._rl.frame) {
      const f = w._rl.frame;
      if (typeof d.image === 'string') {
        const ok = d.image.charAt(0) === '/' && d.image.charAt(1) !== '/';   // this site only, never another address
        if (ok && f.i.getAttribute('data-src') !== d.image) { f.i.setAttribute('data-src', d.image); f.i.src = d.image; }
        f.i.hidden = !ok;
        if (!ok) { f.i.removeAttribute('data-src'); f.i.removeAttribute('src'); }
      }
      if (typeof d.page === 'string') {
        const ok = d.page.charAt(0) === '/' && d.page.charAt(1) !== '/';
        if (!ok && f.p) { f.p.remove(); f.p = null; }
        if (ok && !f.p) { f.p = document.createElement('iframe'); f.p.title = f.i.alt; w.insertBefore(f.p, f.n); }
        if (ok && f.p.getAttribute('src') !== d.page) f.p.setAttribute('src', d.page);
      }
      if (typeof d.note === 'string') f.n.textContent = d.note;
      if (typeof d.tally === 'string') w.dataset.tally = d.tally;
    }
    if (d.sound !== undefined) {
      if (w._rl.spl) paintSpl(w, d.sound);
      if (w._rl.rta) paintRta(w, d.sound);
    }
    if (w._rl.air && d.on_air !== undefined) {
      w._rl.air.textContent = d.on_air ? 'On air' : (d.on_air === false ? 'Off air' : 'No stream set up');
      w._rl.air.classList.toggle('rl-on', !!d.on_air);
      w._rl.airSince = d.on_air ? d.live_since : 0;
      w._rl.airViewers = d.viewers;
      w._rl.airText.textContent = airLine(w);
    }
  }
  // Up to 6 lines are drawn large. More are drawn small enough that every one fits (layout.css sizes them from these
  // numbers), and what is past MOST_LINES is counted, so nothing is left off without a word.
  const MOST_LINES = 32;
  function paintLines(box, lines) {
    if (lines.length > MOST_LINES) lines = lines.slice(0, MOST_LINES - 1).concat('+' + (lines.length - MOST_LINES + 1) + ' more');
    const many = lines.length > 6, cols = lines.length > 12 ? 2 : 1;
    box.classList.toggle('rl-many', many);
    if (many) {
      box.style.setProperty('--rl-cols', String(cols));
      box.style.setProperty('--rl-rows', String(Math.ceil(lines.length / cols)));
      box.style.setProperty('--rl-chars', String(Math.max.apply(null, lines.map(function (t) { return t.replace(/\s+/g, ' ').length; }).concat(12))));
    }
    box.textContent = '';
    lines.forEach(function (t) { box.appendChild(el('div', '', t)); });
  }
  function paintFaders(w, strips) {
    const f = w._rl.fader, ids = strips.map(function (x) { return String(x.id); }).join('|');
    if (ids !== f.ids) {
      f.ids = ids; f.rows = {}; f.box.textContent = '';
      strips.slice(0, 16).forEach(function (x) {
        const id = String(x.id);
        const r = el('div', 'rl-fstrip');
        const db = el('div', 'rl-fdb');
        const slider = document.createElement('input');
        slider.type = 'range'; slider.min = '0'; slider.max = '1000'; slider.step = '1'; slider.className = 'rl-fslide';
        slider.disabled = !w._rl.send; slider.setAttribute('aria-label', String(x.label || id));
        const mute = el('button', 'rl-fmute', 'Mute'); mute.type = 'button'; mute.disabled = !w._rl.send;
        const name = el('div', 'rl-fname', String(x.label || ''));
        const touch = function () { f.touched[id] = Date.now(); };
        slider.addEventListener('pointerdown', touch); slider.addEventListener('input', touch);
        slider.addEventListener('change', function () { touch(); w._rl.send({ strip: id, pos: +slider.value / 1000 }); });
        mute.addEventListener('click', function () { touch(); w._rl.send({ strip: id, mute: mute.dataset.on !== '1' }); });
        r.appendChild(db); r.appendChild(slider); r.appendChild(mute); r.appendChild(name); f.box.appendChild(r);
        f.rows[id] = { slider: slider, mute: mute, db: db, name: name };
      });
    }
    strips.slice(0, 16).forEach(function (x) {
      const id = String(x.id), row = f.rows[id];
      if (!row) return;
      row.name.textContent = String(x.label || '');
      if (Date.now() - (f.touched[id] || 0) < 2500) return;     // the person's finger wins over a stale reading
      if (typeof x.pos === 'number') row.slider.value = String(Math.round(Math.max(0, Math.min(1, x.pos)) * 1000));
      row.db.textContent = String(x.db || '');
      row.mute.dataset.on = x.muted === true ? '1' : (x.muted === false ? '0' : '');
      row.mute.textContent = x.muted === true ? 'Muted' : (x.muted === false ? 'Mute' : 'Mute ?');
    });
  }
  // Sound: the status feed's `sound` block. Levels are set as text and drawn on a canvas, never as markup.
  const BAR_MIN = 20, BAR_MAX = 120;
  function levelClass(db, snd) { return db >= snd.limit_db ? 'rl-red' : (db >= snd.warn_db ? 'rl-amber' : 'rl-green'); }
  function soundNote(snd) {
    if (!snd) return 'Sound meter is off';
    if (snd.state === 'no_input') return 'No signal on the meter input';
    const parts = [];
    if (snd.kind === 'mix') parts.push('Mix level, not room SPL');
    if (!snd.calibrated) parts.push('Not calibrated');
    return parts.join(' · ');
  }
  // The reading a widget shows: Relay's own, or a module's source it was told to read from.
  function pickSound(snd, src) {
    if (!src) return snd;
    const x = snd && snd.sources && snd.sources[src];
    return x ? Object.assign({ warn_db: snd.warn_db || 85, limit_db: snd.limit_db || 95 }, x) : null;
  }
  function paintSpl(w, snd) {
    const s = w._rl.spl; snd = pickSound(snd, s.src);
    const val = snd && snd.state !== 'no_input' ? snd[s.key] : undefined;
    s.v.textContent = typeof val === 'number' ? String(Math.round(val)) : '--';
    s.u.textContent = s.unit; s.n.textContent = soundNote(snd);
    w.classList.remove('rl-green', 'rl-amber', 'rl-red');
    if (typeof val === 'number') w.classList.add(levelClass(val, snd));
  }
  function paintRta(w, snd) {
    const r = w._rl.rta, c = r.c, g = c.getContext('2d'); snd = pickSound(snd, r.src);
    r.n.textContent = soundNote(snd);
    const bands = snd && snd.state !== 'no_input' && Array.isArray(snd.bands) ? snd.bands : null;
    const frac = function (db) { return Math.max(0, Math.min(1, (db - BAR_MIN) / (BAR_MAX - BAR_MIN))); };
    if (r.wf) {
      g.drawImage(c, -1, 0);
      for (let i = 0; i < 31; i++) {
        const db = bands ? +bands[i] : 0;
        g.fillStyle = bands ? 'hsl(' + Math.round(240 - 240 * frac(db)) + ',90%,' + Math.round(8 + 52 * frac(db)) + '%)' : '#000';
        g.fillRect(c.width - 1, 30 - i, 1, 1);
      }
      return;
    }
    g.clearRect(0, 0, c.width, c.height);
    if (!bands) return;
    const bw = c.width / 31;
    for (let i = 0; i < 31; i++) {
      const db = +bands[i], h = Math.round(frac(db) * c.height);
      g.fillStyle = db >= snd.limit_db ? '#dc2626' : (db >= snd.warn_db ? '#f59e0b' : '#22c55e');
      g.fillRect(i * bw + 1, c.height - h, bw - 2, h);
    }
  }
  function airLine(w) {
    const parts = [];
    if (w._rl.airSince) parts.push(since(w._rl.airSince));
    if (typeof w._rl.airViewers === 'number') parts.push(w._rl.airViewers + ' watching');
    return parts.join(' · ');
  }

  function grid(root, g) {
    root.classList.add('rl-grid');
    root.style.gridTemplateColumns = 'repeat(' + g.cols + ',minmax(0,1fr))';
    root.style.gridTemplateRows = 'repeat(' + g.rows + ',minmax(0,1fr))';
    if (g.gap !== undefined) root.style.setProperty('--rl-gap', g.gap + 'px');
  }
  function area(node, it) { node.style.gridArea = (it.y + 1) + '/' + (it.x + 1) + '/span ' + it.h + '/span ' + it.w; }

  // A "hold" button: on while the pointer or key is down, and let go if the page is left.
  const held = new Set();
  function holding(w, send) {
    let down = false;
    function set(on) {
      if (on === down) return;
      down = on;
      held[on ? 'add' : 'delete'](release);
      w.classList.toggle('rl-down', on);
      send(on);
    }
    function release() { set(false); }
    w.addEventListener('pointerdown', function (e) { e.preventDefault(); w.setPointerCapture(e.pointerId); set(true); });
    ['pointerup', 'pointercancel', 'lostpointercapture', 'blur'].forEach(function (n) { w.addEventListener(n, release); });
    w.addEventListener('keydown', function (e) { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); if (!e.repeat) set(true); } });
    w.addEventListener('keyup', function (e) { if (e.key === 'Enter' || e.key === ' ') release(); });
  }
  window.addEventListener('pagehide', function () { held.forEach(function (release) { release(); }); });

  function draw(root, page, onPress) {
    root.textContent = '';
    grid(root, page);
    const out = {};
    (page.items || []).forEach(function (it) {
      const cell = el('div', 'rl-cell'); area(cell, it);
      const w = item(it); cell.appendChild(w); root.appendChild(cell);
      if (onPress && it.kind === 'button' && !it.off && it.hold) {
        holding(w, function (down) { onPress(it, w, { down: down }); });
      } else if (onPress && it.kind === 'button' && !it.off) {
        const fire = function () {
          w.classList.add('rl-down'); setTimeout(function () { w.classList.remove('rl-down'); }, 220);
          onPress(it, w);
        };
        w.addEventListener('click', fire);
        w.addEventListener('keydown', function (e) { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); fire(); } });
      }
      if (onPress && it.kind === 'fader' && !it.off) {
        w._rl.send = function (body) { onPress(it, w, body); };
        if (w._rl.fader) w._rl.fader.ids = '';    // redraw the strips enabled
      }
      out[it.id] = w;
    });
    return out;
  }

  // Clocks, countdowns and on-air timers move by themselves, on every page that draws items.
  setInterval(function () {
    document.querySelectorAll('[data-rl-clock]').forEach(function (n) { n.textContent = clockText(n.dataset.rlClock === '24'); });
    document.querySelectorAll('[data-rl-until]').forEach(function (n) { n.textContent = untilText(n.dataset.rlUntil); });
    document.querySelectorAll('.rl-w[data-kind=status]').forEach(function (w) { if (w._rl && w._rl.airText && w._rl.airSince) w._rl.airText.textContent = airLine(w); });
  }, 1000);

  window.RelayLayout = Object.assign(window.RelayLayout || {}, {
    ICON_NAMES: ICON_NAMES, SHAPES: SHAPES, icon: icon, look: look, item: item, update: update, grid: grid, area: area, draw: draw
  });
})();
