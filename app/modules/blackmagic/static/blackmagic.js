/* The Blackmagic admin page (#243, #386, #432, #433, the rack redesign): every device drawn front and back
   (bmdraw.js), in four tabs: the rack, the wiring between devices, every connector with its note, and finding and
   adding gear. Loaded by admin.html only while the module is on, after bmdraw.js. */
(function () {
  const artwork = relayUI.deviceArt('blackmagic', `
    ATEM 1 M/E Advanced Panel 10
    ATEM 1 M/E Advanced Panel 20
    ATEM 1 M/E Advanced Panel 30
    ATEM 1 M/E Constellation 4K
    ATEM 1 M/E Constellation HD
    ATEM 1 M/E Production Studio 4K
    ATEM 1 M/E Production Switcher
    ATEM 2 M/E Advanced Panel 20
    ATEM 2 M/E Advanced Panel 30
    ATEM 2 M/E Advanced Panel 40
    ATEM 2 M/E Constellation 4K
    ATEM 2 M/E Constellation HD
    ATEM 2 M/E Production Studio 4K
    ATEM 2 M/E Production Switcher
    ATEM 4 M/E Advanced Panel 40
    ATEM 4 M/E Constellation 4K
    ATEM 4 M/E Constellation 4K Plus
    ATEM 4 M/E Constellation HD
    ATEM 4 M/E Constellation IP
    ATEM 4 M/E Constellation IP Plus
    ATEM Camera Control Panel
    ATEM Constellation 8K
    ATEM Micro Camera Panel
    ATEM Micro Panel
    ATEM Mini
    ATEM Mini Extreme
    ATEM Mini Extreme ISO
    ATEM Mini Extreme ISO G2
    ATEM Mini Pro
    ATEM Mini Pro ISO
    ATEM Monitoring Rack Panel 20
    ATEM Monitoring Rack Panel 40
    ATEM Production Studio 4K
    ATEM SDI
    ATEM SDI Extreme ISO
    ATEM SDI Pro ISO
    ATEM Streaming Bridge
    ATEM Studio Converter 2
    ATEM Talkback Converter 4K
    ATEM Television Studio
    ATEM Television Studio 4K8
    ATEM Television Studio HD
    ATEM Television Studio HD8
    ATEM Television Studio HD8 ISO
    ATEM Television Studio Pro 4K
    ATEM Television Studio Pro HD
    Blackmagic Videohub 10x10 12G
    Blackmagic Videohub 120x120 12G
    Blackmagic Videohub 12G
    Blackmagic Videohub 20x20 12G
    Blackmagic Videohub 40x40 12G
    Blackmagic Videohub 80x80 12G
    Blackmagic Videohub Mini 4x2 12G
    Blackmagic Videohub Mini 6x2 12G
    Blackmagic Videohub Mini 8x4 12G
    HyperDeck Extreme 4K HDR
    HyperDeck Extreme 8K HDR
    HyperDeck Extreme Control
    HyperDeck ISO Recorder 100G
    HyperDeck Shuttle 2
    HyperDeck Shuttle 4K Pro
    HyperDeck Shuttle HD
    HyperDeck Studio
    HyperDeck Studio 12G
    HyperDeck Studio 2
    HyperDeck Studio 4K Pro
    HyperDeck Studio HD Mini
    HyperDeck Studio HD Plus
    HyperDeck Studio HD Pro
    HyperDeck Studio Mini
    HyperDeck Studio Pro
    Smart Videohub 12G 40x40
    Smart Videohub 12x12
    Smart Videohub 20x20
    Smart Videohub 40x40
    Smart Videohub CleanSwitch 12x12
    2110 IP SDI to HDMI 12G-10
    Blackmagic 2110 IP Converter 3x3G
    Blackmagic 2110 IP Converter 4x12G PWR
    Blackmagic 2110 IP Converter 8x12G SFP
    Blackmagic 2110 IP Mini BiDirect 12G
    Blackmagic 2110 IP Mini BiDirect 12G SFP
    Blackmagic 2110 IP Mini IP to HDMI
    Blackmagic 2110 IP Mini IP to HDMI SFP
    Blackmagic 2110 IP Presentation Converter
    Blackmagic 2110 IP SDI to HDMI 12G
    Blackmagic 2110 IP UpDownCross 12G
    Blackmagic Audio Monitor 12G
    Blackmagic Audio Monitor 12G G3
    Blackmagic Camera Fiber Converter
    Blackmagic Camera ProDock
    Blackmagic Cinema Camera 6K
    Blackmagic Cloud Backup 8
    Blackmagic Cloud Dock 2
    Blackmagic Cloud Dock 4
    Blackmagic Cloud Pod
    Blackmagic Cloud Store
    Blackmagic Cloud Store Max
    Blackmagic Cloud Store Mini
    Blackmagic Cloud Store Ultra
    Blackmagic Ethernet Switch 360P
    Blackmagic Ethernet Switch 820
    Blackmagic Media Dock
    Blackmagic Media Player 10G
    Blackmagic Micro Studio Camera 4K G2
    Blackmagic MultiDock 10G
    Blackmagic MultiView
    Blackmagic MultiView 16
    Blackmagic MultiView 4
    Blackmagic MultiView 4 HD
    Blackmagic PYXIS 12K
    Blackmagic PYXIS 6K
    Blackmagic PYXIS Monitor
    Blackmagic Pocket Cinema Camera 4K
    Blackmagic Pocket Cinema Camera 6K
    Blackmagic Pocket Cinema Camera 6K G2
    Blackmagic Pocket Cinema Camera 6K Pro
    Blackmagic Pocket Cinema Camera Pro EVF
    Blackmagic SDI Expander 8x12G
    Blackmagic Streaming Decoder 4K
    Blackmagic Streaming Encoder 4K
    Blackmagic Streaming Encoder HD
    Blackmagic Studio Camera 4K
    Blackmagic Studio Camera 4K Plus
    Blackmagic Studio Camera 4K Plus G2
    Blackmagic Studio Camera 4K Pro
    Blackmagic Studio Camera 4K Pro G2
    Blackmagic Studio Camera 6K Pro
    Blackmagic Studio Camera HD
    Blackmagic Studio Converter
    Blackmagic Studio Fiber Converter
    Blackmagic StudioBridge 100G
    Blackmagic StudioBridge 10G PWR
    Blackmagic URSA Broadcast G2
    Blackmagic URSA Cine
    Blackmagic URSA Cine 12K LF
    Blackmagic URSA Cine 17K 65
    Blackmagic URSA Cine EVF
    Blackmagic URSA Cine Immersive
    Blackmagic URSA Cine Studio Viewfinder
    Blackmagic URSA Mini Pro 12K
    Blackmagic URSA Mini Pro 12K OLPF
    Blackmagic URSA Mini Pro 4.6K G2
    Blackmagic URSA Mini Recorder
    Blackmagic URSA Studio Viewfinder G2
    Blackmagic URSA Viewfinder
    Blackmagic UpDownCross 100G
    Blackmagic Video Assist 5 12G
    Blackmagic Video Assist 5 3G
    Blackmagic Video Assist 7 12G
    Blackmagic Video Assist 7 3G
    Blackmagic Web Presenter
    Blackmagic Web Presenter 4K
    Blackmagic Web Presenter HD
    Compact Videohub
    DaVinci Resolve Advanced Panel
    DaVinci Resolve Editor Keyboard
    DaVinci Resolve Micro Color Panel
    DaVinci Resolve Mini Panel
    DaVinci Resolve Replay Editor
    DaVinci Resolve Speed Editor
    DeckLink 4K Extreme 12G
    DeckLink 8K Pro
    DeckLink 8K Pro G2
    DeckLink Duo 2
    DeckLink IP 100G
    DeckLink IP HD
    DeckLink IP HD Optical
    DeckLink IP/SDI HD
    DeckLink Mini Monitor 4K
    DeckLink Mini Monitor HD
    DeckLink Mini Recorder 4K
    DeckLink Mini Recorder HD
    DeckLink Quad 2
    DeckLink Quad HDMI Recorder
    DeckLink SDI 4K
    DeckLink Studio 4K
    Fairlight Advanced Consoles
    Fairlight Desktop Audio Editor
    Fairlight Desktop Console
    Fairlight Live Audio Panel 10
    Fairlight Live Audio Panel 20
    Fairlight Live Audio Panel 40
    Intensity Pro 4K
    Micro Converter BiDirectional SDI/HDMI 12G
    Micro Converter BiDirectional SDI/HDMI 3G
    Micro Converter HDMI to SDI 12G
    Micro Converter HDMI to SDI 3G
    Micro Converter SDI to HDMI 12G
    Micro Converter SDI to HDMI 3G
    Mini Converter Audio to SDI
    Mini Converter HDMI to SDI 6G
    Mini Converter Optical Fiber 12G
    Mini Converter SDI Distribution
    Mini Converter SDI to Audio
    Mini Converter SDI to HDMI 6G
    Mini Converter Sync Generator
    Mini Converter UpDownCross HD
    SmartScope Duo 4K
    SmartView
    SmartView 4K
    SmartView 4K G3
    SmartView Duo
    SmartView HD
    Studio Videohub
    Teranex AV
    Teranex Express
    Teranex Mini
    Teranex Mini SDI to DisplayPort 8K HDR
    Teranex Mini SDI to HDMI 8K HDR
    Teranex Standards Conversion
    Ultimatte 12 4K
    Ultimatte 12 8K
    Ultimatte 12 HD
    Ultimatte 12 HD Mini
    UltraStudio 4K
    UltraStudio 4K Extreme 3
    UltraStudio 4K Mini
    UltraStudio Express HD
    UltraStudio Express Monitor 3G
    UltraStudio Express Recorder 3G
    UltraStudio HD Mini
    UltraStudio Mini Monitor 12G
    UltraStudio Mini Recorder 12G
    UltraStudio Mini Replay 12G
    UltraStudio Monitor 3G
    UltraStudio Recorder 3G
    Universal Videohub 288
    Universal Videohub 72
    Videohub Master Control Pro
    Videohub Smart Control Pro
  `, {
    'ATEM Mini Pro ISO G2': 'ATEM Mini Pro ISO',
    'ATEM TVS HD8': 'ATEM Television Studio HD8',
    'ATEM TVS HD8 ISO': 'ATEM Television Studio HD8 ISO',
    'ATEM TVS 4K8': 'ATEM Television Studio 4K8',
    'ATEM TVS HD': 'ATEM Television Studio HD',
    'ATEM Constellation': 'ATEM Constellation 8K',
    'HyperDeck Studio HD': 'HyperDeck Studio',
    'Smart Videohub 12G 12x12': 'Smart Videohub 12x12',
    'Smart Videohub 12G 20x20': 'Smart Videohub 20x20',
    'Videohub 10x10 12G': 'Blackmagic Videohub 10x10 12G',
    'Videohub 120x120 12G': 'Blackmagic Videohub 120x120 12G',
    'Videohub 12G': 'Blackmagic Videohub 12G',
    'Videohub 20x20 12G': 'Blackmagic Videohub 20x20 12G',
    'Videohub 40x40 12G': 'Blackmagic Videohub 40x40 12G',
    'Videohub 80x80 12G': 'Blackmagic Videohub 80x80 12G',
    'Videohub Mini 4x2 12G': 'Blackmagic Videohub Mini 4x2 12G',
    'Videohub Mini 6x2 12G': 'Blackmagic Videohub Mini 6x2 12G',
    'Videohub Mini 8x4 12G': 'Blackmagic Videohub Mini 8x4 12G',
    '2110 IP Converter 3x3G': 'Blackmagic 2110 IP Converter 3x3G',
    '2110 IP Converter 4x12G PWR': 'Blackmagic 2110 IP Converter 4x12G PWR',
    '2110 IP Converter 8x12G SFP': 'Blackmagic 2110 IP Converter 8x12G SFP',
    '2110 IP Mini BiDirect 12G': 'Blackmagic 2110 IP Mini BiDirect 12G',
    '2110 IP Mini BiDirect 12G SFP': 'Blackmagic 2110 IP Mini BiDirect 12G SFP',
    '2110 IP Mini IP to HDMI': 'Blackmagic 2110 IP Mini IP to HDMI',
    '2110 IP Mini IP to HDMI SFP': 'Blackmagic 2110 IP Mini IP to HDMI SFP',
    '2110 IP Presentation Converter': 'Blackmagic 2110 IP Presentation Converter',
    '2110 IP SDI to HDMI 12G': 'Blackmagic 2110 IP SDI to HDMI 12G',
    '2110 IP UpDownCross 12G': 'Blackmagic 2110 IP UpDownCross 12G',
    'Audio Monitor 12G': 'Blackmagic Audio Monitor 12G',
    'Audio Monitor 12G G3': 'Blackmagic Audio Monitor 12G G3',
    'Camera Fiber Converter': 'Blackmagic Camera Fiber Converter',
    'Camera ProDock': 'Blackmagic Camera ProDock',
    'Cinema Camera 6K': 'Blackmagic Cinema Camera 6K',
    'Cloud Backup 8': 'Blackmagic Cloud Backup 8',
    'Cloud Dock 2': 'Blackmagic Cloud Dock 2',
    'Cloud Dock 4': 'Blackmagic Cloud Dock 4',
    'Cloud Pod': 'Blackmagic Cloud Pod',
    'Cloud Store': 'Blackmagic Cloud Store',
    'Cloud Store Max': 'Blackmagic Cloud Store Max',
    'Cloud Store Mini': 'Blackmagic Cloud Store Mini',
    'Cloud Store Ultra': 'Blackmagic Cloud Store Ultra',
    'Ethernet Switch 360P': 'Blackmagic Ethernet Switch 360P',
    'Ethernet Switch 820': 'Blackmagic Ethernet Switch 820',
    'Media Dock': 'Blackmagic Media Dock',
    'Media Player 10G': 'Blackmagic Media Player 10G',
    'Micro Studio Camera 4K G2': 'Blackmagic Micro Studio Camera 4K G2',
    'MultiDock 10G': 'Blackmagic MultiDock 10G',
    'MultiView': 'Blackmagic MultiView',
    'MultiView 16': 'Blackmagic MultiView 16',
    'MultiView 4': 'Blackmagic MultiView 4',
    'MultiView 4 HD': 'Blackmagic MultiView 4 HD',
    'PYXIS 12K': 'Blackmagic PYXIS 12K',
    'PYXIS 6K': 'Blackmagic PYXIS 6K',
    'PYXIS Monitor': 'Blackmagic PYXIS Monitor',
    'Pocket Cinema Camera 4K': 'Blackmagic Pocket Cinema Camera 4K',
    'Pocket Cinema Camera 6K': 'Blackmagic Pocket Cinema Camera 6K',
    'Pocket Cinema Camera 6K G2': 'Blackmagic Pocket Cinema Camera 6K G2',
    'Pocket Cinema Camera 6K Pro': 'Blackmagic Pocket Cinema Camera 6K Pro',
    'Pocket Cinema Camera Pro EVF': 'Blackmagic Pocket Cinema Camera Pro EVF',
    'SDI Expander 8x12G': 'Blackmagic SDI Expander 8x12G',
    'Streaming Decoder 4K': 'Blackmagic Streaming Decoder 4K',
    'Streaming Encoder 4K': 'Blackmagic Streaming Encoder 4K',
    'Streaming Encoder HD': 'Blackmagic Streaming Encoder HD',
    'Studio Camera 4K': 'Blackmagic Studio Camera 4K',
    'Studio Camera 4K Plus': 'Blackmagic Studio Camera 4K Plus',
    'Studio Camera 4K Plus G2': 'Blackmagic Studio Camera 4K Plus G2',
    'Studio Camera 4K Pro': 'Blackmagic Studio Camera 4K Pro',
    'Studio Camera 4K Pro G2': 'Blackmagic Studio Camera 4K Pro G2',
    'Studio Camera 6K Pro': 'Blackmagic Studio Camera 6K Pro',
    'Studio Camera HD': 'Blackmagic Studio Camera HD',
    'Studio Converter': 'Blackmagic Studio Converter',
    'Studio Fiber Converter': 'Blackmagic Studio Fiber Converter',
    'StudioBridge 100G': 'Blackmagic StudioBridge 100G',
    'StudioBridge 10G PWR': 'Blackmagic StudioBridge 10G PWR',
    'URSA Broadcast G2': 'Blackmagic URSA Broadcast G2',
    'URSA Cine': 'Blackmagic URSA Cine',
    'URSA Cine 12K LF': 'Blackmagic URSA Cine 12K LF',
    'URSA Cine 17K 65': 'Blackmagic URSA Cine 17K 65',
    'URSA Cine EVF': 'Blackmagic URSA Cine EVF',
    'URSA Cine Immersive': 'Blackmagic URSA Cine Immersive',
    'URSA Cine Studio Viewfinder': 'Blackmagic URSA Cine Studio Viewfinder',
    'URSA Mini Pro 12K': 'Blackmagic URSA Mini Pro 12K',
    'URSA Mini Pro 12K OLPF': 'Blackmagic URSA Mini Pro 12K OLPF',
    'URSA Mini Pro 4.6K G2': 'Blackmagic URSA Mini Pro 4.6K G2',
    'URSA Mini Recorder': 'Blackmagic URSA Mini Recorder',
    'URSA Studio Viewfinder G2': 'Blackmagic URSA Studio Viewfinder G2',
    'URSA Viewfinder': 'Blackmagic URSA Viewfinder',
    'UpDownCross 100G': 'Blackmagic UpDownCross 100G',
    'Video Assist 5 12G': 'Blackmagic Video Assist 5 12G',
    'Video Assist 5 3G': 'Blackmagic Video Assist 5 3G',
    'Video Assist 7 12G': 'Blackmagic Video Assist 7 12G',
    'Video Assist 7 3G': 'Blackmagic Video Assist 7 3G',
    'Web Presenter': 'Blackmagic Web Presenter',
    'Web Presenter 4K': 'Blackmagic Web Presenter 4K',
    'Web Presenter HD': 'Blackmagic Web Presenter HD',
    'Videohub 10x10': 'Blackmagic Videohub 10x10 12G',
    'Blackmagic Videohub 10x10': 'Blackmagic Videohub 10x10 12G',
    'Videohub 12G 10x10': 'Blackmagic Videohub 10x10 12G',
    'Videohub 20x20': 'Blackmagic Videohub 20x20 12G',
    'Blackmagic Videohub 20x20': 'Blackmagic Videohub 20x20 12G',
    'Videohub 12G 20x20': 'Blackmagic Videohub 20x20 12G',
    'Videohub 40x40': 'Blackmagic Videohub 40x40 12G',
    'Blackmagic Videohub 40x40': 'Blackmagic Videohub 40x40 12G',
    'Videohub 12G 40x40': 'Blackmagic Videohub 40x40 12G',
    'Videohub 80x80': 'Blackmagic Videohub 80x80 12G',
    'Blackmagic Videohub 80x80': 'Blackmagic Videohub 80x80 12G',
    'Videohub 12G 80x80': 'Blackmagic Videohub 80x80 12G',
    'Videohub 120x120': 'Blackmagic Videohub 120x120 12G',
    'Blackmagic Videohub 120x120': 'Blackmagic Videohub 120x120 12G',
    'Videohub 12G 120x120': 'Blackmagic Videohub 120x120 12G'
  }, name => name.replace(/^Blackmagic (?:Design )?/i, ''));

  const R = window.RelayAdmin;
  const D = window.BMDraw;
  if (!R || !D || !document.getElementById('page-blackmagic')) return;
  const $ = R.$;
  const el = relayUI.el;
  const can = relayUI.can;
  artwork.gallery(document.getElementById('bmModels'));
  const send = relayUI.api;
  const KINDS = { atem: 'ATEM switcher', hyperdeck: 'HyperDeck', videohub: 'Videohub' };
  const DEFAULT_PORT = { atem: 9910, hyperdeck: 9993, videohub: 9990 };
  function showError(text) { $('bmErr').textContent = text || ''; $('bmErr').hidden = !text; }
  const button = relayUI.buttons(showError);
  const field = relayUI.field;

  let state = { devices: [], cables: [] };
  let last = '';
  let face = 'front';
  let cur = null;             // the selected device id
  let sel = null;             // the selected connector on the rack: [device, port]
  let wsel = null;            // the selected connector on the Wiring tab
  let picking = null;         // adding a cable: null, [] (waiting for the first end) or [device, port]
  let hot = null;             // the connector under the pointer on the Wiring tab
  const meOf = {};            // which M/E each switcher's drawing shows
  const hubUI = {};           // each Videohub's chosen output and input, both from 1

  // ------------------------------------------------------------------------------------------- what is drawn
  function views() {
    const out = {};
    state.devices.forEach(function (d) { out[d.id] = D.view(d, meOf[d.id] || 0); });
    return out;
  }
  function ctx(vs) { return { views: vs, cables: state.cables || [] }; }
  function placeOf(d, v) { return d.place || (D.spec(v).form === 'desk' ? 'shelf' : 'rack'); }
  function device(id) { return state.devices.find(function (d) { return d.id === id; }) || null; }
  function hubState(id) { return hubUI[id] || (hubUI[id] = { out: null, inp: null }); }
  function legend(box, which) {
    box.textContent = '';
    const items = which === 'front' ? [['pgm', 'Program / recording'], ['pvw', 'Preview / playing'], ['dis', 'Not from Relay']]
      : [['ok', 'In use now'], ['warn', 'Cabled'], ['info', 'Has a note']];
    items.forEach(function (x) { box.append(el('span', {}, el('i', x[0]), x[1])); });
  }
  const BADGE = { on: 'ok', idle: 'muted', err: 'err', warn: 'warn' };
  function status(d) {
    if (!d.enabled) return ['switched off', 'idle'];
    if (d.connected) return ['Connected', 'on'];
    return [d.error || 'Connecting…', d.error ? 'err' : 'warn'];
  }

  // ------------------------------------------------------------------------------------------- pressing the front
  async function post(path, body) {
    showError('');
    try { await send('POST', '/api/admin/blackmagic/' + path, body); } catch (e) { showError(e.message); }
    setTimeout(refresh, 250);
  }
  function press(d, v, act) {
    const a = act.split(':');
    if (d.kind === 'atem') {
      const me = v.me;
      if (a[0] === 'pgm') return post('program', { device: d.id, me: me, source: +a[1] });
      if (a[0] === 'pvw') return post('preview', { device: d.id, me: me, source: +a[1] });
      if (a[0] === 'cut') return post('cut', { device: d.id, me: me });
      if (a[0] === 'auto') return post('auto', { device: d.id, me: me });
      if (a[0] === 'ftb') return post('fade-to-black', { device: d.id, me: me });
      if (a[0] === 'dsk') return post('downstream-key', { device: d.id, keyer: +a[1], action: 'auto' });
      if (a[0] === 'macro') return post('macro', { device: d.id, slot: +a[1], action: 'run' });
    } else if (d.kind === 'hyperdeck') {
      return post('hyperdeck/' + a[0], { device: d.id });
    } else {
      const ui = hubState(d.id);
      if (a[0] === 'dst') { ui.out = ui.out === +a[1] ? null : +a[1]; ui.inp = null; cur = d.id; return all(); }
      if (a[0] === 'take') {
        if (!ui.out || !ui.inp) { showError('Press an output button, pick an input, then TAKE.'); return; }
        if (v.locks[ui.out] === 'L') { showError('Output ' + ui.out + ' is locked by another control panel.'); return; }
        const o = ui.out, i = ui.inp;
        ui.inp = null;
        return post('videohub/route', { device: d.id, output: o - 1, input: i - 1 });
      }
      if (a[0] === 'lock') {
        if (!ui.out) { showError('Press an output button first.'); return; }
        if (v.locks[ui.out] === 'L') { showError('Another control panel holds that lock.'); return; }
        return post('videohub/lock', { device: d.id, output: ui.out - 1, action: v.locks[ui.out] === 'O' ? 'unlock' : 'lock' });
      }
    }
  }
  function chooseInput(d, n) {
    const ui = hubState(d.id);
    if (!ui.out) return false;
    ui.inp = n;
    return true;
  }

  // ------------------------------------------------------------------------------------------- the rack
  function drawRack(vs) {
    const box = $('bmRack');
    box.textContent = '';
    legend($('bmLegend'), face);
    if (!state.devices.length) { box.append(el('div', { className: 'bmempty', text: 'No devices yet. Add one in Find and add.' })); return; }
    const control = can('blackmagic.control'), manage = can('blackmagic.manage');
    const shelf = el('div', 'bmshelf', el('span', { className: 'bmcap', text: 'Shelf' }));
    state.devices.forEach(function (d) {
      const v = vs[d.id];
      const unit = el('div', 'bmunit' + (d.id === cur ? ' on' : ''), el('span', { className: 'bmcap', text: d.name + ' · ' + (d.product || D.NAMES[v.drawing]) }));
      const svg = D.draw(v, face, { control: control && d.id === cur, manage: manage, ui: hubState(d.id), ctx: ctx(vs),
        sel: sel && sel[0] === d.id ? sel[1] : null });
      unit.append(svg);
      D.wire(svg, v, ctx(vs), {
        port: function (pid) {
          const p = D.findPort(v, pid);
          if (d.kind === 'videohub' && p && p.input && d.id === cur) chooseInput(d, p.input);
          cur = d.id; sel = [d.id, pid]; all();
        },
        act: function (act) { if (d.id === cur) press(d, v, act); }
      });
      unit.addEventListener('click', function () { if (cur !== d.id) { cur = d.id; sel = null; all(); } });
      relayUI.buildingTag(unit, 'blackmagic', 'devices', d.id);
      (placeOf(d, v) === 'shelf' ? shelf : box).append(unit);
    });
    if (shelf.children.length > 1) box.append(shelf);
  }

  function inspector(box, vs, end, opts) {
    const d = end && device(end[0]);
    const v = d && vs[d.id];
    const p = v && D.findPort(v, end[1]);
    if (!p) {
      box.append(el('p', { className: 'muted', text: 'Hover a connector for its details. Click one to pin it here and add a note about what is plugged in.' }));
      return;
    }
    const info = D.portInfo(v, p, ctx(vs));
    box.append(el('div', 'bmbetween', el('b', { text: info.title }), el('span', { className: 'badge ' + (info.live ? 'ok' : 'muted'), text: info.live ? 'In use' : 'Idle' })));
    const dl = el('dl', 'bmkv');
    [['Connector', info.kind + ' · ' + info.dir], ['Label on the device', info.label || '—'], ['Format', info.format], ['Now', info.now || '—'],
      ['Cable', info.cable || 'Not recorded']].forEach(function (r) { relayUI.kv(dl, r[0], r[1]); });
    box.append(dl);
    const manage = can('blackmagic.manage');
    if (manage) {
      const ta = el('textarea', { rows: 2, value: info.note, maxLength: 120,
        placeholder: 'What is plugged in here, e.g. "Cam 2 cable, stage left wall plate B3"' });
      box.append(field('Note for the crew', ta), el('span', { className: 'hint', text: 'Kept with the device in Relay. Shows on hover and in Ports and notes.' }));
      const acts = el('div', 'ctl');
      acts.append(button('Save note', function () { return saveNote(d.id, p.id, ta.value); }, 'primary sm'));
      if (info.cableId) acts.append(button('Remove cable', function () { return removeCable(info.cableId); }, 'sm'));
      box.append(acts);
    } else if (info.note) box.append(el('p', { className: 'note', text: info.note }));
    if (opts && opts.route && d.kind === 'videohub' && p.input && can('blackmagic.control')) {
      const ui = hubState(d.id);
      box.append(el('div', 'ctl', button(ui.out ? 'Route to output ' + ui.out : 'Press an output first', function () {
        if (chooseInput(d, p.input)) return press(d, v, 'take');
      }, 'sm')));
    }
  }
  async function saveNote(did, pid, text) {
    draw(await send('POST', '/api/admin/blackmagic/notes', { device: did, port: pid, text: text.trim() }));
  }
  async function removeCable(id) {
    draw(await send('DELETE', '/api/admin/blackmagic/cables/' + encodeURIComponent(id)));
  }

  function drawDrawer(vs) {
    const box = $('bmDrawer');
    box.textContent = '';
    editing = null;
    const d = device(cur);
    if (!d) return;
    const v = vs[d.id];
    const top = el('section');
    const st = status(d);
    top.append(el('div', 'bmbetween bmhead', el('b', { text: d.name }), el('span', { className: 'badge ' + BADGE[st[1]], text: st[0] })));
    top.append(el('p', { className: 'muted', text: (d.product || KINDS[d.kind]) + ' · ' + d.host }));
    // Keep the interactive port map and buttons server-driven.
    artwork.attach(top, d.product, d.model, d.name);
    if (d.refound) top.append(el('div', { className: 'note ok', text: d.refound }));
    if (face === 'back') top.append(el('p', { className: 'hint', text: 'The back of the rack: each connector shows what Relay knows is on it, the label the device reports, its cable and your note. Click one to read it here.' }));
    else if (d.connected) {
      if (d.kind === 'atem') atemPanel(d, v, top);
      else if (d.kind === 'hyperdeck') deckPanel(d, v, top);
      else hubPanel(d, v, top);
    }
    if (can('blackmagic.manage')) top.append(settings(d));
    box.append(top);
    const insp = el('section');
    inspector(insp, vs, sel && sel[0] === d.id ? sel : null, { route: true });
    box.append(insp);
  }

  function atemPanel(d, v, box) {
    const control = can('blackmagic.control');
    box.append(el('p', { className: 'hint', text: 'Press PROGRAM to cut a source on air, PREVIEW to line it up, then CUT or AUTO. Dimmed buttons are done on the switcher.' }));
    if (d.old_firmware) box.append(el('div', { className: 'note warn', text: 'This switcher runs firmware older than 8.0.1. Cuts and tally work; update it with ATEM Setup for full support.' }));
    if ((d.mix_effects || []).length > 1) {
      const pick = el('select');
      d.mix_effects.forEach(function (m) { pick.append(el('option', { value: m.me, text: 'M/E ' + (m.me + 1), selected: m.me === v.me })); });
      pick.onchange = function () { meOf[d.id] = +pick.value; all(); };
      box.append(field('The panel shows', pick));
    }
    if (control) {
      box.append(el('div', 'bmgap', button('Cut', function () { return press(d, v, 'cut'); }, 'primary'),
        button('Auto', function () { return press(d, v, 'auto'); }), button('Fade to black', function () { return press(d, v, 'ftb'); })));
    }
    // The drawn front has buttons for twelve inputs; a larger switcher is also picked from a list.
    const inputs = (d.inputs || []).filter(function (i) { return i.id >= 1 && i.id <= 40; });
    if (control && inputs.length > 12) {
      const mix = (d.mix_effects || []).filter(function (m) { return m.me === v.me; })[0] || {};
      ['program', 'preview'].forEach(function (bus) {
        const pick = el('select');
        inputs.forEach(function (i) { pick.append(el('option', { value: i.id, text: i.id + '. ' + i.name, selected: mix[bus] === i.id })); });
        pick.onchange = function () { post(bus, { device: d.id, me: v.me, source: +pick.value }).catch(function (e) { showError(e.message); }); };
        box.append(field(bus === 'program' ? 'Program input' : 'Preview input', pick));
      });
    }
    const macros = el('div', 'bmgap');
    if (!(d.macros || []).length) macros.append(el('span', { className: 'muted', text: 'None recorded on the switcher.' }));
    (d.macros || []).forEach(function (m) {
      const label = m.name || 'Macro ' + (m.slot + 1);
      macros.append(control ? button(label, function () { return post('macro', { device: d.id, slot: m.slot, action: 'run' }); }, 'sm')
        : el('span', { className: 'badge', text: label }));
    });
    if ((d.macros || []).length && control) macros.append(button('Stop macro', function () { return post('macro', { device: d.id, slot: 0, action: 'stop' }); }, 'sm quiet'));
    box.append(el('div', 'field', el('label', { text: 'Macros' }), macros));
    // DSK 1 and 2 on the front take a key with its transition; putting one straight on or off air is here.
    if (control && d.downstream_keyers) {
      const keys = el('details', {}, el('summary', { text: 'Downstream keys' }));
      for (let k = 0; k < d.downstream_keyers; k++) {
        keys.append(el('div', 'bmgap', el('span', { className: 'muted', text: 'Key ' + (k + 1) }),
          button('On air', function () { return post('downstream-key', { device: d.id, keyer: k, action: 'on' }); }, 'sm'),
          button('Off air', function () { return post('downstream-key', { device: d.id, keyer: k, action: 'off' }); }, 'sm')));
      }
      box.append(keys);
    }
  }

  const DECK = { record: 'Recording', stop: 'Stopped', stopped: 'Stopped', play: 'Playing', preroll: 'Getting ready',
    forward: 'Fast forward', rewind: 'Rewinding', jog: 'Jogging', shuttle: 'Shuttling' };
  function minutes(seconds) {
    if (!seconds) return 'full or unknown';
    const h = Math.floor(seconds / 3600), m = Math.floor((seconds % 3600) / 60);
    return h ? h + ' h ' + m + ' min left' : Math.max(1, m) + ' min left';
  }
  function deckPanel(d, v, box) {
    const h = d.hyperdeck || {};
    const dl = el('dl', 'bmkv');
    relayUI.kv(dl, 'State', DECK[h.status] || 'Unknown');
    relayUI.kv(dl, 'Clip', h.clip && h.clip.name ? h.clip.id + '. ' + h.clip.name : '');
    relayUI.kv(dl, 'Timecode', h.timecode);
    relayUI.kv(dl, 'Format', h.video_format);
    (h.slots || []).forEach(function (s) {
      relayUI.kv(dl, 'Slot ' + s.id, s.status === 'mounted' ? (s.volume || 'Disk') + ', recording time ' + minutes(s.seconds_left) : (s.status === 'empty' ? 'No disk' : s.status || '—'));
    });
    box.append(dl);
    if (h.notice) box.append(el('div', { className: 'note warn', text: h.notice }));
    if (h.remote_enabled === false) box.append(el('div', { className: 'note warn', text: 'Remote control is turned off on the HyperDeck, so Relay can look but not control it.' }));
    if (can('blackmagic.control')) {
      box.append(el('div', 'bmgap', button('Record', function () { return post('hyperdeck/record', { device: d.id }); }, h.status === 'record' ? '' : 'primary'),
        button('Stop', function () { return post('hyperdeck/stop', { device: d.id }); }), button('Play', function () { return post('hyperdeck/play', { device: d.id }); })));
    }
    const clips = (h.clips || []).slice(-8);
    if (clips.length) {
      const list = el('details', {}, el('summary', { text: 'Last clips on the current disk' }));
      clips.forEach(function (c) { list.append(el('div', { className: 'mono', text: c.id + '. ' + c.name + '  ' + c.duration })); });
      box.append(list);
    }
  }

  function portName(p, kind) { return p.label || (kind + ' ' + (p.n + 1)); }
  function hubPanel(d, v, box) {
    const h = d.videohub || {};
    const control = can('blackmagic.control'), manage = can('blackmagic.manage');
    const ui = hubState(d.id);
    if (h.notice) box.append(el('div', { className: 'note warn', text: h.notice }));
    if (h.present === false) box.append(el('div', { className: 'note warn', text: 'The router says its video hardware is not present.' }));
    box.append(el('p', { className: 'hint', text: 'Press an output on the front, choose an input here or on the back, then TAKE.' }));
    if (control) {
      const pick = el('select', { disabled: !ui.out });
      pick.append(el('option', { value: '', text: ui.out ? 'Choose an input for output ' + ui.out : 'Press an output first' }));
      (h.inputs || []).forEach(function (i) { pick.append(el('option', { value: i.n + 1, text: (i.n + 1) + '. ' + portName(i, 'Input'), selected: ui.inp === i.n + 1 })); });
      pick.onchange = function () { if (pick.value) { chooseInput(d, +pick.value); all(); } };
      box.append(field('Input', pick));
    }
    const presets = el('div', 'bmgap');
    (d.presets || []).forEach(function (p) {
      if (control) {
        presets.append(button(p.name, async function () {
          const res = await send('POST', '/api/admin/blackmagic/videohub/presets/apply', { device: d.id, preset: p.id });
          if (res.left_out) showError(res.left_out + ' output(s) were left out: locked by another surface or gone.');
          setTimeout(refresh, 250);
        }, 'sm'));
      } else presets.append(el('span', { className: 'badge', text: p.name }));
    });
    if (!(d.presets || []).length) presets.append(el('span', { className: 'muted', text: 'None saved yet.' }));
    box.append(el('div', 'field', el('label', { text: 'Presets' }), presets));
    const more = el('details', {}, el('summary', { text: 'All routes, presets and labels' }));
    more.open = !!routesOpen[d.id];
    more.ontoggle = function () { routesOpen[d.id] = more.open; };
    allRoutes(d, h, more, control, manage);
    box.append(more);
  }
  // The routes are core's route editor (relayUI.routeEditor, #546): outputs down, inputs across, scoped to this
  // router's gear. Core stores a route and this module applies it. One editor per router, kept across redraws.
  const routesOpen = {}, editors = {};
  function routesFor(d, h) {
    let r = editors[d.id];
    if (!r) {
      const host = el('div');
      r = editors[d.id] = { host: host, sig: '', editor: relayUI.routeEditor(host, { kind: 'video', provider: 'blackmagic', gear: d.gear_id,
        perm: 'blackmagic.control', empty: 'The router\'s outputs show here once it has connected.' }) };
    }
    const sig = JSON.stringify([(h.outputs || []).map(function (o) { return [o.n, o.input, o.label]; }), (h.inputs || []).map(function (i) { return i.label; })]);
    if (r.sig && sig !== r.sig) r.editor.reload();
    r.sig = sig;
    return r.host;
  }
  function allRoutes(d, h, box, control, manage) {
    box.append(routesFor(d, h));
    // Locks belong to the router, not to a route: an output locked by this computer, another panel, or open.
    const locks = (h.outputs || []).filter(function (o) { return manage || o.lock === 'L'; });
    if (locks.length) {
      const body = el('tbody');
      locks.forEach(function (o) {
        const lock = el('td');
        if (o.lock === 'L') lock.append(el('span', { className: 'badge warn', text: 'Another panel' }));
        else lock.append(button(o.lock === 'O' ? 'Unlock' : 'Lock', function () {
          return post('videohub/lock', { device: d.id, output: o.n, action: o.lock === 'O' ? 'unlock' : 'lock' });
        }, 'sm'));
        body.append(el('tr', {}, el('td', { text: (o.n + 1) + '. ' + portName(o, 'Output') }), lock));
      });
      box.append(el('div', 'tablescroll', el('table', 'dt', el('thead', {}, el('tr', {}, el('th', { text: 'Output' }), el('th', { text: 'Lock' }))), body)));
    }
    if (manage) {
      (d.presets || []).forEach(function (p) {
        box.append(el('div', 'bmgap', el('span', { text: p.name }), el('span', { className: 'muted', text: p.outputs === undefined ? '' : p.outputs + ' outputs' }),
          button('Delete', async function () {
            if (!(await relayUI.confirm('Delete the preset "' + p.name + '"?'))) return;
            draw(await send('DELETE', '/api/admin/blackmagic/videohub/presets/' + encodeURIComponent(d.id) + '/' + encodeURIComponent(p.id)));
          }, 'sm quiet')));
      });
      const name = el('input', { maxLength: 60, placeholder: 'Program to overflow', autocomplete: 'off' });
      box.append(field('Save the current routing as', name), el('div', 'ctl', button('Save preset', async function () {
        draw(await send('POST', '/api/admin/blackmagic/videohub/presets', { device: d.id, name: name.value }));
      }, 'sm')));
      const edits = { input: {}, output: {} };
      const labels = el('details', {}, el('summary', { text: 'Rename inputs and outputs' }));
      ['input', 'output'].forEach(function (kind) {
        (kind === 'input' ? h.inputs || [] : h.outputs || []).forEach(function (p) {
          const inp = el('input', { value: p.label, maxLength: 60, autocomplete: 'off' });
          inp.setAttribute('aria-label', (kind === 'input' ? 'Input ' : 'Output ') + (p.n + 1) + ' label');
          inp.oninput = function () { edits[kind][p.n] = inp.value; };
          labels.append(el('div', 'bmgap', el('span', { className: 'mono', text: (kind === 'input' ? 'In ' : 'Out ') + (p.n + 1) }), inp));
        });
      });
      labels.append(el('div', 'ctl', button('Save labels', async function () {
        for (const kind of ['input', 'output']) {
          const out = {};
          Object.keys(edits[kind]).forEach(function (n) { if (edits[kind][n].trim()) out[n] = edits[kind][n]; });
          if (Object.keys(out).length) await send('POST', '/api/admin/blackmagic/videohub/labels', { device: d.id, kind: kind, labels: out });
        }
        setTimeout(refresh, 400);
      }, 'primary sm')));
      box.append(labels);
    }
  }

  function settings(d) {
    const box = el('details', 'bmsettings', el('summary', { text: 'Settings' }));
    const name = el('input', { value: d.name, maxLength: 40 });
    const host = el('input', { value: d.host, maxLength: 253, spellcheck: false, autocomplete: 'off' });
    const port = el('input', { type: 'number', min: 1, max: 65535, value: d.port });
    const drawing = el('select');
    drawing.append(el('option', { value: '', text: 'Automatic (' + D.NAMES[D.auto(d)] + ')' }));
    Object.keys(D.NAMES).filter(function (k) { return sameKind(d.kind, k); })
      .forEach(function (k) { drawing.append(el('option', { value: k, text: D.NAMES[k], selected: d.drawing === k })); });
    const place = el('select');
    [['', 'Automatic'], ['rack', 'In the rack'], ['shelf', 'On the shelf']].forEach(function (o) { place.append(el('option', { value: o[0], text: o[1], selected: (d.place || '') === o[0] })); });
    box.append(field('Name', name), field('Address', host), field('Port', port), field('Drawing', drawing), field('Where it is drawn', place));
    // The building it is in (#1028): drawn only when the church has more than one, saved by core as soon as it is chosen.
    relayUI.buildingPicker(box, { module: 'blackmagic', list: 'devices', id: d.id });
    if (d.version) box.append(el('p', { className: 'hint', text: 'Protocol ' + d.version + (d.uid ? ' · followed by its network id' : '') }));
    const on = el('input', { type: 'checkbox', checked: d.enabled });
    box.append(el('label', 'chk chk-inline', on, ' Connect to this device'));
    let first = null, tally = null;
    if (d.kind === 'atem') {
      first = el('input', { type: 'number', min: 1, max: 901, value: (d.tally_offset || 0) + 1 });
      tally = el('input', { type: 'checkbox', checked: !!d.tally });
      box.append(el('label', 'chk chk-inline', tally, ' Drives the tally lights'), field('First camera number', first),
        el('span', { className: 'hint', text: 'Camera 1 on this switcher shows as this number on the tally screens. Give each switcher that drives tally its own range, like 1 and 101.' }));
    }
    // Typed or ticked here and not saved: the refresh leaves the panel alone while these settings are open.
    [name, host, port, drawing, place, on, first, tally].forEach(function (x) {
      if (x) x.addEventListener('input', function () { editing = box; });
    });
    box.append(el('div', 'ctl',
      button('Save', function () {
        const changes = { name: name.value, host: host.value, port: +port.value || DEFAULT_PORT[d.kind], drawing: drawing.value, place: place.value, enabled: on.checked };
        if (d.kind === 'atem') { changes.tally = tally.checked; changes.tally_offset = Math.max(0, (+first.value || 1) - 1); }
        return save(d, changes);
      }, 'primary sm'),
      button('Remove', async function () {
        if (!(await relayUI.confirm('Remove ' + d.name + ' from Relay? The device itself is not changed.'))) return;
        cur = null; sel = null;
        draw(await send('DELETE', '/api/admin/blackmagic/devices/' + encodeURIComponent(d.id)));
      }, 'sm danger')));
    return box;
  }
  function sameKind(kind, drawingId) {
    if (kind === 'hyperdeck') return drawingId === 'hyperdeck-studio';
    if (kind === 'videohub') return drawingId === 'videohub';
    return drawingId !== 'hyperdeck-studio' && drawingId !== 'videohub';
  }
  async function save(d, changes) {
    showError('');
    draw(await send('PUT', '/api/admin/blackmagic/devices/' + encodeURIComponent(d.id), changes));
  }

  // ------------------------------------------------------------------------------------------- wiring
  function drawWiring(vs) {
    const w = $('bmWire');
    w.textContent = '';
    if (!state.devices.length) { w.append(el('div', { className: 'bmempty', text: 'No devices yet.' })); return; }
    const racked = state.devices.filter(function (d) { return placeOf(d, vs[d.id]) !== 'shelf'; })
      .concat(state.devices.filter(function (d) { return placeOf(d, vs[d.id]) === 'shelf'; }));
    racked.forEach(function (d) {
      const v = vs[d.id];
      const row = el('div', 'bmrow', el('div', {}, el('b', { text: d.name }), el('small', { text: (d.product || D.NAMES[v.drawing]) + (placeOf(d, v) === 'shelf' ? ' · shelf' : '') })));
      const svg = D.draw(v, 'back', { ctx: ctx(vs), sel: wsel && wsel[0] === d.id ? wsel[1] : null });
      if (picking && picking.length) {
        const p = Array.prototype.find.call(svg.querySelectorAll('[data-port]'), function (n) { return picking[0] === d.id && n.dataset.port === picking[1]; });
        if (p) p.classList.add('pick');
      }
      row.append(svg);
      D.wire(svg, v, ctx(vs), { port: function (pid) { pickPort(d.id, pid); } });
      svg.addEventListener('mouseover', function (e) {
        const p = e.target.closest('[data-port]');
        const k = p ? d.id + ':' + p.dataset.port : null;
        if (k !== hot) { hot = k; highlight(); }
      });
      svg.addEventListener('mouseleave', function () { hot = null; highlight(); });
      w.append(row);
    });
    w.append(D.svgEl('svg', { class: 'bmcables' }));
    cables(vs);
    const insp = $('bmWireInsp');
    insp.textContent = '';
    inspector(insp, vs, wsel);
    chain(vs);
    suggestions(vs);
  }
  async function pickPort(did, pid) {
    if (picking) {
      if (!picking.length) { picking = [did, pid]; cableNote('Now click the other end of the cable.'); drawWiring(views()); return; }
      const a = picking;
      picking = null;
      cableNote('');
      if (a[0] === did && a[1] === pid) { drawWiring(views()); return; }
      try { draw(await send('POST', '/api/admin/blackmagic/cables', { a: a, b: [did, pid] })); } catch (e) { showError(e.message); drawWiring(views()); }
      return;
    }
    wsel = [did, pid];
    drawWiring(views());
  }
  function cableNote(text) { relayUI.say('bmCableNote', text, false, { plain: true, hide: true }); }
  function centre(did, pid, box) {
    const svg = Array.prototype.find.call(document.querySelectorAll('#bmWire svg.hw'), function (s) { return s.dataset.dev === did; });
    const g = svg && Array.prototype.find.call(svg.querySelectorAll('[data-port]'), function (n) { return n.dataset.port === pid; });
    if (!g) return null;
    const r = g.getBoundingClientRect();
    return { x: r.left + r.width / 2 - box.left, y: r.top + r.height / 2 - box.top - 4 };
  }
  function onProgram(c, vs) {
    return [c.a, c.b].some(function (end) {
      const v = vs[end[0]];
      if (!v) return false;
      if (v.kind === 'atem') return end[1] === 'in' + v.pgm || end[1] === 'out0';
      return v.kind === 'hyperdeck' && v.status === 'record' && end[1] === 'sdiin';
    });
  }
  function cables(vs) {
    const w = $('bmWire'), cs = w.querySelector('svg.bmcables');
    if (!cs || !w.offsetParent) return;
    cs.textContent = '';
    const box = w.getBoundingClientRect();
    (state.cables || []).forEach(function (c) {
      const a = centre(c.a[0], c.a[1], box), b = centre(c.b[0], c.b[1], box);
      if (!a || !b) return;
      const dy = Math.max(40, Math.abs(b.y - a.y) / 2);
      const path = D.svgEl('path', { d: 'M' + a.x + ',' + a.y + ' C' + a.x + ',' + (a.y + dy) + ' ' + b.x + ',' + (b.y - dy) + ' ' + b.x + ',' + b.y }, cs);
      const va = vs[c.a[0]], pa = va && D.findPort(va, c.a[1]);
      const live = pa ? D.portInfo(va, pa, ctx(vs)).live : false;
      path.setAttribute('class', (live ? 'live' : '') + (onProgram(c, vs) ? ' pgm' : ''));
      path.dataset.k = c.a.join(':') + '|' + c.b.join(':');
    });
    highlight();
  }
  function highlight() {
    document.querySelectorAll('#bmWire .bmcables path').forEach(function (p) { p.classList.toggle('hot', !!hot && p.dataset.k.split('|').indexOf(hot) >= 0); });
  }
  /* Camera to recording, following recorded cables back from the switcher's program input and on from its program out. */
  function chain(vs) {
    const box = $('bmChain');
    box.textContent = '';
    const sw = state.devices.find(function (d) { return d.kind === 'atem' && d.connected; });
    if (!sw) { box.append(el('span', { className: 'muted', text: 'No switcher connected.' })); return; }
    const v = vs[sw.id], parts = [];
    const from = (state.cables || []).find(function (c) { return (c.b[0] === sw.id && c.b[1] === 'in' + v.pgm) || (c.a[0] === sw.id && c.a[1] === 'in' + v.pgm); });
    if (from) {
      const other = from.b[0] === sw.id ? from.a : from.b, ov = vs[other[0]];
      if (ov && ov.kind === 'videohub') {
        const o = +other[1].replace('out', ''), src = ov.routes[o - 1];
        if (src) parts.push([ov.inputs[src - 1], '']);
        parts.push([ov.name + ' ' + (src || '?') + ' → ' + o, '']);
      } else if (ov) parts.push([ov.name, '']);
    }
    parts.push([sw.name + ': ' + (v.inputs[v.pgm] || '—'), 'pgm']);
    (state.cables || []).forEach(function (c) {
      const mine = c.a[0] === sw.id && c.a[1] === 'out0' ? c.b : c.b[0] === sw.id && c.b[1] === 'out0' ? c.a : null;
      if (!mine || !vs[mine[0]]) return;
      const ov = vs[mine[0]];
      if (ov.kind === 'videohub') {
        const n = +mine[1].replace('in', '');
        parts.push(['PGM → ' + ov.name + ' in ' + n, '']);
        ov.routes.forEach(function (src, o) {
          if (src !== n) return;
          const down = (state.cables || []).find(function (k) { return (k.a[0] === ov.id && k.a[1] === 'out' + (o + 1)) || (k.b[0] === ov.id && k.b[1] === 'out' + (o + 1)); });
          const end = down && (down.a[0] === ov.id ? down.b : down.a);
          const dv = end && vs[end[0]];
          if (dv) parts.push([dv.name + (dv.kind === 'hyperdeck' && dv.status === 'record' ? ' ● recording' : ''), dv.kind === 'hyperdeck' && dv.status === 'record' ? 'pgm' : '']);
          else parts.push([ov.outputs[o], '']);
        });
      } else parts.push([ov.name + (ov.kind === 'hyperdeck' && ov.status === 'record' ? ' ● recording' : ''), ov.kind === 'hyperdeck' && ov.status === 'record' ? 'pgm' : '']);
    });
    parts.forEach(function (x, i) { if (i) box.append(el('i', { text: '→' })); box.append(el('span', { className: x[1], text: x[0] })); });
  }
  /* A Videohub output whose label names a switcher input ("ATEM 3", or that input's own name), not yet cabled. */
  function suggest(vs) {
    const out = [], taken = {};
    (state.cables || []).forEach(function (c) { taken[c.a.join(':')] = taken[c.b.join(':')] = true; });
    const switchers = state.devices.filter(function (d) { return d.kind === 'atem'; });
    state.devices.filter(function (d) { return d.kind === 'videohub'; }).forEach(function (h) {
      vs[h.id].outputs.forEach(function (label, o) {
        if (taken[h.id + ':out' + (o + 1)]) return;
        const m = /^(?:atem|switcher|sw)\s*(?:in(?:put)?\s*)?(\d{1,2})$/i.exec(label.trim());
        switchers.forEach(function (s) {
          const v = vs[s.id];
          let n = m && switchers.length === 1 ? +m[1] : 0;
          if (!n) Object.keys(v.inputs).forEach(function (k) { if (+k >= 1 && +k <= 40 && v.inputs[k].toLowerCase() === label.trim().toLowerCase()) n = +k; });
          if (n && D.findPort(v, 'in' + n) && !taken[s.id + ':in' + n]) out.push({ a: [h.id, 'out' + (o + 1)], b: [s.id, 'in' + n], text: h.name + ' ' + label + ' → ' + s.name + ' IN ' + n });
        });
      });
    });
    return out;
  }
  function suggestions(vs) {
    const box = $('bmSuggest');
    box.textContent = '';
    const list = suggest(vs);
    if (!list.length) { box.append(el('span', { className: 'muted', text: 'No suggestions right now.' })); return; }
    if (!can('blackmagic.manage')) { box.append(el('span', { className: 'muted', text: list.length + ' suggested; someone who manages Blackmagic can confirm them.' })); return; }
    box.append(button('Confirm ' + list.length + (list.length === 1 ? ' suggestion' : ' suggestions'), async function () {
      let res = null;
      for (const s of list) res = await send('POST', '/api/admin/blackmagic/cables', { a: s.a, b: s.b });
      if (res) draw(res);
    }, 'primary sm'));
    const more = el('details', {}, el('summary', { text: 'Show them' }));
    list.forEach(function (s) { more.append(el('div', { className: 'hint', text: s.text })); });
    box.append(more);
  }

  // ------------------------------------------------------------------------------------------- ports and notes
  let dirty = {};
  let editing = null;       // the settings box with unsaved edits
  function drawPorts(vs) {
    const pick = $('bmPortDev');
    const want = pick.value;
    pick.textContent = '';
    pick.append(el('option', { value: '', text: 'All devices' }));
    state.devices.forEach(function (d) { pick.append(el('option', { value: d.id, text: d.name, selected: d.id === want })); });
    const only = $('bmPortUsed').checked, manage = can('blackmagic.manage');
    const body = $('bmPortRows');
    body.textContent = '';
    state.devices.forEach(function (d) {
      if (want && want !== d.id) return;
      const v = vs[d.id];
      D.spec(v).back.items.forEach(function (p) {
        if (p.t !== 'port') return;
        const i = D.portInfo(v, p, ctx(vs));
        if (only && !i.live && !i.cabled && !i.note) return;
        const note = el('td');
        if (manage) {
          const inp = el('input', { value: i.note, placeholder: 'Add a note', maxLength: 120 });
          inp.setAttribute('aria-label', 'Note for ' + i.title);
          inp.addEventListener('input', function () { dirty[d.id + ':' + p.id] = [d.id, p.id, inp.value]; });
          note.append(inp);
        } else note.textContent = i.note;
        body.append(el('tr', {}, el('td', { text: d.name }), el('td', { className: 'mono', text: p.label }), el('td', { text: i.label || '—' }),
          el('td', {}, el('span', { className: 'badge ' + (i.live ? 'ok' : 'muted'), text: i.format || (i.live ? 'In use' : 'None') })),
          el('td', { className: 'muted', text: i.now || i.cable }), note));
      });
    });
    if (!body.children.length) body.append(el('tr', {}, el('td', { colSpan: 6, className: 'muted', text: 'Nothing to show.' })));
  }

  // ------------------------------------------------------------------------------------------- find and add
  function drawOrder(vs) {
    const body = $('bmOrderRows');
    body.textContent = '';
    const manage = can('blackmagic.manage');
    let n = 0;
    state.devices.forEach(function (d, i) {
      const v = vs[d.id];
      const shelf = placeOf(d, v) === 'shelf';
      if (!shelf) n += 1;
      const handle = el('td', 'bmhandle');
      const acts = el('td');
      if (manage) {
        const up = button('↑', function () { return move(i, -1); }, 'sm quiet'); up.disabled = i === 0; up.setAttribute('aria-label', 'Move ' + d.name + ' up');
        const down = button('↓', function () { return move(i, 1); }, 'sm quiet'); down.disabled = i === state.devices.length - 1; down.setAttribute('aria-label', 'Move ' + d.name + ' down');
        handle.append(up, down);
        acts.append(button('Edit', function () { cur = d.id; sel = null; tab('rack'); all(); const s = $('bmDrawer').querySelector('details.bmsettings'); if (s) s.open = true; }, 'sm'));
      }
      const model = el('td', { text: d.product || d.model || D.NAMES[v.drawing] });
      artwork.attach(model, d.product, d.model, d.name);
      body.append(el('tr', {}, handle, el('td', { text: d.name }), model,
        el('td', { className: 'mono', text: d.host }), el('td', { text: shelf ? 'Shelf' : 'Rack, ' + n }), acts));
    });
    $('bmNone').hidden = state.devices.length > 0;
  }
  /* One card per drawing, drawn from a made-up device of that model. */
  async function move(i, by) {
    const ids = state.devices.map(function (d) { return d.id; });
    const t = ids[i]; ids[i] = ids[i + by]; ids[i + by] = t;
    draw(await send('POST', '/api/admin/blackmagic/order', { ids: ids }));
  }
  function drawFound(result) {
    const table = $('bmFound');
    const body = table.querySelector('tbody');
    body.textContent = '';
    const found = result.found || [];
    $('bmScanNote').hidden = false;
    $('bmScanNote').textContent = found.length
      ? 'Found ' + found.length + (found.length === 1 ? ' device.' : ' devices.')
      : 'Nothing answered. ' + (result.probed ? 'Check the device is on this network, or add it by its address.'
        : 'Try again with "every address on this subnet", or add it by its address.');
    table.hidden = !found.length;
    found.forEach(function (f) {
      let act;
      if (!f.addable) act = el('span', { className: 'muted', text: 'Not controlled by Relay' });
      else if (f.added) act = el('span', { className: 'ok', text: 'Added' });
      else {
        act = button('Add', async function () {
          const body = { kind: f.family, name: f.name, host: f.address, uid: f.uid, model: f.model };
          if (f.port && f.family === 'atem') body.port = f.port;
          draw(await send('POST', '/api/admin/blackmagic/devices', body));
          f.added = true; drawFound(result);
        }, 'primary');
        if (!f.address) { act.disabled = true; act.title = 'It did not say its address: add it by address below.'; }
      }
      const name = el('td', {}, el('div', { text: f.name }), f.model && f.model !== f.name ? el('div', { className: 'muted', text: f.model }) : null);
      artwork.attach(name, f.model, f.name);
      body.append(el('tr', {}, name, el('td', { text: f.kind }), el('td', { className: 'mono', text: f.address || f.host || '—' }),
        el('td', { className: 'mono', text: f.firmware || '—' }), el('td', {}, act)));
    });
  }
  $('bmScan').onclick = async function () {
    const b = $('bmScan');
    showError(''); b.disabled = true; b.textContent = 'Scanning…';
    try { drawFound(await send('POST', '/api/admin/blackmagic/scan', { probe: $('bmProbe').checked })); } catch (e) { showError(e.message); }
    b.disabled = false; b.textContent = 'Scan';
  };
  $('bmAddBtn').onclick = async function () {
    showError('');
    try {
      const kind = $('bmKind').value;
      const body = { kind: kind, host: $('bmHost').value, port: +$('bmPort').value || DEFAULT_PORT[kind] };
      if ($('bmName').value.trim()) body.name = $('bmName').value;
      draw(await send('POST', '/api/admin/blackmagic/devices', body));
      $('bmHost').value = ''; $('bmName').value = '';
    } catch (e) { showError(e.message); }
  };
  $('bmShowFind').onclick = function () { $('bmFind').hidden = !$('bmFind').hidden; if (!$('bmFind').hidden) $('bmScan').click(); };
  $('bmShowAdd').onclick = function () { $('bmAdd').hidden = !$('bmAdd').hidden; if (!$('bmAdd').hidden) $('bmHost').focus(); };
  $('bmKind').onchange = function () { $('bmPort').value = DEFAULT_PORT[$('bmKind').value]; };

  // ------------------------------------------------------------------------------------------- tabs, face, the page
  const PANES = { rack: 'bmPaneRack', wiring: 'bmPaneWiring', ports: 'bmPanePorts', find: 'bmPaneFind' };
  function tab(name) {
    if (!Object.prototype.hasOwnProperty.call(PANES, name)) return;
    $('bmTabs').querySelectorAll('button').forEach(function (b) { b.setAttribute('aria-selected', String(b.dataset.bmtab === name)); });
    Object.keys(PANES).forEach(function (k) { $(PANES[k]).classList.toggle('on', k === name); });
    if (name === 'wiring') cables(views());
  }
  $('bmTabs').addEventListener('click', function (e) { const b = e.target.closest('button[data-bmtab]'); if (b) tab(b.dataset.bmtab); });
  $('bmFace').addEventListener('click', function (e) {
    const b = e.target.closest('button[data-face]');
    if (!b || b.dataset.face === face) return;
    $('bmFace').querySelectorAll('button').forEach(function (x) { x.setAttribute('aria-pressed', String(x === b)); });
    const flip = $('bmFlip');
    flip.classList.add('turning');
    setTimeout(function () { face = b.dataset.face; sel = null; all(); flip.classList.remove('turning'); }, 350);
  });
  $('bmAddCable').onclick = function () {
    if (!can('blackmagic.manage')) { showError('Adding a cable needs permission to manage Blackmagic devices.'); return; }
    picking = picking ? null : [];
    cableNote(picking ? 'Click the first end of the cable on a back panel.' : '');
    drawWiring(views());
  };
  $('bmAddCable').hidden = !can('blackmagic.manage');
  $('bmSaveNotes').onclick = async function () {
    showError('');
    let res = null;
    // A note stays marked as unsaved until its own save has worked.
    try {
      for (const k of Object.keys(dirty)) {
        const n = dirty[k];
        res = await send('POST', '/api/admin/blackmagic/notes', { device: n[0], port: n[1], text: n[2].trim() });
        if (dirty[k] === n) delete dirty[k];
      }
    }
    catch (e) { showError(e.message); }
    if (res) draw(res);
  };
  $('bmSaveNotes').hidden = !can('blackmagic.manage');
  $('bmPortDev').onchange = function () { drawPorts(views()); };
  $('bmPortUsed').onchange = function () { drawPorts(views()); };
  window.addEventListener('resize', function () { cables(views()); });

  function all() {
    const vs = views();
    if (!device(cur)) {
      const sw = state.devices.find(function (d) { return d.kind === 'atem' && d.connected; });
      cur = sw ? sw.id : state.devices.length ? state.devices[0].id : null;
    }
    D.hideTip();
    drawRack(vs);
    drawDrawer(vs);
    drawWiring(vs);
    drawPorts(vs);
    drawOrder(vs);
  }
  function draw(next) {
    state = next;
    Object.assign(D.NAMES, next.drawings || {});
    last = JSON.stringify(next);
    const on = state.devices.filter(function (d) { return d.enabled && d.host; });
    const text = !on.length ? 'not set up' : state.connected + ' of ' + on.length + ' connected';
    $('bmSum').textContent = '';
    $('bmSum').append(relayUI.pill(text, !on.length ? 'idle' : state.connected === on.length ? 'on' : 'warn'));
    $('bmWarn').textContent = (state.warnings || []).join(' ');
    $('bmWarn').hidden = !(state.warnings || []).length;
    $('bmAddBtns').hidden = !can('blackmagic.manage');
    all();
  }
  function busy() {
    // Never redraw under the operator's hands: a field being typed in, a picked input, or a cable half added.
    const a = document.activeElement;
    return !!picking || Object.keys(dirty).length > 0 || !!(editing && editing.open) || !!(a && $('page-blackmagic').contains(a) && (a.tagName === 'INPUT' || a.tagName === 'SELECT' || a.tagName === 'TEXTAREA'));
  }
  async function refresh() {
    try {
      const next = await send('GET', '/api/admin/blackmagic');
      if (JSON.stringify(next) !== last && !busy()) draw(next);
    } catch (e) { /* the page keeps what it shows */ }
  }
  refresh();
  setInterval(function () { if (!document.hidden && !document.getElementById('page-blackmagic').hidden) refresh(); }, 2000);
})();
