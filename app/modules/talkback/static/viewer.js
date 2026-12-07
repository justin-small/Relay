/* The crew's talkback reading page (#97): ask for the PIN, then follow one lane's feed. Newest at the bottom; scrolling back holds the place. */
(function () {
  const $ = function (id) { return document.getElementById(id); };
  const el = relayUI.el;
  const KEEP = 500;      // lines on the page
  const SIZES = 5;
  const scroll = $('tbvScroll');
  let feed = null;
  let lane = '';
  let names = {};        // speaker id -> { name, number }
  let backlog = true;    // lines already said are not read out
  let following = true;

  function store(key, value) { try { if (value === undefined) return localStorage.getItem(key); localStorage.setItem(key, value); } catch (e) { /* private mode */ } return null; }

  // ---- text size
  let size = Number(store('tbvSize') || 1);
  function resize(to) {
    size = Math.max(0, Math.min(SIZES - 1, Number.isInteger(to) ? to : 1));
    $('tbvRead').className = 'size-' + size;
    $('tbvSmaller').disabled = size === 0;
    $('tbvBigger').disabled = size === SIZES - 1;
    store('tbvSize', String(size));
    if (following) bottom();
  }
  $('tbvSmaller').onclick = function () { resize(size - 1); };
  $('tbvBigger').onclick = function () { resize(size + 1); };

  // ---- following the newest line
  function bottom() { scroll.scrollTop = scroll.scrollHeight; }
  function atBottom() { return scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 40; }
  scroll.addEventListener('scroll', function () { following = atBottom(); $('tbvJump').hidden = following; });
  $('tbvJump').onclick = function () { following = true; $('tbvJump').hidden = true; bottom(); scroll.focus(); };
  window.addEventListener('resize', function () { if (following) bottom(); });

  // ---- who said it: a name when one was given, "Speaker 2" for a voice told apart but not named, nothing for a turn nobody could place
  function colour(id) {
    let n = 0;
    for (const ch of String(id)) n = (n * 31 + ch.charCodeAt(0)) % 8;
    return n;
  }
  function label(li) {
    const id = li.dataset.speaker || '';
    const known = names[id];
    const text = li.dataset.name || (known && (known.name || 'Speaker ' + known.number)) || '';
    const who = li.firstChild;
    who.textContent = id && text ? text + ':' : '';
    who.className = 'tbv-who' + (id ? ' spk-' + colour(id) : '');
  }
  function lineOf(id) { return $('tbvLines').querySelector('li[data-id="' + Number(id) + '"]'); }
  function tag(li, e) {
    li.dataset.speaker = e.speaker == null ? '' : String(e.speaker);
    li.dataset.name = e.name || '';
    label(li);
  }
  function clear() {
    $('tbvLines').replaceChildren();
    $('tbvSay').replaceChildren();
    $('tbvPartial').textContent = '';
    names = {};
    following = true;
    $('tbvJump').hidden = true;
  }
  function add(e) {
    const li = el('li', '', el('span', 'tbv-who'), el('span', '', e.text));
    li.dataset.id = e.id;
    tag(li, e);
    $('tbvLines').appendChild(li);
    $('tbvPartial').textContent = '';
    // Not while the reader is reading back: removing lines above would move the text under them.
    while (following && $('tbvLines').children.length > KEEP) $('tbvLines').firstChild.remove();
    // Read out once, in a region of its own, so a name arriving later does not read the line again.
    if (!backlog) {
      $('tbvSay').appendChild(el('p', '', li.textContent.replace(':', ': ')));
      while ($('tbvSay').children.length > 5) $('tbvSay').firstChild.remove();
    }
  }
  function take(e) {
    if (e.type === 'catchup') {
      backlog = true;
      if (e.reset) clear();
    } else if (e.type === 'line') {
      if (!lineOf(e.id)) add(e);
    } else if (e.type === 'delta') {
      $('tbvPartial').textContent = e.text || '';
    } else if (e.type === 'label') {
      const li = lineOf(e.id);
      if (li) tag(li, e);
    } else if (e.type === 'speakers') {
      names = {};
      (e.speakers || []).forEach(function (s, i) { names[s.id] = { name: s.name, number: i + 1 }; });
      Array.prototype.forEach.call($('tbvLines').children, function (li) {
        if (e.merged && li.dataset.speaker === String(e.merged.from)) li.dataset.speaker = String(e.merged.into);
        const known = names[li.dataset.speaker];
        if (known) li.dataset.name = known.name || '';
        label(li);
      });
      backlog = false;
    }
    if (following) bottom();
  }

  // ---- the lane and the PIN
  function close() { if (feed) feed.close(); feed = null; }
  function listen() {
    close();
    clear();
    $('tbvState').textContent = 'Connecting…';
    feed = new EventSource('/stream?stream=talkback&lane=' + encodeURIComponent(lane));
    feed.onopen = function () { $('tbvState').textContent = ''; };
    feed.onmessage = function (m) { take(JSON.parse(m.data)); };
    feed.onerror = function () {
      $('tbvState').textContent = 'Reconnecting…';
      // A dropped connection retries by itself; a refused one is closed, and we ask why.
      if (feed && feed.readyState === EventSource.CLOSED) { close(); setTimeout(open, 2000); }
    };
  }
  function lock(message) {
    close();
    clear();   // no talkback text stays on a screen that may no longer read it
    $('tbvRead').hidden = true;
    $('tbvLock').hidden = false;
    $('tbvErr').textContent = message || '';
    $('tbvPin').focus();
  }
  async function open() {
    let lanes;
    try { lanes = (await relayUI.api('GET', '/talkback/api/lanes', null, { cache: 'no-store' })).lanes; } catch (e) {
      if (e.status === 403) return lock();
      // Out of reach, or talkback is switched off: keep asking.
      $('tbvState').textContent = 'Reconnecting…';
      return setTimeout(open, 3000);
    }
    $('tbvLock').hidden = true;
    $('tbvRead').hidden = false;
    const pick = $('tbvLane');
    pick.replaceChildren.apply(pick, lanes.map(function (l) { return el('option', { value: l.id, text: l.name }); }));
    pick.hidden = lanes.length < 2;
    const wanted = store('tbvLane');
    lane = lanes.some(function (l) { return l.id === wanted; }) ? wanted : lanes[0].id;
    pick.value = lane;
    listen();
  }
  $('tbvLane').onchange = function () { lane = $('tbvLane').value; store('tbvLane', lane); listen(); };
  $('tbvLock').onsubmit = async function (ev) {
    ev.preventDefault();
    $('tbvErr').textContent = '';
    try {
      await relayUI.api('POST', '/talkback/api/unlock', { pin: $('tbvPin').value });
      $('tbvPin').value = '';
      open();
    } catch (e) { $('tbvErr').textContent = e.message; $('tbvPin').select(); }
  };

  resize(size);
  open();
})();
