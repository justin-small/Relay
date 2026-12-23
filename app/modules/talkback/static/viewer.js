/* Reading talkback: follow one lane's feed. Newest at the bottom; scrolling back holds the place. Two pages use it, told apart by #tbv: the guests' page
   (#97), which asks for a PIN, and the crew page's Talkback tab (#843), for a signed-in member, which has no PIN form and listens only while it is shown. */
(function () {
  const $ = function (id) { return document.getElementById(id); };
  const root = $('tbv');
  if (!root) return;
  const form = $('tbvLock');           // only the guests' page has one
  const tab = root.dataset.tab || '';
  let turn = 0;          // goes up whenever what is on screen is replaced, so a slow answer is dropped
  const el = relayUI.el;
  const KEEP = 500;      // lines on the page
  const SIZES = 5;
  const scroll = $('tbvScroll');
  let feed = null;
  let dead = null;         // runs out when the stream has been silent too long
  let lane = '';
  let names = {};        // speaker id -> { name, number }
  let backlog = true;    // lines already said are not read out
  let following = true;
  let listening = true;  // false once the lane says it is stopped or has failed
  let offered = '';      // the lanes the picker holds
  const LOOK = 5000;     // how often the lanes are asked for again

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

  // the words a keyword alert matched; the server counts characters, not UTF-16 units
  function marked(host, text, marks) {
    const chars = Array.from(text || '');
    let at = 0;
    host.textContent = '';
    (marks || []).forEach(function (m) {
      host.append(chars.slice(at, m[0]).join(''), el('mark', '', chars.slice(m[0], m[1]).join('')));
      at = m[1];
    });
    host.append(chars.slice(at).join(''));
    return host;
  }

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
    const li = el('li', '', el('span', 'tbv-who'), marked(el('span'), e.text, e.marks));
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
  // lines that left the server's memory while this page was not connected
  function missed(n) {
    const text = n === 1 ? '1 line was missed.' : n + ' lines were missed.';
    $('tbvLines').appendChild(el('li', 'tbv-missed', text));
    $('tbvSay').appendChild(el('p', '', text));
  }
  function laneState() { $('tbvState').textContent = listening ? '' : 'Not listening'; }
  function take(e) {
    if (e.type === 'catchup') {
      backlog = true;
      if (e.reset) clear();
      $('tbvPartial').textContent = '';   // a line that was dropped while we were away is not sent again
      if (e.lost > 0) missed(e.lost);
    } else if (e.type === 'line') {
      if (!lineOf(e.id)) add(e);
    } else if (e.type === 'delta') {
      marked($('tbvPartial'), e.text, e.marks);
    } else if (e.type === 'label') {
      const li = lineOf(e.id);
      if (li) tag(li, e);
    } else if (e.type === 'speakers') {
      names = {};
      (e.speakers || []).forEach(function (s, i) { names[s.id] = { name: s.name, number: i + 1 }; });
      Array.prototype.forEach.call($('tbvLines').querySelectorAll('li[data-id]'), function (li) {
        if (e.merged && li.dataset.speaker === String(e.merged.from)) li.dataset.speaker = String(e.merged.into);
        const known = names[li.dataset.speaker];
        if (known) li.dataset.name = known.name || '';
        label(li);
      });
      backlog = false;
    } else if (e.type === 'state') {
      listening = e.listening;
      laneState();
    }
    if (following) bottom();
  }

  // ---- the lane and the PIN
  function close() { clearTimeout(dead); if (feed) feed.close(); feed = null; }
  // The server sends a heartbeat every 15 s, so 40 s of nothing is a dead link that never said it closed.
  function alive() {
    clearTimeout(dead);
    dead = setTimeout(function () { listen(); $('tbvState').textContent = 'Reconnecting…'; }, 40000);
  }
  function again(ms) { const mine = turn; setTimeout(function () { if (mine === turn) open(); }, ms); }
  function listen() {
    close();
    clear();
    listening = true;
    $('tbvState').textContent = 'Connecting…';
    feed = relayUI.stream(root.dataset.stream + 'lane=' + encodeURIComponent(lane), {
      open: function () { alive(); laneState(); },
      message: function (m) { alive(); take(JSON.parse(m.data)); },
      error: function (closed) {
        $('tbvState').textContent = 'Reconnecting…';
        // A dropped connection retries by itself; a refused one is closed, and we ask why.
        // The stream closes when a lane is taken away, so what it showed goes too.
        if (!closed) return true;
        close(); clear(); again(2000);
        return false;
      },
    });
    alive();
  }
  function stop() {
    turn += 1;
    close();
    clear();   // no talkback text stays on a screen that may no longer read it
  }
  function lock(more) {
    stop();
    $('tbvRead').hidden = true;
    form.hidden = false;
    $('tbvBack').hidden = !more;
    $('tbvErr').textContent = '';
    $('tbvPin').focus();
  }
  function none() {
    stop();
    $('tbvRead').hidden = true;
    $('tbvNone').hidden = false;
    again(LOOK);   // an admin may add them
  }
  async function open() {
    turn += 1;
    const mine = turn;
    let lanes;
    try { lanes = (await relayUI.api('GET', root.dataset.lanes, null, { cache: 'no-store' })).lanes; } catch (e) {
      if (mine !== turn) return;
      if (form && e.status === 403) return lock();
      // Out of reach, or talkback is switched off: keep asking.
      $('tbvState').textContent = 'Reconnecting…';
      return again(3000);
    }
    if (mine !== turn) return;
    if (!lanes.length) return none();
    if (form) form.hidden = true; else $('tbvNone').hidden = true;
    $('tbvRead').hidden = false;
    const wanted = store('tbvLane');
    lane = lanes.some(function (l) { return l.id === wanted; }) ? wanted : lanes[0].id;
    offered = '';
    offer(lanes);
    listen();
    watch(mine);
  }
  // The picker is rebuilt only when the lanes changed, so an open list is not closed under the reader.
  function offer(lanes) {
    const now = JSON.stringify(lanes);
    if (now === offered) return;
    offered = now;
    const pick = $('tbvLane');
    pick.replaceChildren.apply(pick, lanes.map(function (l) { return el('option', { value: l.id, text: l.name }); }));
    pick.hidden = lanes.length < 2;
    pick.value = lane;
  }
  // A lane granted while the page is open appears in the picker; the one being read is left as it is (taking it away closes its stream).
  function watch(mine) {
    setTimeout(async function () {
      if (mine !== turn) return;
      try {
        const lanes = (await relayUI.api('GET', root.dataset.lanes, null, { cache: 'no-store' })).lanes;
        if (mine !== turn) return;
        if (lanes.some(function (l) { return l.id === lane; })) offer(lanes);
      } catch (e) { /* the stream says what is wrong */ }
      watch(mine);
    }, LOOK);
  }
  $('tbvLane').onchange = function () { lane = $('tbvLane').value; store('tbvLane', lane); listen(); };
  if (form) {
    $('tbvMore').onclick = function () { lock(true); };
    $('tbvBack').onclick = function () { open(); };
    form.onsubmit = async function (ev) {
      ev.preventDefault();
      $('tbvErr').textContent = '';
      try {
        await relayUI.api('POST', '/talkback/api/unlock', { pin: $('tbvPin').value });
        $('tbvPin').value = '';
        open();
      } catch (e) { $('tbvErr').textContent = e.message; $('tbvPin').select(); }
    };
  }

  resize(size);
  if (!tab) {
    open();
  } else {
    let shown = false;
    const show = function (on) {
      if (on === shown) return;
      shown = on;
      if (on) open(); else stop();
    };
    document.addEventListener('crew:tab', function (e) { show(e.detail === tab); });
    show(!$('panel-' + tab).hidden);
  }
})();
