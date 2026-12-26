/* The ProPresenter slide view: the live slide and the next one as images (as text when no image can be drawn),
   with a countdown over the live slide and the progress of a video playing on it. RelaySlideView.create(root,
   {base, active}) polls `base` (the snapshot) once a second while `active()` is true and keeps the clock and the
   progress bar moving between polls from the reading's own age. The pictures are fetched from Relay, never from
   ProPresenter. The slide is called Live only while Relay's last answer is fresh and says one is up; otherwise the
   frame says what it is waiting for. Everything from the server is set as text or as an image URL under `base`, never as markup. */
(function () {
  'use strict';
  const h = relayUI.el;
  function clock(sec) {
    const neg = sec < 0;
    let s = Math.floor(Math.abs(sec));
    const hh = Math.floor(s / 3600), mm = Math.floor((s % 3600) / 60), ss = s % 60;
    const two = function (n) { return (n < 10 ? '0' : '') + n; };
    return (neg ? '-' : '') + (hh ? hh + ':' + two(mm) : mm) + ':' + two(ss);
  }
  const FRESH_MS = 5000;   // what Relay said longer ago than this does not show what is up now
  const RUNNING = { running: 1, overrunning: 1 };

  function pane(cls, label) {
    const wrap = h('div', 'sv-' + cls);
    const name = h('div', 'sv-label', label);
    wrap.appendChild(name);
    const frame = h('div', 'sv-frame');
    const img = document.createElement('img');
    img.alt = '';
    img.hidden = true;
    const text = h('div', 'sv-text');
    frame.appendChild(img);
    frame.appendChild(text);
    wrap.appendChild(frame);
    img.addEventListener('load', function () { img.hidden = false; frame.classList.add('sv-img'); });
    img.addEventListener('error', function () { img.hidden = true; frame.classList.remove('sv-img'); });
    return { wrap: wrap, name: name, frame: frame, img: img, text: text, src: '' };
  }
  function setPane(p, side, base) {
    p.text.textContent = side && side.text ? side.text : '';
    const url = side && side.image && side.image.indexOf(base + '/') === 0 ? side.image : '';
    if (url !== p.src) {
      p.src = url;
      p.img.hidden = true;
      p.frame.classList.remove('sv-img');
      if (url) p.img.src = url; else p.img.removeAttribute('src');
    }
  }

  function create(root, opts) {
    const base = opts.base;
    const active = opts.active || function () { return true; };
    root.textContent = '';
    root.classList.add('sv');
    const head = h('div', 'sv-head');
    const title = h('span', 'sv-title'), part = h('span', 'sv-part'), count = h('span', 'sv-count');
    head.appendChild(title); head.appendChild(part); head.appendChild(count);
    const cur = pane('current', 'Slide'), nxt = pane('next', 'Next');
    const timer = h('div', 'sv-timer'), tName = h('small'), tVal = h('span');
    timer.appendChild(tName); timer.appendChild(tVal); timer.hidden = true;
    cur.frame.appendChild(timer);
    const video = h('div', 'sv-timer sv-video'), vVal = h('span');
    video.appendChild(h('small', '', 'Video ends in')); video.appendChild(vVal); video.hidden = true;
    cur.frame.appendChild(video);
    const media = h('div', 'sv-media'), bar = h('div', 'bar'), fill = document.createElement('i'), mTxt = h('span');
    bar.appendChild(fill); media.appendChild(bar); media.appendChild(mTxt); media.hidden = true;
    cur.frame.appendChild(media);
    const state = h('div', 'sv-state'), stateWhat = h('strong'), stateMore = h('span');
    state.setAttribute('role', 'status');
    state.appendChild(stateWhat); state.appendChild(stateMore);
    cur.frame.appendChild(state);
    root.appendChild(head); root.appendChild(cur.wrap); root.appendChild(nxt.wrap);

    let snap = null, got = 0, off = false, pollT = null, tickT = null, stopped = false;
    let rested = performance.now();   // when this view last had no need to ask: just opened, or hidden
    let shown = null;                 // the state drawn now ('' is live)

    // Why no slide can be called live: [what, more, tone], or null when Relay has just said that one is up.
    function waiting() {
      const now = performance.now();
      if (off) return ['This view is switched off', 'It comes back by itself once it is on.', 'warn'];
      if (!snap || now - got > FRESH_MS) {
        return now - rested > FRESH_MS ? ['Not hearing from Relay', 'Trying again.', 'warn'] : ['Connecting to Relay', '', ''];
      }
      if (!snap.configured) return ['ProPresenter is not set up', '', 'warn'];
      if (!snap.connected) return ['Waiting for ProPresenter', 'Relay is not connected to it.', 'warn'];
      if (!snap.live || !snap.slide_number) return ['No slide is up', 'ProPresenter is connected.', ''];
      return null;
    }

    function paint() {
      if (shown !== '') { timer.hidden = video.hidden = media.hidden = true; return; }
      const age = Math.min(Math.max((performance.now() - got) / 1000, 0), 5);
      const t = snap.timer;
      timer.hidden = !t;
      if (t) {
        const v = t.value + (RUNNING[t.state] ? (t.dir === 'up' ? age : -age) : 0);
        tName.textContent = t.name;
        tVal.textContent = clock(v);
        timer.className = 'sv-timer' + (t.level === 'amber' || t.level === 'red' ? ' ' + t.level : '')
          + (RUNNING[t.state] ? '' : ' idle');
      }
      const m = snap.media;
      media.hidden = !m;
      const at = m ? Math.min(Math.max(m.time + (m.playing ? age : 0), 0), m.duration) : 0;
      const left = m ? m.duration - at : 0;
      video.hidden = !(m && m.countdown && left > 0);
      if (!video.hidden) {
        vVal.textContent = clock(left);
        video.className = 'sv-timer sv-video' + (left <= m.red_s ? ' red' : left <= m.amber_s ? ' amber' : '');
      }
      if (m) {
        fill.style.width = (m.duration > 0 ? (100 * at / m.duration) : 0).toFixed(1) + '%';
        mTxt.textContent = clock(at) + ' / ' + clock(m.duration);
        media.classList.toggle('paused', !m.playing);
        media.title = m.name || '';
      }
    }
    function render() {
      const why = waiting(), live = !why, s = snap;
      const what = live ? '' : why[0];
      if (what !== shown) {   // once per change, so that a screen reader says it once
        shown = what;
        cur.name.textContent = live ? 'Live' : 'Slide';
        stateWhat.textContent = what;
        stateMore.textContent = live ? '' : why[1];
        state.dataset.tone = live ? '' : why[2];
        state.hidden = live;
      }
      title.textContent = live ? s.title : '';
      part.textContent = live ? s.part : '';
      part.hidden = !(live && s.part);
      if (live && s.part_color) part.style.setProperty('--sv-part', s.part_color); else part.style.removeProperty('--sv-part');
      count.textContent = live ? 'slide ' + s.slide_number + (s.slide_count ? ' of ' + s.slide_count : '') : '';
      setPane(cur, live ? s.current : null, base);
      setPane(nxt, live ? s.next : null, base);
      nxt.wrap.hidden = !live;
      paint();
    }
    async function poll() {
      clearTimeout(pollT);
      if (stopped) return;
      if (active() && !document.hidden) {
        // An answer that never comes must not end the asking.
        const giveUp = new AbortController();
        const limit = setTimeout(function () { giveUp.abort(); }, FRESH_MS);
        try {
          const res = await fetch(base, { cache: 'no-store', signal: giveUp.signal });
          const said = res.ok ? await res.json() : null;
          off = res.status === 404;
          if (said) { snap = said; got = performance.now(); }
        } catch (e) { /* what Relay said last grows old, and the view then says so */ }
        clearTimeout(limit);
        if (stopped) return;
        render();
      } else rested = performance.now();
      pollT = setTimeout(poll, 1000);
    }
    tickT = setInterval(function () {
      if (stopped || !active() || document.hidden) return;
      const why = waiting();
      if ((why ? why[0] : '') === shown) paint(); else render();
    }, 250);
    function looked() { rested = performance.now(); }
    document.addEventListener('visibilitychange', looked);
    render();
    poll();
    return {
      refresh: poll,
      stop: function () {
        stopped = true; clearTimeout(pollT); clearInterval(tickT);
        document.removeEventListener('visibilitychange', looked);
      },
    };
  }
  window.RelaySlideView = { create: create, clock: clock };
})();
