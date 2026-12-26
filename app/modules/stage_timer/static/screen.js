/* The confidence screen: the stage clock and the message, full screen. */
(function () {
  const C = window.relayStageClock;
  const $ = function (id) { return document.getElementById(id); };
  let view = null;
  let skew = 0; // Relay's clock minus this screen's, seconds

  /* Size the clock to its digits, then shrink the words until the name, the clock and the message are all on the screen. */
  let fitted = '';
  function fit() {
    const main = document.querySelector('main');
    const clock = $('clock').textContent;
    const wide = clock.length - (clock.split(':').length - 1) / 2;
    const key = [wide, $('label').textContent, $('message').textContent, $('link').hidden, innerWidth, innerHeight].join('|');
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

  // A refusal (module off, too many screens) is asked again.
  relayUI.stream('/stream?stream=stage', {
    wait: 3000, max: 3000,
    message: function (ev) {
      let next;
      try { next = JSON.parse(ev.data); } catch (e) { return; }
      if (next.type !== 'stage') return;
      view = next;
      skew = next.server_time - Date.now() / 1000;
      $('link').hidden = true;
      draw();
    },
    error: function () {
      $('link').hidden = false;
      $('link').textContent = 'Not hearing from Relay';
    },
  });
  setInterval(draw, 200);
})();
