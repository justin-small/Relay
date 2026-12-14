/* The stage clock's arithmetic, shared by the admin page and the confidence screen. */
(function () {
  function left(v, nowS) {
    if (!v.running) return v.held;
    return v.kind === 'up' ? Math.floor(nowS - v.at) : Math.ceil(v.at - nowS);
  }
  function words(seconds) {
    const over = seconds < 0;
    let s = Math.abs(seconds);
    const h = Math.floor(s / 3600);
    s -= h * 3600;
    const m = Math.floor(s / 60);
    const two = function (n) { return (n < 10 ? '0' : '') + n; };
    return (over ? '+' : '') + (h ? h + ':' + two(m) : m) + ':' + two(s - m * 60);
  }
  /* '' | 'warn' | 'alert' | 'over': only a countdown is coloured. */
  function tone(v, seconds) {
    if (v.kind === 'up') return '';
    if (seconds < 0) return 'over';
    if (seconds <= v.alert && (v.running || v.total > v.alert)) return 'alert';
    if (seconds <= v.warn && (v.running || v.total > v.warn)) return 'warn';
    return '';
  }
  window.relayStageClock = { left: left, words: words, tone: tone };
})();
