/* /screen?lighting=<page> (#379): tap a button, the cue fires once. The screen is told only a short code. Drawn by
   core's shared layout renderer (#421), the same drawing as the editor on the Lighting page. */
(function () {
  const data = JSON.parse(document.getElementById('ltData').textContent);
  const page = data.page;
  const q = '?key=' + encodeURIComponent(data.key);
  const toast = document.getElementById('ltToast');
  const SAYS = { unreachable: 'The lighting program did not answer.', refused: 'That button does not work.',
                 slow: 'Too many taps. Wait a moment.' };
  const TOAST = { plain: true, ms: 4000 };
  const turns = {};
  const items = page.cues.map(function (c) {
    return { id: c.id, kind: 'button', title: c.name, x: c.x, y: c.y, w: c.w, h: c.h, style: c.style, hold: c.hold };
  });
  const buttons = window.RelayLayout.draw(document.getElementById('ltScreen'), { cols: page.cols, rows: page.rows, items: items },
    function (it, w, ev) {
      if (!ev) { send({ cue: it.id }); return; }
      // The release follows its press, so a quick tap cannot arrive the other way round.
      const body = ev.down ? { cue: it.id, hold: true } : { cue: it.id, release: true };
      turns[it.id] = (turns[it.id] || Promise.resolve()).then(function () { return send(body); });
    });
  async function send(body) {
    try {
      const res = await fetch('/lighting/_/press/' + encodeURIComponent(page.id) + q, {
        method: 'POST', keepalive: true, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
      if (!res.ok) { const out = await res.json().catch(function () { return {}; }); relayUI.say(toast, SAYS[out.error] || 'That did not work.', false, TOAST); }
    } catch (e) { relayUI.say(toast, SAYS.unreachable, false, TOAST); }
  }
  let failed = 0;
  function light(st) { Object.keys(buttons).forEach(function (id) { window.RelayLayout.update(buttons[id], { lit: !!st[id] }); }); }
  async function poll() {
    try {
      const res = await fetch('/lighting/_/state/' + encodeURIComponent(page.id) + q, { cache: 'no-store' });
      if (res.ok) {
        light((await res.json()).state || {});
        failed = 0;
        return;
      }
    } catch (e) { /* the next tick tries again */ }
    failed += 1;
    if (failed >= 3) { light({}); relayUI.say(toast, 'Not connected', false, TOAST); }
  }
  poll();
  setInterval(poll, 3000);
})();
