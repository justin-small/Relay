/* The Spotify and Apple Music admin page (#1135): what each player is doing, transport, volume and playlists. Loaded by
   admin.html only while the module is on. A card is built once and then only its text changes, so a slider being dragged
   or a link being typed is never redrawn under the operator. */
(function () {
  const R = window.RelayAdmin;
  const page = document.getElementById('page-music');
  if (!R || !page) return;
  const $ = R.$;
  const can = relayUI.can;
  const el = relayUI.el;
  const send = relayUI.api;
  const API = '/api/admin/music';
  // Written out whole, so tests/test_frontend_routes.py can match each to its route.
  const DO = {
    play: '/api/admin/music/play', pause: '/api/admin/music/pause', next: '/api/admin/music/next',
    previous: '/api/admin/music/previous', volume: '/api/admin/music/volume', open: '/api/admin/music/open',
  };
  const APPS = { spotify: 'Spotify', music: 'Apple Music' };
  const STATES = { playing: 'Playing', paused: 'Paused', stopped: 'Stopped', closed: 'Not open', unavailable: 'Unavailable' };
  const cards = {};

  function showError(text) { $('muErr').textContent = text || ''; $('muErr').hidden = !text; }
  const button = relayUI.buttons(showError);
  function act(op, player, more) {
    showError('');
    return send('POST', DO[op],Object.assign({ player: player }, more)).then(refresh);
  }

  function playlistControls(player, row) {
    if (player === 'spotify') {
      const link = el('input');
      link.placeholder = 'Spotify playlist or album link';
      link.maxLength = 300;
      link.setAttribute('aria-label', 'Spotify link');
      row.appendChild(link);
      row.appendChild(button('Play link', function () { return act('open', player, { playlist: link.value.trim() }); }));
      return;
    }
    const pick = el('select');
    pick.setAttribute('aria-label', 'Apple Music playlist');
    row.appendChild(pick);
    row.appendChild(button('Play playlist', function () { return act('open', player, { playlist: pick.value }); }));
    // Asked only when wanted: listing playlists opens Apple Music.
    row.appendChild(button('Load playlists', async function () {
      const out = await send('GET', API + '/playlists');
      pick.textContent = '';
      out.playlists.forEach(function (name) { const o = el('option', '', name); o.value = name; pick.appendChild(o); });
    }));
  }

  function build(player) {
    const card = el('div', 'pcard mcard');
    card.appendChild(el('h4', '', APPS[player]));
    const c = { card: card, state: el('p', 'mustate'), track: el('p', 'mutrack'), by: el('p', 'note'), problem: el('p', 'note') };
    [c.state, c.track, c.by, c.problem].forEach(function (n) { card.appendChild(n); });
    if (can('music.control')) {
      const transport = el('div', 'mubtns');
      [['Previous', 'previous'], ['Play', 'play'], ['Pause', 'pause'], ['Next', 'next']].forEach(function (b) {
        transport.appendChild(button(b[0], function () { return act(b[1], player); }, b[1] === 'play' ? 'primary' : ''));
      });
      card.appendChild(transport);
      const volume = el('label', 'mubtns', 'Volume');
      c.volume = el('input');
      c.volume.type = 'range';
      c.volume.min = 0;
      c.volume.max = 100;
      c.volume.onchange = function () { act('volume', player, { level: +c.volume.value }).catch(function (e) { showError(e.message); }); };
      volume.appendChild(c.volume);
      card.appendChild(volume);
      const list = el('div', 'mubtns');
      playlistControls(player, list);
      card.appendChild(list);
    }
    $('muPlayers').appendChild(card);
    return c;
  }

  function draw(p) {
    const c = cards[p.player] || (cards[p.player] = build(p.player));
    c.state.textContent = STATES[p.state] || p.state;
    c.track.textContent = p.track;
    c.by.textContent = [p.artist, p.album].filter(Boolean).join(' · ');
    c.problem.textContent = p.error || '';
    if (!c.volume) return;
    c.volume.disabled = p.state === 'closed' || p.state === 'unavailable';
    if (document.activeElement !== c.volume && !c.volume.disabled) c.volume.value = p.volume;
  }

  let asking = false;
  async function refresh() {
    if (asking) return;
    asking = true;
    try {
      const data = await send('GET', API);
      $('muNote').textContent = data.note;
      $('muNote').hidden = !data.note;
      $('muPlayers').hidden = !data.helper;
      $('muSum').textContent = data.helper ? 'on ' + data.helper : '';
      data.players.forEach(draw);
    } catch (e) {
      showError(e.message);
    } finally {
      asking = false;
    }
  }

  setInterval(function () { if (!document.hidden && page.offsetParent !== null) refresh(); }, 2000);
  window.addEventListener('hashchange', function () { if (location.hash === '#music') refresh(); });
  refresh();
})();
