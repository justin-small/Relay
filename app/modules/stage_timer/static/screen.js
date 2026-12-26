/* The confidence screen: the stage clock and the message, full screen. */
(function () {
  const C = window.relayStageClock;
  const $ = function (id) { return document.getElementById(id); };
  let view = null;
  let skew = 0; // Relay's clock minus this screen's, seconds
  let cleared = false; // Relay restarted, which clears the clock, and nobody has set one since

  /* Size the clock to its digits, then shrink the words until the name, the clock and the message are all on the screen. */
  let fitted = '';
  function fit() {
    const main = document.querySelector('main');
    const clock = $('clock').textContent;
    const wide = clock.length - (clock.split(':').length - 1) / 2;
    const key = [wide, $('label').textContent, $('message').textContent, $('link').textContent, innerWidth, innerHeight].join('|');
    if (key === fitted) return;
    fitted = key;
    main.style.setProperty('--wide', wide);
    for (let size = 1; size > 0.2; size -= 0.05) {
      main.style.setProperty('--fit', size);
      if (main.scrollHeight <= main.clientHeight) break;
    }
  }

  function draw() {
    if (!view) return;
    const nowS = Date.now() / 1000 + skew;
    const seconds = C.left(view, nowS);
    $('label').textContent = view.label;
    $('clock').textContent = C.words(seconds);
    $('clock').dataset.tone = C.tone(view, seconds);
    const m = view.message;
    const shown = !!m && (m.until === null || m.until > nowS);
    $('message').hidden = !shown;
    $('message').textContent = shown ? m.text : '';
    fit();
  }

  /* What the link says ('' | 'lost' | 'cleared'), in words the stage can read. While it is lost the clock is still counted
     here from the last that Relay said. */
  function tell(state) {
    const main = document.querySelector('main');
    if (state) main.dataset.link = state;
    else delete main.dataset.link;
    $('link').textContent = state === 'lost' ? 'Not hearing from Relay.' + (view ? ' This may be out of date.' : '')
      : state ? 'Relay restarted and cleared the clock.' : '';
    $('link').hidden = !state;
    draw();
  }

  function blank(v) { return !v.running && v.kind !== 'up' && !v.held && !v.total && !v.label; }

  function show(next) {
    const restarted = !!view && view.run !== next.run && !(blank(view) && !view.message);
    cleared = blank(next) && (cleared || restarted);
    view = next;
    skew = next.server_time - Date.now() / 1000;
    tell(cleared ? 'cleared' : '');
  }

  /* Relay says something at least every 10 seconds. A link can die without the browser noticing (a cable pulled, a Wi-Fi
     roam), so one that says nothing for this long is lost, and is opened again in place of the old one. */
  const QUIET_MS = 25000;
  let source = null, silence = 0;
  function listen() {
    clearTimeout(silence);
    silence = setTimeout(function () { tell('lost'); follow(); }, QUIET_MS);
  }

  function follow() {
    if (source) source.close();
    listen();
    // A refusal (module off, too many screens) is asked again.
    source = relayUI.stream('/stream?stream=stage&ping=1', {
      wait: 3000, max: 3000,
      message: function (ev) {
        let next;
        try { next = JSON.parse(ev.data); } catch (e) { return; }
        listen();
        if (next.type === 'stage') show(next);
      },
      error: function () { tell('lost'); },
    });
  }
  follow();
  setInterval(draw, 200);
})();
