/* /screen?obs=<computer> (#250): tap a scene, OBS switches to it. The screen is told only a short code. */
(function () {
  const data = JSON.parse(document.getElementById('obsData').textContent);
  const mid = encodeURIComponent(data.machine.id);
  const q = '?key=' + encodeURIComponent(data.key);
  const box = document.getElementById('obsScenes');
  const toast = document.getElementById('obsToast');
  document.getElementById('obsName').textContent = data.machine.name;
  const SAYS = { unreachable: 'OBS did not answer.', refused: 'That scene is not in OBS any more.',
                 slow: 'Too many taps. Wait a moment.' };
  let shown = '';
  const TOAST = { plain: true, ms: 4000 };
  async function pick(scene, b) {
    b.classList.add('sent');
    setTimeout(function () { b.classList.remove('sent'); }, 250);
    try {
      const res = await fetch('/obs/_/scene/' + mid + q, { method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ scene: scene }) });
      if (!res.ok) { const out = await res.json().catch(function () { return {}; }); relayUI.say(toast, SAYS[out.error] || 'That did not work.', false, TOAST); }
      poll();
    } catch (e) { relayUI.say(toast, SAYS.unreachable, false, TOAST); }
  }
  function draw(st) {
    const sig = JSON.stringify(st.scenes);
    if (sig !== shown) {
      shown = sig;
      box.textContent = '';
      st.scenes.forEach(function (name) {
        const b = document.createElement('button');
        b.type = 'button'; b.className = 'obsscene'; b.textContent = name; b.dataset.scene = name;
        b.onclick = function () { pick(name, b); };
        box.appendChild(b);
      });
    }
    Array.prototype.forEach.call(box.children, function (b) { b.classList.toggle('program', b.dataset.scene === st.program); });
    document.getElementById('obsLive').hidden = !st.streaming;
    document.getElementById('obsRec').hidden = !st.recording;
    document.getElementById('obsOff').hidden = st.connected;
  }
  let missed = 0;
  // After three polls in a row with no answer, nothing old is left showing as live.
  function lost(why) {
    if (++missed < 3) return;
    document.getElementById('obsLive').hidden = true;
    document.getElementById('obsRec').hidden = true;
    const off = document.getElementById('obsOff');
    off.textContent = why;
    off.hidden = false;
    Array.prototype.forEach.call(box.children, function (b) { b.classList.remove('program'); });
  }
  async function poll() {
    try {
      const res = await fetch('/obs/_/state/' + mid + q, { cache: 'no-store',
        signal: window.AbortSignal && AbortSignal.timeout ? AbortSignal.timeout(4000) : undefined });
      if (!res.ok) { lost(res.status === 404 ? 'This link no longer works' : 'Relay is not answering'); return; }
      const st = await res.json();
      missed = 0;
      document.getElementById('obsOff').textContent = 'OBS not connected';
      draw(st);
    } catch (e) { lost('Relay is not answering'); }
  }
  poll();
  setInterval(poll, 1500);
})();
