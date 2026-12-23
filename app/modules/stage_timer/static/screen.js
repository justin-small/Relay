/* The confidence screen: the stage clock and the message, full screen. */
(function () {
  const C = window.relayStageClock;
  const $ = function (id) { return document.getElementById(id); };
  let view = null;
  let skew = 0; // Relay's clock minus this screen's, seconds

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
  }

  function connect() {
    const es = new EventSource('/stream?stream=stage');
    es.onmessage = function (ev) {
      let next;
      try { next = JSON.parse(ev.data); } catch (e) { return; }
      if (next.type !== 'stage') return;
      view = next;
      skew = next.server_time - Date.now() / 1000;
      $('link').hidden = true;
      draw();
    };
    es.onerror = function () {
      $('link').hidden = false;
      $('link').textContent = 'Not hearing from Relay';
      // A dropped connection is retried by the browser; a refused one (module off, too many screens) is closed for good.
      if (es.readyState === EventSource.CLOSED) setTimeout(connect, 3000);
    };
  }
  connect();
  setInterval(draw, 200);
})();
