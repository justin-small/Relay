/* A /screen or /overlay opened with ?lyrics=1: ProPresenter's current slide as lyrics, in place of the captions
   while a song is up (propresenter.py's LyricsFeed). Nothing here when the operator has the feed switched off for
   this page: the stream refuses (403) and this script stops asking. */
(function () {
  'use strict';

  const audience = document.currentScript.dataset.for || 'screen';
  const box = document.getElementById('lyrics');
  const text = document.getElementById('lyricsText');
  if (!box || !text) return;

  function show(msg) {
    const on = !!(msg && msg.enabled && msg.live && msg.text);
    text.textContent = on ? msg.text : '';
    box.hidden = !on;
    document.body.classList.toggle('lyrics-on', on);
  }

  relayUI.stream('/stream?stream=lyrics&for=' + audience, {
    wait: 15000, max: 15000,
    message: function (ev) {
      let msg;
      try { msg = JSON.parse(ev.data); } catch (e) { return; }
      if (msg.type === 'lyrics') show(msg);
    },
    error: function () { show(null); },
  });
})();
