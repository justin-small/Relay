/* Plays one camera's fragmented MP4 (#455) into a <video> with Media Source, keeping it near live. Shared by the Cameras page, the
   board tile's page and share links. */
window.relayCameraPlay = (function () {
  function once(target, name) {
    return new Promise(function (done) { target.addEventListener(name, done, { once: true }); });
  }

  async function play(video, url, signal, playing) {
    const Source = window.ManagedMediaSource || window.MediaSource;
    if (!Source) throw new Error('This browser cannot play the camera. Use a current Chrome, Edge, Firefox or Safari.');
    const res = await fetch(url, { signal: signal, credentials: 'same-origin' });
    if (!res.ok) {
      const body = await res.json().catch(function () { return {}; });
      throw new Error(body.detail || 'The camera could not be opened.');
    }
    const type = 'video/mp4; codecs="' + res.headers.get('x-codec') + '"';
    if (!Source.isTypeSupported(type)) throw new Error('This browser cannot play this camera\'s video. Set the camera to H.264.');
    const source = new Source();
    const object = URL.createObjectURL(source);
    video.disableRemotePlayback = true;
    video.src = object;
    await once(source, 'sourceopen');
    URL.revokeObjectURL(object);
    const buffer = source.addSourceBuffer(type);
    const reader = res.body.getReader();
    playing();
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) return;
      buffer.appendBuffer(chunk.value);
      await once(buffer, 'updateend');
      const ranges = buffer.buffered;
      if (!ranges.length) continue;
      const end = ranges.end(ranges.length - 1);
      if (video.currentTime < ranges.start(0) || end - video.currentTime > 3) video.currentTime = Math.max(ranges.start(0), end - 0.5);
      if (end - ranges.start(0) > 30) {
        buffer.remove(0, end - 10);
        await once(buffer, 'updateend');
      }
    }
  }

  /* Resolves when the camera stops; throws with a sentence to show. `playing` is called once the picture starts arriving.
     However it ends, the reply is let go, so a failure leaves no stream open behind it. */
  return async function (video, url, signal, playing) {
    const own = new AbortController();
    const leave = function () { own.abort(); };
    if (signal.aborted) leave();
    signal.addEventListener('abort', leave, { once: true });
    try {
      await play(video, url, own.signal, playing);
    } finally {
      signal.removeEventListener('abort', leave);
      leave();
    }
  };
})();
