/* The Audio Mixers page's Channel tab: one Avantis input as the console holds it, laid out after the console's own Processing
   screens (Preamp, Filter, Gate, Ins A, PEQ, Comp, Ins B, Delay) with its sends and routing. It only reads: nothing here
   changes the desk. The desk is asked only while the tab is on screen. audio_mixers.js says what desks there are with an
   `am:state` event. Every value from the server is set as text. */
(function () {
  const section = document.getElementById('amChannel');
  if (!section) return;
  const el = relayUI.el;
  const host = document.getElementById('amChannelView');
  const say = relayUI.note(document.getElementById('amChannelErr'));
  const EVERY = 3000;
  const SVG = 'http://www.w3.org/2000/svg';
  const ON = -90;            // a level at this or below is off

  let desks = [];
  let desk = null, channel = 'in1', tab = 'Preamp';
  let got = null, gotFor = '', drawn = '', running = false;

  // ------------------------------------------------------------------------------------------ what the numbers say
  const unknown = 'Not known';
  const is = function (v) { return v !== null && v !== undefined; };
  function dbText(v) { return !is(v) ? unknown : v <= ON ? '-∞ dB' : (v > 0 ? '+' : '') + v.toFixed(1) + ' dB'; }
  function hzText(v) {
    return !is(v) ? unknown : v >= 1000 ? (v / 1000).toFixed(2) + ' kHz' : (v >= 100 ? v.toFixed(0) : v.toFixed(1)) + ' Hz';
  }
  function msText(v) { return !is(v) ? unknown : v < 1 ? (v * 1000).toFixed(0) + ' µs' : v.toFixed(1) + ' ms'; }
  function onText(v, on, off) { return !is(v) ? unknown : v ? on || 'On' : off || 'Off'; }
  function inText(v) { return onText(v, 'In', 'Out'); }
  function panText(v) { return !is(v) ? unknown : v === 0 ? 'Centre' : (v < 0 ? 'Left ' : 'Right ') + Math.abs(v); }
  function listText(v) { return !is(v) ? unknown : v.length ? v.join(', ') : 'None'; }

  function values(rows) {
    const dl = el('dl', 'amvalues');
    rows.forEach(function (r) { relayUI.kv(dl, r[0], is(r[1]) ? r[1] : unknown); });
    return dl;
  }
  function part(title, rows, more) {
    const box = el('section', 'pcard ampart');
    box.appendChild(el('h4', '', title));
    box.appendChild(rows ? values(rows) : el('p', 'note', 'The desk did not say.'));
    if (more) box.appendChild(more);
    return box;
  }
  function table(heads, rows) {
    const t = el('table');
    t.appendChild(el('tr', '', heads.map(function (h) { return el('th', '', h); })));
    rows.forEach(function (r) { t.appendChild(el('tr', '', r.map(function (c) { return el('td', '', c); }))); });
    return t;
  }

  // ------------------------------------------------------------------------------------------ the EQ's curve
  // The usual digital EQ shapes with the desk's settings; the console's own filters may differ slightly, above all in a shelf.
  function octaves(width) {
    const p = String(width || '1').split('/');
    return p.length === 2 ? p[0] / p[1] : +p[0];
  }
  function gainAt(band, f) {
    if (!band.in || !is(band.hz)) return 0;
    const RATE = 96000, w0 = 2 * Math.PI * Math.min(band.hz, RATE / 2.1) / RATE, w = 2 * Math.PI * f / RATE;
    const c = Math.cos(w0), s = Math.sin(w0), A = Math.pow(10, (band.db || 0) / 40), r = 2 * Math.sqrt(A);
    let a = s / Math.SQRT2, n, d;
    if (band.type === 'Bell') {
      a = s * Math.sinh(Math.LN2 / 2 * octaves(band.width) * w0 / s);
      n = [1 + a * A, -2 * c, 1 - a * A]; d = [1 + a / A, -2 * c, 1 - a / A];
    } else if (band.type === 'LF shelf' || band.type === 'HF shelf') {
      const k = band.type === 'LF shelf' ? 1 : -1;
      n = [A * (A + 1 - k * (A - 1) * c + r * a), k * 2 * A * (A - 1 - k * (A + 1) * c), A * (A + 1 - k * (A - 1) * c - r * a)];
      d = [A + 1 + k * (A - 1) * c + r * a, k * -2 * (A - 1 + k * (A + 1) * c), A + 1 + k * (A - 1) * c - r * a];
    } else if (band.type === 'Low pass' || band.type === 'High pass') {
      const k = band.type === 'Low pass' ? 1 : -1, m = 1 - k * c;
      n = [m / 2, k * m, m / 2]; d = [1 + a, -2 * c, 1 - a];
    } else return 0;
    const power = function (b) {
      const re = b[0] + b[1] * Math.cos(w) + b[2] * Math.cos(2 * w), im = b[1] * Math.sin(w) + b[2] * Math.sin(2 * w);
      return re * re + im * im;
    };
    return 10 * Math.log10(Math.max(power(n) / power(d), 1e-9));
  }
  function shape(tag, attrs, text) {
    const n = document.createElementNS(SVG, tag);
    Object.keys(attrs).forEach(function (k) { n.setAttribute(k, attrs[k]); });
    if (text) n.textContent = text;
    return n;
  }
  function curve(peq) {
    const W = 640, H = 220, TOP = 18, LOW = 20, DECADES = 3;
    const x = function (f) { return W * Math.log10(f / LOW) / DECADES; };
    const y = function (v) { return H / 2 - Math.max(-TOP, Math.min(TOP, v)) * H / 2 / TOP; };
    const svg = shape('svg', { viewBox: '0 0 ' + W + ' ' + H, class: 'ameq', role: 'img', 'aria-label': 'The EQ’s curve, from 20 Hz to 20 kHz' });
    [[100, '100'], [1000, '1k'], [10000, '10k']].forEach(function (g) {
      svg.appendChild(shape('line', { x1: x(g[0]), x2: x(g[0]), y1: 0, y2: H, class: 'grid' }));
      svg.appendChild(shape('text', { x: x(g[0]) + 4, y: H - 6 }, g[1]));
    });
    [12, 6, 0, -6, -12].forEach(function (v) {
      svg.appendChild(shape('line', { x1: 0, x2: W, y1: y(v), y2: y(v), class: v ? 'grid' : 'zero' }));
      svg.appendChild(shape('text', { x: 4, y: y(v) - 4 }, (v > 0 ? '+' : '') + v));
    });
    const points = [];
    for (let i = 0; i <= 160; i++) {
      const f = LOW * Math.pow(10, DECADES * i / 160);
      const sum = peq.bands.reduce(function (t, b) { return t + gainAt(b, f); }, 0);
      points.push(x(f).toFixed(1) + ',' + y(sum).toFixed(1));
    }
    svg.appendChild(shape('polyline', { points: points.join(' '), class: peq.in ? 'line' : 'line out' }));
    return svg;
  }

  // ------------------------------------------------------------------------------------------ the console's screens
  function filterRow(f) { return ['Side-chain filter', f && inText(f.in) + ' (' + hzText(f.low) + ' to ' + hzText(f.high) + ')']; }
  function insert(title, v) {
    return [part(title, v && [['Insert', onText(v.used, 'In use', 'Nothing inserted')]],
      v && v.used ? el('p', 'note', 'Relay cannot read what is inserted yet.') : null)];
  }
  const SCREENS = {
    Preamp: function (c) {
      const p = c.preamp, t = c.trim, m = c.model;
      const model = m && [['Model', m.model], ['State', inText(m.in)]];
      if (m && is(m.level)) model.push(['Tube', m.tube], ['Level', dbText(m.level)], ['Drive', m.drive + '%']);
      return [
        part('Source', [['Patched from', c.source]].concat(p ? [['Gain', dbText(p.gain)], ['Pad', onText(p.pad)], ['48V', onText(p.phantom)]]
          : [['Gain', 'No preamp Relay can read']])),
        part('Trim', t && [['Trim', dbText(t.db)], ['Polarity', onText(t.polarity, 'Reversed', 'Normal')]]),
        part('Preamp model', model),
      ];
    },
    Filter: function (c) {
      return [['High-pass filter', c.hpf], ['Low-pass filter', c.lpf]].map(function (f) {
        return part(f[0], f[1] && [['State', inText(f[1].in)], ['Frequency', hzText(f[1].hz)], ['Slope', f[1].slope]]);
      });
    },
    Gate: function (c) {
      const g = c.gate;
      if (!g) return [part('Gate', null)];
      const levels = 'upper' in g ? [['Upper threshold', dbText(g.upper)], ['Lower threshold', dbText(g.lower)]] : [['Threshold', dbText(g.threshold)]];
      return [part('Gate', [['State', inText(g.in)], ['Type', g.type]].concat(levels, [['Depth', dbText(g.depth)]])),
        part('Timing', [['Attack', msText(g.attack)], ['Hold', msText(g.hold)], ['Release', msText(g.release)]]),
        part('Side chain', [['Listens to', g.key], filterRow(g.filter)])];
    },
    'Ins A': function (c) { return insert('Insert A', c.insert_a); },
    PEQ: function (c) {
      const q = c.peq;
      if (!q) return [part('Parametric EQ', null)];
      const box = part('Parametric EQ', [['State', inText(q.in)]], curve(q));
      box.classList.add('amwide');
      box.appendChild(table(['Band', 'Type', 'Frequency', 'Gain', 'Width', 'State'], q.bands.map(function (b, i) {
        return [String(i + 1), b.type || unknown, hzText(b.hz), dbText(b.db), b.type === 'Bell' ? (b.width || unknown) : '', inText(b.in)];
      })));
      return [box];
    },
    Comp: function (c) {
      const k = c.comp;
      if (!k) return [part('Compressor', null)];
      const main = [['State', inText(k.in)], ['Type', k.type]];
      const out = [];
      if (k.read) {
        main.push(['Threshold', dbText(k.threshold)], ['Ratio', k.ratio && (k.ratio === 'Infinity' ? k.ratio : k.ratio + ':1')], ['Gain', dbText(k.gain)],
          ['Soft knee', onText(k.soft_knee)], ['Parallel path', onText(k.parallel)]);
        out.push(part('Compressor', main), part('Timing', [['Attack', msText(k.attack)], ['Release', msText(k.release)]]));
      } else {
        out.push(part('Compressor', main, el('p', 'note', 'Relay reads the controls of the Manual Peak and Manual RMS compressors only.')));
      }
      out.push(part('Side chain', [['Listens to', k.key], filterRow(k.filter)]));
      return out;
    },
    'Ins B': function (c) { return insert('Insert B', c.insert_b); },
    Delay: function (c) { return [part('Delay', c.delay && [['State', inText(c.delay.in)], ['Time', c.delay.ms.toFixed(2) + ' ms']])]; },
    Sends: function (c) {
      const box = part('Sends', [['FX sends', listText(c.fx && c.fx.map(function (f) { return f.n + ' at ' + dbText(f.db); }))]]);
      box.classList.add('amwide');
      if (!c.sends) box.appendChild(el('p', 'note', 'The desk did not say what is sent to the mixes.'));
      else box.appendChild(c.sends.length ? table(['To', 'State', 'Level', 'Taken', 'Pan'], c.sends.map(function (s) {
        return [s.name, onText(s.on), dbText(s.db), onText(s.pre, 'Pre fader', 'Post fader'), panText(s.pan)];
      })) : el('p', 'note', 'Nothing is sent to a mix.'));
      return [box];
    },
    Routing: function (c) {
      const l = c.level;
      return [
        part('Main mix', [['Left and right', onText(l.main, 'Assigned', 'Not assigned')], ['Mono', onText(l.mono, 'Assigned', 'Not assigned')], ['Pan', panText(l.pan)]]),
        part('Groups', [['Groups', listText(c.groups)], ['DCAs', listText(c.dcas)], ['Mute groups', listText(c.mute_groups)]]),
        part('Patch', [['Patched from', c.source], ['Direct out', c.direct_out && dbText(c.direct_out.db)]]),
      ];
    },
  };

  // ------------------------------------------------------------------------------------------ the tab
  const pickDesk = el('select', { id: 'amChDesk', className: 'sm' });
  const pickChannel = el('select', { id: 'amChChannel', className: 'sm' });
  const deskField = relayUI.field('Desk', pickDesk, 'amChDesk');
  const pickers = el('div', 'amchpick', deskField, relayUI.field('Channel', pickChannel, 'amChChannel'));
  const strip = el('div', 'amchstrip');
  const tabs = el('div', { className: 'tabs', role: 'tablist', 'aria-label': 'Channel screens' });
  const screen = el('div', 'amchscreen');
  const buttons = {};
  Object.keys(SCREENS).forEach(function (name) {
    const b = el('button', { type: 'button', role: 'tab', text: name });
    b.onclick = function () { tab = name; drawn = ''; draw(); };
    buttons[name] = b; tabs.appendChild(b);
  });
  [pickers, strip, tabs, screen].forEach(function (n) { host.appendChild(n); });

  function wanted() { return desk ? desk.id + '/' + channel : ''; }
  function fill(select, list, value) {
    const sig = JSON.stringify(list);
    if (select.dataset.sig !== sig && document.activeElement !== select) {
      select.dataset.sig = sig;
      select.textContent = '';
      list.forEach(function (o) { select.appendChild(el('option', { value: o[0], text: o[1] })); });
    }
    select.value = value;
  }
  function inputs() { return (desk ? desk.strips : []).filter(function (s) { return /^in\d+$/.test(s.key) && !s.absent; }); }
  function draw() {
    const c = gotFor === wanted() ? got : null;
    Object.keys(buttons).forEach(function (n) { buttons[n].setAttribute('aria-selected', String(n === tab)); });
    tabs.hidden = screen.hidden = strip.hidden = !c;
    if (!c) { drawn = ''; return; }
    const sig = tab + JSON.stringify(c);
    if (sig === drawn) return;
    drawn = sig;
    const l = c.level;
    strip.textContent = '';
    strip.appendChild(relayUI.pill(onText(l.muted, 'Muted', 'Not muted'), l.muted ? 'err' : 'on'));
    if (l.held) strip.appendChild(relayUI.pill('Muted by a group', 'err'));
    strip.appendChild(values([['Fader', dbText(l.fader)], ['Signal before the fader', !is(l.meter) ? unknown : l.meter <= -96 ? 'None' : l.meter.toFixed(0) + ' dB']]));
    screen.textContent = '';
    SCREENS[tab](c).forEach(function (p) { screen.appendChild(p); });
  }

  // Ask again while the tab is on screen and the desk is there. One reading at a time: the next waits for this one.
  async function follow() {
    if (running) return;
    running = true;
    while (relayUI.shown(section) && !section.hidden && desk && desk.connected && desk.ahnet !== 'off') {
      const asked = wanted();
      try {
        const c = await relayUI.api('GET', '/api/admin/audio_mixers/' + encodeURIComponent(desk.id) + '/channel/' + channel.slice(2), null, { cache: 'no-store' });
        if (asked === wanted()) { got = c; gotFor = asked; say(''); draw(); }
      } catch (e) {
        if (asked === wanted()) say(e.message);
      }
      if (asked === wanted()) await new Promise(function (ok) { wake = ok; setTimeout(ok, EVERY); });
    }
    running = false;
  }
  let wake = function () {};
  function changed() { say(''); draw(); wake(); follow(); }
  pickDesk.onchange = function () { desk = desks.filter(function (d) { return d.id === pickDesk.value; })[0] || desk; paint(); changed(); };
  pickChannel.onchange = function () { channel = pickChannel.value; changed(); };

  function paint() {
    fill(pickDesk, desks.map(function (d) { return [d.id, d.name]; }), desk ? desk.id : '');
    deskField.hidden = desks.length < 2;
    const list = inputs();
    if (list.length && !list.some(function (s) { return s.key === channel; })) channel = list[0].key;
    fill(pickChannel, list.map(function (s) { return [s.key, s.key.slice(2) + (s.name ? ' ' + s.name : '')]; }), channel);
    const off = desk && desk.ahnet === 'off';
    pickers.hidden = !!off && desks.length < 2;
    if (off) say('Turn on “Also read faders and scene names over AH-Net” in this desk’s setup to see its channels.');
    else if (desk && !desk.connected) say('The desk is not connected.');
    if (off || (desk && !desk.connected)) { got = null; gotFor = ''; }
    draw();
  }
  section.addEventListener('am:state', function (e) {
    const was = desk;
    desks = e.detail.filter(function (d) { return d.model === 'avantis'; });
    desk = desks.filter(function (d) { return was && d.id === was.id; })[0] || desks[0] || null;
    section.hidden = !desk;
    if (was && desk && !was.connected && desk.connected) say('');
    paint();
    follow();
  });
  // The tab was opened, by a click or by the keyboard.
  ['click', 'keyup'].forEach(function (kind) { document.getElementById('page-audio_mixers').addEventListener(kind, function () { follow(); }); });
})();
