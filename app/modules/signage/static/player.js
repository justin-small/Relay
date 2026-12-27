/* The signage player (#205). Plain JavaScript, no build step, for smart-TV browsers.

   Used two ways:
   - the full-screen page /signage/<slug> on the signage port, which follows the screen's event stream;
   - the admin page's preview, which hands it the state itself and passes `preview: true`.

   It shows one item while the next one loads in a hidden layer, so a change is a cut or a fade with no blank
   frame. Images it has shown are kept decoded in memory and media URLs are cached by the browser for good, so when
   Relay restarts the screen keeps looping what it already has until the stream comes back. Items outside their
   dates are skipped here too, by Relay's clock, in case Relay is down at midnight.

   Takeovers (#207) sit over the playlist: an alert banner, a file pushed to the screen, or a framed Relay view
   (live captions, the service rundown). The playlist stops where it is while a push or view is up and carries on
   from that item when it ends. */
(function (global) {
  'use strict';

  var FADE_MS = 800;
  var RETRY_MS = 5000;
  var REPORT_MS = 30000;
  var PROBE_MS = 5000;
  var SILENT_MS = 20000;
  var STALL_STEP_MS = 5000;
  var STALL_STEPS = 3;          // a video that has not moved for this many steps is broken
  var RETRY_MAX_MS = 60000;
  var FRAME_RETRY_MS = 600000;  // a page whose frame failed is left out this long
  var SKIPPED_MAX = 8;
  var ENDED_MAX = 50;
  var QUIET_MS = 45000;         // Relay says something on a screen's stream at least every 15 seconds
  var FILL = 'position:absolute;top:0;right:0;bottom:0;left:0;width:100%;height:100%;border:0;background:#000';

  function SignagePlayer(root, opts) {
    this.root = root;
    this.opts = opts || {};
    this.items = [];
    this.today = '';
    this.offset = 0;            // Relay's clock minus this device's
    this.sound = false;
    this.index = -1;
    this.current = null;        // {item, el} on screen
    this.showing = null;        // the item on screen or loading to replace it
    this.timer = null;
    this.failures = 0;
    this.images = {};           // url -> decoded <img>, kept so they show without the network
    this.skipped = [];          // ids of the items that would not load on their last turn, for the Signage page
    this.frameWait = {};        // item id -> when a page whose frame failed is tried again
    this.turn = 0;              // degrees the screen is turned
    this.wasOnly = false;       // the item on screen was scheduled as the only one
    this.stage = document.createElement('div');
    // The alert banner and the countdown take their ink and type from here; the page behind is already black.
    this.stage.style.cssText = 'position:absolute;overflow:hidden;color:#fff;font-family:system-ui,sans-serif';
    this.root.appendChild(this.stage);
    this.layers = [this._layer(), this._layer()];
    this.front = 0;
    this.stopped = false;
    this.tk = null;             // the takeover on screen: {id, kind, el, timer}
    this.endedIds = [];         // takeovers this player finished, so a state still naming one is ignored
    this.failed = null;         // the pushed file that would not load, waiting to be tried again: {t, wait, timer}
    this.over = document.createElement('div');
    this.over.style.cssText = 'position:absolute;top:0;right:0;bottom:0;left:0;z-index:10;background:#000;display:none;overflow:hidden';
    this.stage.appendChild(this.over);
    this.bar = document.createElement('div');
    this.bar.setAttribute('role', 'alert');
    this.bar.style.cssText = 'position:absolute;left:0;right:0;bottom:0;z-index:20;display:none;' +
      'background:#c62828;font-weight:700;line-height:1.15;text-align:center;' +
      'box-shadow:0 -4px 20px rgba(0,0,0,.6)';
    this.stage.appendChild(this.bar);
    var self = this;
    this._onResize = function () { self._layout(); };
    window.addEventListener('resize', this._onResize);
    this._layout();
  }

  /* Everything is drawn on `stage`, which is turned for a TV mounted on its side (#817): at 90 or 270 degrees it is
     as wide as the picture is tall. The admin preview shows the screen's shape instead and never turns. */
  SignagePlayer.prototype._layout = function () {
    var w = this.root.clientWidth, h = this.root.clientHeight;
    var turn = this.turn || 0, side = turn === 90 || turn === 270;
    var sw = side ? h : w, sh = side ? w : h;
    var s = this.stage.style;
    s.left = ((w - sw) / 2) + 'px';
    s.top = ((h - sh) / 2) + 'px';
    s.width = sw + 'px';
    s.height = sh + 'px';
    s.webkitTransform = s.transform = turn ? 'rotate(' + turn + 'deg)' : 'none';
    this.bar.style.fontSize = (sh * (side ? 0.04 : 0.06)) + 'px';
    this.bar.style.padding = (sh * 0.022) + 'px ' + (sw * 0.03) + 'px';
  };

  SignagePlayer.prototype._layer = function () {
    var d = document.createElement('div');
    d.className = 'sg-layer';
    d.style.cssText = 'position:absolute;top:0;right:0;bottom:0;left:0;opacity:0;background:#000;overflow:hidden';
    this.stage.appendChild(d);
    return d;
  };

  SignagePlayer.prototype.url = function (u) {
    return this.opts.mapUrl ? this.opts.mapUrl(u) : u;
  };

  /* A new state from Relay: {screen, playlist, items, today, server_time}. */
  SignagePlayer.prototype.load = function (state) {
    if (!state || state.gone) { this.items = []; this._blank(); return; }
    if (state.board && !this.opts.preview) {
      // The screen is set to show a board now (#527): carry on at the board, which comes back here when it should.
      location.replace(location.protocol + '//' + location.hostname + ':' + state.board.port + state.board.path);
      return;
    }
    if (typeof state.server_time === 'number') this.offset = state.server_time - Date.now();
    var turn = this.opts.preview ? 0 : ((state.screen && state.screen.rotation) || 0);
    if (turn !== this.turn) { this.turn = turn; this._layout(); }
    this._banner(state.banner);
    this._takeover(state.takeover);
    this.today = state.today || '';
    this.utcOffset = state.utc_offset_min;
    this.sound = !!(state.screen && state.screen.sound) && !this.opts.preview;
    // The item on screen, or the one loading to take its place: a new state that still has it carries on.
    var keepId = this.showing && this.showing.id;
    this.items = (state.items || []).slice();
    var ids = this.items.map(function (it) { return it.id; });
    this.skipped = this.skipped.filter(function (id) { return ids.indexOf(id) !== -1; });
    // Drop decoded images nothing plays any more.
    var wanted = {};
    for (var i = 0; i < this.items.length; i++) if (this.items[i].url) wanted[this.url(this.items[i].url)] = true;
    for (var k in this.images) if (!wanted[k]) delete this.images[k];
    var stillThere = false;
    for (var j = 0; j < this.items.length; j++) {
      if (this.items[j].id !== keepId) continue;
      this.index = j;
      stillThere = true;
      // A countdown on screen takes its new time and words where it stands.
      if (this.showing.type === 'countdown') {
        for (var f in this.items[j]) this.showing[f] = this.items[j][f];
        this.items[j] = this.showing;
      }
      break;
    }
    if (!this.showing || !stillThere) { this.next(); return; }
    // The only item has no timer, so one joining it (or the last other one leaving) sets the clock again.
    if (this.current && this.current.item.id === keepId && (this._playable().length === 1) !== this.wasOnly) {
      this._schedule(this.current.item, this.current.el);
    }
  };

  /* Milliseconds until a countdown's time, by Relay's clock. */
  SignagePlayer.prototype._left = function (item) {
    return item.target_ms - (Date.now() + this.offset);
  };

  /* Today in Relay's zone, never this device's. Relay's own date covers the time until a day turns while it is down. */
  SignagePlayer.prototype._day = function () {
    if (typeof this.utcOffset !== 'number' && this.today) return this.today;
    var at = Date.now() + this.offset + (this.utcOffset || 0) * 60000;
    var there = new Date(at).toISOString().slice(0, 10);
    return there > this.today ? there : this.today;
  };

  SignagePlayer.prototype._playable = function () {
    var day = this._day(), out = [];
    for (var i = 0; i < this.items.length; i++) {
      var it = this.items[i];
      // A countdown with nothing to say at zero is over when it gets there.
      if (it.type === 'countdown' && !it.zero_text && this._left(it) <= 0) continue;
      if ((!it.start_date || it.start_date <= day) && (!it.end_date || day <= it.end_date)) out.push(i);
    }
    return out;
  };

  SignagePlayer.prototype._blank = function () {
    clearTimeout(this.timer);
    this._unwatch();
    for (var i = 0; i < this.layers.length; i++) { this.layers[i].style.opacity = '0'; this._clear(this.layers[i]); }
    this.current = null;
    this.showing = null;
    this.index = -1;
    this._report(null);
  };

  SignagePlayer.prototype._clear = function (layer) {
    var v = layer.querySelector('video');
    if (v) { try { v.pause(); v.removeAttribute('src'); v.load(); } catch (e) { /* gone */ } }
    if (layer.firstChild && layer.firstChild.sgStop) layer.firstChild.sgStop();
    layer.innerHTML = '';
  };

  /* "Service starts in 04:59", counted here by Relay's clock so a wrong TV clock does not shift it (#820). */
  SignagePlayer.prototype._countdown = function (item) {
    var self = this;
    var box = document.createElement('div');
    box.style.cssText = 'position:absolute;top:0;right:0;bottom:0;left:0;display:flex;flex-direction:column;align-items:center;' +
      'justify-content:center;text-align:center;overflow:hidden';
    var head = document.createElement('div'), clock = document.createElement('div');
    clock.style.cssText = 'font-weight:700;font-variant-numeric:tabular-nums;line-height:1.1';
    box.appendChild(head);
    box.appendChild(clock);
    function two(n) { return (n < 10 ? '0' : '') + n; }
    function draw() {
      var ms = self._left(item), w = self.stage.clientWidth, h = self.stage.clientHeight;
      var s = Math.max(0, Math.ceil(ms / 1000));
      var days = Math.floor(s / 86400), hours = Math.floor(s / 3600) % 24;
      var text = (days ? days + (days === 1 ? ' day ' : ' days ') : '') + (days || hours ? hours + ':' : '') +
        two(Math.floor(s / 60) % 60) + ':' + two(s % 60);
      var over = ms <= 0;
      head.textContent = over ? '' : (item.heading || '');
      clock.textContent = over ? (item.zero_text || '00:00') : text;
      head.style.fontSize = Math.min(w * 0.06, h * 0.09) + 'px';
      clock.style.fontSize = (over && item.zero_text ? Math.min(w * 0.08, h * 0.12) : Math.min(w * (days ? 0.09 : 0.18), h * 0.3)) + 'px';
      head.style.padding = clock.style.padding = '0 ' + (w * 0.04) + 'px';
      if (over && !item.zero_text && self.current && self.current.el === box && !self.tk) self.next();
    }
    var tick = setInterval(draw, 250);
    box.sgStop = function () { clearInterval(tick); };
    draw();
    return box;
  };

  SignagePlayer.prototype.next = function () {
    if (this.stopped) return;
    clearTimeout(this.timer);
    this._unwatch();
    var order = this._playable();
    if (!order.length) { this._blank(); return; }
    var pos = 0;
    for (var i = 0; i < order.length; i++) { if (order[i] > this.index) { pos = i; break; } }
    if (order.length && order[order.length - 1] <= this.index) pos = 0;
    this.index = order[pos];
    this._show(this.items[this.index]);
  };

  SignagePlayer.prototype._element = function (item, done, host) {
    var self = this, src = this.url(item.url), fit = item.fit === 'fill' ? 'cover' : 'contain';
    var css = FILL + ';object-fit:' + fit;
    if (item.type === 'image') {
      var cached = this.images[src];
      var img = document.createElement('img');
      img.alt = '';
      img.style.cssText = css;
      if (cached && cached.complete && cached.naturalWidth) { img.src = cached.src; done(img); return; }
      img.onload = function () {
        var keep = new Image(); keep.src = src; self.images[src] = keep;
        done(img);
      };
      img.onerror = function () { done(null); };
      img.src = src;
    } else if (item.type === 'video') {
      var v = document.createElement('video');
      v.style.cssText = css;
      v.muted = !this.sound;
      v.playsInline = true;
      v.setAttribute('playsinline', '');
      v.preload = 'auto';
      var settled = false;
      v.oncanplay = function () { if (!settled) { settled = true; done(v); } };
      v.onerror = function () {
        if (!settled) { settled = true; done(null); } else if (v.sgBroke) v.sgBroke();
      };
      v.src = src;
      v.load();
    } else if (item.type === 'page') {
      // The site does not let itself be shown: its frame would be blank, or hold the device's own error page.
      if (item.refused || this.frameWait[item.id] > Date.now()) { done(null); return; }
      var go = function () {
        var f = document.createElement('iframe');
        f.style.cssText = css;
        f.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-presentation');
        f.setAttribute('allow', 'autoplay; encrypted-media; fullscreen');
        f.setAttribute('referrerpolicy', 'strict-origin-when-cross-origin');
        // A site that sets no background expects a browser's white; on the player's black its text would not show.
        f.onload = function () { if (!item.port) f.style.background = '#fff'; done(f); };
        // `port`: a page Relay serves on another of its own ports, on the host this screen was opened from.
        f.src = item.port ? location.protocol + '//' + location.hostname + ':' + item.port + item.url : self.url(self.sound && item.url_sound ? item.url_sound : item.url);
        f.sgFailed = function () { done(null); };
        if (host) host.appendChild(f);   // a frame only loads once it is in the page; the hidden layer lets it
        setTimeout(function () { done(f); }, 8000);   // a page that never says it loaded still gets shown
      };
      // A page from the internet is skipped while the screen cannot reach it, and tried again on its next turn.
      if (item.probe) this._reachable(item.probe, function (ok) { if (ok) go(); else done(null); });
      else go();
    } else if (item.type === 'countdown') {
      done(this._countdown(item));
    } else {
      done(null);
    }
  };

  /* The signage app says that `url` failed, which a page cannot tell by itself, or without one that some frame was refused: the
     item's own, unless that has frames inside it. It may be on screen already. */
  SignagePlayer.prototype.frameFailed = function (url) {
    var item = this.showing;
    if (!item || item.type !== 'page') return;
    var up = !!this.current && this.current.item === item;
    var el = up ? this.current.el : this.layers[1 - this.front].firstChild;
    if (!el || !el.sgFailed) return;
    if (url ? el.src.split('#')[0] !== url.split('#')[0] : !el.contentWindow || el.contentWindow.length) return;
    this.frameWait[item.id] = Date.now() + FRAME_RETRY_MS;
    if (!up) { el.sgFailed(); return; }
    this._skip(item);
    if (this.tk) return;
    if (this._playable().length === 1) this._blank();   // nothing else would cover the error page
    this.next();
  };

  /* An item would not load: Relay is told which now, and with each report until it plays. */
  SignagePlayer.prototype._skip = function (item) {
    if (this.skipped.indexOf(item.id) !== -1) return;
    this.skipped.push(item.id);
    this._report(this._lastReport || null);
  };

  /* Can this device reach `url`? A no-cors request settles on any answer and fails only with no connection. */
  SignagePlayer.prototype._reachable = function (url, cb) {
    if (navigator.onLine === false) { cb(false); return; }
    if (typeof fetch !== 'function') { cb(true); return; }
    var settled = false, ctl = typeof AbortController === 'function' ? new AbortController() : null;
    function end(ok) { if (!settled) { settled = true; cb(ok); } }
    setTimeout(function () { if (ctl) ctl.abort(); end(false); }, PROBE_MS);
    fetch(url, { mode: 'no-cors', cache: 'no-store', signal: ctl ? ctl.signal : undefined })
      .then(function () { end(true); }, function () { end(false); });
  };

  /* A frame that can say when it is finished (a YouTube video): `post_message` asks it to report, and a message
     from it matching one `end_when` entry ends the item. No message at all for a while counts as a failure. */
  SignagePlayer.prototype._watchEnd = function (item, el, only) {
    var self = this, origin;
    try { origin = new URL(el.src).origin; } catch (e) { return; }
    var heard = false;
    function get(o, path) {
      var parts = path.split('.');
      for (var i = 0; i < parts.length; i++) { if (o === null || typeof o !== 'object') return undefined; o = o[parts[i]]; }
      return o;
    }
    function matches(m) {
      for (var i = 0; i < item.end_when.length; i++) {
        var cond = item.end_when[i], all = true;
        for (var k in cond) if (get(m, k) !== cond[k]) { all = false; break; }
        if (all) return true;
      }
      return false;
    }
    function onMsg(ev) {
      if (ev.origin !== origin || ev.source !== el.contentWindow) return;
      var m = ev.data;
      if (typeof m === 'string') { try { m = JSON.parse(m); } catch (e) { return; } }
      if (!m || typeof m !== 'object') return;
      heard = true;
      if (!matches(m) || self.tk) return;
      if (only) { try { el.src = el.src; } catch (e) { /* gone */ } self._unwatch(); self._watchEnd(item, el, only); }
      else self.next();
    }
    function tell() {
      if (!item.post_message) return;
      try { el.contentWindow.postMessage(JSON.stringify(item.post_message), origin); } catch (e) { /* not ready */ }
    }
    window.addEventListener('message', onMsg);
    tell();
    var poke = setInterval(function () { if (!heard) tell(); }, 1000);
    var quiet = setTimeout(function () { if (!heard && !self.tk) { self._skip(item); self.next(); } }, SILENT_MS);
    this._endWatch = function () { window.removeEventListener('message', onMsg); clearInterval(poke); clearTimeout(quiet); };
  };

  SignagePlayer.prototype._unwatch = function () {
    if (this._endWatch) { this._endWatch(); this._endWatch = null; }
  };

  SignagePlayer.prototype._show = function (item) {
    var self = this, token = {};
    this._pending = token;
    this.showing = item;
    var back = this.layers[1 - this.front];
    this._clear(back);
    var shown = false;
    this._element(item, function (el) {
      if (shown || self._pending !== token || self.stopped) return;
      shown = true;
      if (!el) {
        self.failures += 1;
        self._skip(item);
        // Every item failing (Relay down and nothing cached): wait before trying again, never spin.
        var wait = self.failures >= Math.max(1, self._playable().length) ? RETRY_MS : 500;
        self.timer = setTimeout(function () { self.next(); }, wait);
        return;
      }
      self.failures = 0;
      if (el.parentNode !== back) back.appendChild(el);   // moving a loaded frame would reload it
      var fade = item.transition === 'fade' && self.current;
      back.style.transition = fade ? 'opacity ' + FADE_MS + 'ms ease' : 'none';
      var old = self.layers[self.front];
      back.style.zIndex = '2';
      old.style.zIndex = '1';
      // Force the start state before the transition begins.
      void back.offsetWidth;
      back.style.opacity = '1';
      setTimeout(function () { if (self.layers[self.front] !== old) { old.style.opacity = '0'; self._clear(old); } },
        fade ? FADE_MS + 50 : 0);
      self.front = 1 - self.front;
      self.current = { item: item, el: el };
      self.skipped = self.skipped.filter(function (id) { return id !== item.id; });
      self._report(item);
      self._schedule(item, el);
    }, back);
  };

  SignagePlayer.prototype._schedule = function (item, el) {
    var self = this;
    clearTimeout(this.timer);
    this._unwatch();
    if (this.tk) return;        // a takeover is up: the playlist waits, and carries on when it ends
    var only = this._playable().length === 1;
    this.wasOnly = only;
    if (item.type === 'video') {
      el.loop = only && !(item.duration_s > 0);
      el.onended = function () { if (!only) self.next(); else { el.currentTime = 0; el.play(); } };
      var p = el.play();
      if (p && p.catch) {
        p.catch(function () { el.muted = true; el.play().catch(function () { self.timer = setTimeout(function () { self.next(); }, 1000); }); });
      }
      if (item.duration_s > 0) this.timer = setTimeout(function () { self.next(); }, item.duration_s * 1000);
      this._watchVideo(el);
      return;
    }
    if (item.type === 'page' && item.end_when && !(item.duration_s > 0)) { this._watchEnd(item, el, only); return; }
    if (only) return;   // one picture: just leave it up
    var secs = item.duration_s > 0 ? item.duration_s : 10;
    this.timer = setTimeout(function () { self.next(); }, secs * 1000);
  };

  /* Move on from a video that fails or stops moving part way: its last frame would otherwise stay up. */
  SignagePlayer.prototype._watchVideo = function (el) {
    var self = this, at = el.currentTime, still = 0;
    function broken() {
      if (!self.current || self.current.el !== el || self.tk) return;
      self._skip(self.current.item);
      self._unwatch();
      clearTimeout(self.timer);
      self.timer = setTimeout(function () { self.next(); }, 1000);
    }
    var tick = setInterval(function () {
      if (el.ended || el.currentTime !== at) { at = el.currentTime; still = 0; return; }
      still += 1;
      if (still >= STALL_STEPS) broken();
    }, STALL_STEP_MS);
    el.sgBroke = broken;
    this._endWatch = function () { clearInterval(tick); el.sgBroke = null; };
    if (el.error) broken();      // it broke while a takeover had the screen
  };

  /* ---------------------------------------------------------------- takeovers (#207) */
  SignagePlayer.prototype._banner = function (b) {
    if (!b || !b.text) { this.bar.style.display = 'none'; this.bar.textContent = ''; return; }
    this.bar.textContent = b.text + (b.count > 1 ? '  (+' + (b.count - 1) + ' more)' : '');
    this.bar.style.display = 'block';
  };

  SignagePlayer.prototype._takeover = function (t) {
    if (this.failed && (!t || t.id !== this.failed.t.id)) this._forgetFailed();
    if (!t) { this._endTakeover(false); return; }
    if (this.tk && this.tk.id === t.id) return;      // the one already up
    if (this.failed) return;                         // this one, waiting to be tried again
    if (this.endedIds.indexOf(t.id) !== -1) return;  // already played and finished on this screen
    this._endTakeover(false);
    this._startTakeover(t);
  };

  SignagePlayer.prototype._forgetFailed = function () {
    if (!this.failed) return;
    clearTimeout(this.failed.timer);
    this.failed = null;
    this._report(this._lastReport || null);
  };

  /* A pushed file would not load: the playlist carries on, Relay is told, and it is tried again, less often each time. */
  SignagePlayer.prototype._takeoverFailed = function (t) {
    var self = this, wait = this.failed ? Math.min(this.failed.wait * 2, RETRY_MAX_MS) : RETRY_MS;
    var failed = this.failed = { t: t, wait: wait, timer: null };
    this._endTakeover(false);
    this._report(this._lastReport || null);
    failed.timer = setTimeout(function () {
      if (self.failed !== failed || self.stopped) return;
      if (t.until && self._relayMs(t.until) <= 0) { self._forgetFailed(); return; }
      self._startTakeover(t);
    }, wait);
  };

  SignagePlayer.prototype._relayMs = function (iso) {
    return iso ? Date.parse(iso) - (Date.now() + this.offset) : 0;
  };

  SignagePlayer.prototype._startTakeover = function (t) {
    var self = this, tk = { id: t.id, kind: t.kind, el: null, timer: null, t: t };
    this.tk = tk;
    clearTimeout(this.timer);
    this._unwatch();
    if (this.current && this.current.item.type === 'video') { try { this.current.el.pause(); } catch (e) { /* gone */ } }
    function finish(playedToEnd) { if (self.tk === tk) self._endTakeover(true, playedToEnd); }
    function untilEnd() {
      var ms = self._relayMs(t.until);
      if (t.until && ms <= 0) { finish(false); return; }
      if (t.until) tk.timer = setTimeout(function () { finish(false); }, ms);
    }
    if (t.kind === 'live') {
      var f = document.createElement('iframe');
      f.style.cssText = FILL;
      f.setAttribute('sandbox', 'allow-scripts allow-same-origin');
      f.src = location.protocol + '//' + location.hostname + ':' + t.port + t.path;
      tk.el = f;
      this.over.appendChild(f);
      this.over.style.display = 'block';
      return;
    }
    var item = t.item;
    this._element(item, function (el) {
      if (self.tk !== tk) return;
      if (!el) { self._takeoverFailed(t); return; }
      self._forgetFailed();
      tk.el = el;
      self.over.appendChild(el);
      self.over.style.display = 'block';
      if (item.type === 'video') {
        var once = t.mode === 'once';
        el.loop = !once;
        el.sgBroke = function () { if (self.tk === tk) self._takeoverFailed(t); };
        el.onended = function () { if (once) finish(true); };
        var p = el.play();
        if (p && p.catch) p.catch(function () { el.muted = true; el.play().catch(function () { /* blocked */ }); });
        if (!once) untilEnd();
      } else if (t.mode === 'once') {
        tk.timer = setTimeout(function () { finish(true); }, (t.seconds || 10) * 1000);
      } else {
        untilEnd();
      }
    });
  };

  SignagePlayer.prototype._endTakeover = function (remember, playedToEnd) {
    var tk = this.tk;
    if (!tk) return;
    this.tk = null;
    clearTimeout(tk.timer);
    if (remember) { this.endedIds.push(tk.id); if (this.endedIds.length > ENDED_MAX) this.endedIds.shift(); }
    var v = this.over.querySelector('video');
    if (v) { v.sgBroke = null; try { v.pause(); v.removeAttribute('src'); v.load(); } catch (e) { /* gone */ } }
    this.over.innerHTML = '';
    this.over.style.display = 'none';
    if (playedToEnd && tk.t && tk.t.mode === 'once' && this.opts.doneUrl) {
      try {
        fetch(this.opts.doneUrl, { method: 'POST', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ id: tk.id }), keepalive: true }).catch(function () { /* the next state says it */ });
      } catch (e) { /* old browser */ }
    }
    // The playlist picks up where it was.
    if (this.current) this._schedule(this.current.item, this.current.el);
    else this.next();
  };

  SignagePlayer.prototype._report = function (item) {
    if (!this.opts.nowUrl) return;
    var self = this;
    this._lastReport = item;
    var label = item ? (item.label || '') : '';
    // With no item id, the Signage page shows these words rather than the item's own name.
    if (this.failed) label = 'Could not load the pushed file ' + (this.failed.t.label || '') + (label ? '; showing ' + label : '');
    var said = { item: item && !this.failed ? item.id : null, label: label };
    if (this.skipped.length) said.skipped = this.skipped.slice(0, SKIPPED_MAX);
    var body = JSON.stringify(said);
    // A screen that has stopped hearing from Relay is not online, so it does not say it is.
    if (!this.deaf) {
      try {
        fetch(this.opts.nowUrl, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: body,
          keepalive: true }).catch(function () { /* Relay is down; the next report says it */ });
      } catch (e) { /* old browser */ }
    }
    clearInterval(this._reportTimer);
    this._reportTimer = setInterval(function () { self._report(self._lastReport); }, REPORT_MS);
  };

  SignagePlayer.prototype.stop = function () {
    this.stopped = true;
    clearTimeout(this.timer);
    this._unwatch();
    if (this.tk) clearTimeout(this.tk.timer);
    if (this.failed) clearTimeout(this.failed.timer);
    clearInterval(this._reportTimer);
    window.removeEventListener('resize', this._onResize);
    if (this.source) this.source.close();
    clearTimeout(this._reopen);
    clearTimeout(this._silence);
    for (var i = 0; i < this.layers.length; i++) this._clear(this.layers[i]);
    this.root.innerHTML = '';
    this.tk = null;
  };

  /* Follow a screen: the state now, then every change Relay pushes. EventSource retries a dropped connection by itself,
     but closes for good when the answer is not a 200 (Relay still starting, Signage off), so that one is opened again.
     A connection can also go quiet without ever failing (a Wi-Fi roam, a sleeping TV), so one that has said nothing for
     QUIET_MS is opened again too, and until it is heard the screen stops reporting itself. */
  SignagePlayer.prototype.follow = function (stateUrl, eventsUrl) {
    var self = this, open = function () {};
    global.signageFrameFailed = function (url) { self.frameFailed(url); };
    function listen() {
      clearTimeout(self._silence);
      self._silence = setTimeout(function () { self.deaf = true; open(); listen(); }, QUIET_MS);
    }
    function hear() {
      var was = self.deaf;
      self.deaf = false;
      listen();
      if (was && self._reportTimer) self._report(self._lastReport);
    }
    fetch(stateUrl, { cache: 'no-store' }).then(function (r) { return r.ok ? r.json() : null; })
      .then(function (s) { if (s) self.load(s); }).catch(function () { /* the stream will bring it */ });
    if (typeof EventSource === 'function') {
      open = function () {
        clearTimeout(self._reopen);
        if (self.source) self.source.close();
        self.source = new EventSource(eventsUrl);
        self.source.addEventListener('ping', hear);
        self.source.onmessage = function (ev) {
          hear();
          try { self.load(JSON.parse(ev.data)); } catch (e) { /* a bad message changes nothing */ }
        };
        self.source.onerror = function () {
          if (self.source.readyState !== 2) return;   // 2 is CLOSED
          clearTimeout(self._reopen);
          self._reopen = setTimeout(open, 5000);
        };
      };
      open();
    } else {
      setInterval(function () {
        fetch(stateUrl, { cache: 'no-store' }).then(function (r) { return r.ok ? r.json() : null; })
          .then(function (s) { if (s) { hear(); self.load(s); } }).catch(function () {});
      }, 10000);
    }
    listen();
  };

  global.SignagePlayer = SignagePlayer;
})(window);
