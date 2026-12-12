/* The bare camera page (board tile and share link): plays, and tries again a few seconds after the camera or the network drops. */
(function () {
  const video = document.getElementById('v');
  const note = document.getElementById('note');
  async function run() {
    note.textContent = 'Connecting…';
    try {
      await window.relayCameraPlay(video, video.dataset.src, new AbortController().signal, function () { note.textContent = ''; });
      note.textContent = 'The camera stopped. Trying again…';
    } catch (e) {
      note.textContent = e.message;
    }
    setTimeout(run, 5000);
  }
  run();
})();
