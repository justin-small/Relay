/* Shared helpers for the panel's scripts and every module script (#461), as window.relayUI:

     can(perm)                     may the signed-in user do this? Only tidies the screen: the server still checks.
     api(method, path, body, opts) one JSON request. Throws an Error with the server's sentence (or "That did not
                                   work."), its .status and its .data. opts: cache ('no-store'), session (true: a
                                   session that has ended sends the panel to the sign-in page), note (an element:
                                   the error is written there and the call answers null), reload (statuses that
                                   reload the page instead), status (true: with no sentence from the server the
                                   error is "HTTP <status>").
     client(opts)                  api with those opts fixed: client(opts)(method, path, body).
     el(tag, attrs, ...children)   an element. attrs is a class name, or an object of properties ({ type, title,
                                   text }); children are nodes or text (null, false and '' are skipped). Everything
                                   becomes text, never markup.
     say(target, text, bad, opts)  a status line: target is an element or its id. Marked "err" when bad, else "ok"
                                   when there is text. opts: plain (leave the classes alone), hide (hidden while
                                   empty), ms (show it, then hide it after that many milliseconds).
     confirm(text, opts)           a promise for the operator's yes or no, from an in-page dialog: always await it.
                                   opts.danger marks a destructive question (red OK, Cancel focused).
     ask(text, value)              a promise for a line of text from the operator, or null when cancelled. Use it in
                                   place of window.prompt, which the desktop app's web view may not have.
     stream(url, opts)             an EventSource that comes back. The browser retries a dropped connection itself but
                                   closes one for good after an HTTP error, so a closed one is opened again after a wait
                                   that doubles from wait (2 s) to max (30 s, or wait if that is longer). url is a
                                   string, or a function asked at every opening. opts: open, message (the event),
                                   error(closed) (answer false to stop here and reopen nothing), fresh (a new stream
                                   after any error, not only a closed one). Handle: { close(), live() (is a stream
                                   open or connecting, not waiting) }.

   The shared controls (#463), drawn by the classes in components.css so a script never styles one itself:

     button(text, fn, opts)        a type=button button. opts is a class name ('primary', 'danger', 'quiet', 'sm',
                                   or several) or { cls, error }. With error (a function given the message, or '' to
                                   clear it), a click clears it, disables the button while fn runs, and shows what
                                   fn threw; without, fn is a plain click listener.
     field(label, control, id)     a .field: the label above the control, joined to it (the id is set when given).
     pill(text, cls)               a status pill with its dot: cls is 'on', 'warn', 'err', 'idle' or ''.
     link(text, href)              a link that opens in a new tab, without handing the page to it.
     noSoundWalk(host, url)        the "No sound?" walk (#263): a button that asks `url` (it answers app/nosound.py's
                                   walk) and lists each step with what Relay checked and what to look at next.
                                   Handle: { run() }.
     buttons(error)                button with { error } fixed: buttons(showError)(text, fn, cls).
     note(target)                  a function that shows an error line in target (an element or its id), and
                                   hides it while there is none.
     fieldError(control, text)     says what is wrong right under a field (which needs an id): marks it invalid, joins the
                                   message to it, announces it, brings both into view and focuses the field. It goes when
                                   the field is edited, or with no text.
     stackRows(body, id)           call after drawing the rows of a table with the class "stack", which on a phone is one
                                   card a row: names each cell by its heading, and marks the cell that says what the row
                                   is (column id, 0 when left out) and the row's buttons, so the two stay together.
     kv(dl, term, value)           a dt/dd pair added to a <dl>, skipped when the value is empty.
     shown(node)                   is node on screen: its tab panel (if any) open and the page in front.
     picker(select, picks, saved, noneLabel)
                                   fills a <select> with Planning Center teams or positions to choose from (#525):
                                   picks are { ref, label, name? }, saved is { ref, name } or null, and an empty first
                                   option says noneLabel. A saved name with no ref gets an option of its own.
     pickedName(select)            the name kept with the chosen option, "" for a listed one (the ref is the value).

   The shared pickers (#546), drawn by the pk- classes in components.css. Each takes a host element and returns a
   handle; none styles itself and none reads a page's own list: the ports and channels are core's (the same names on
   every page).

     portPicker(host, opts)        choose one port, by its ref. opts: value, kind (fixes the connector kind), label, disabled,
                                   onChange(ref or null, item). Opens a drawer: gear on the left, its ports on the right.
                                   Handle: { value(), set(ref), lock(kind) }.
     channelPicker(host, opts)     choose one channel, by its ref. opts: value, kind ('audio', 'video' or 'talk'),
                                   direction ('source' or 'destination'), label, empty, onChange(ref or null).
                                   A fixed kind or direction shows as text, not a control. Handle: { value(), set(ref) }.
     routeEditor(host, opts)       destinations down, sources across, one dot per route; core stores the route and the
                                   module that owns the gear applies it. opts: kind, provider (only that module's ends),
                                   gear (only ends on that gear id), anySource (sources from every module), perm (a
                                   module permission that may route, besides network.manage), source(c) and
                                   destination(c) (keep a channel), extra(c) (a node under a destination's name),
                                   empty (the sentence when there is nothing to route), onChange(). Audio destinations
                                   mix several sources and take a gain; video takes one. Handle: { reload() }.

     buildings()                   the church and its buildings from core: { organization, several, buildings: [{ id, ref,
                                   name, places, equipment }] }. Modules never keep a list of buildings of their own.
     buildingPicker(host, opts)    choose the building a piece of equipment is in (#1028). opts: module, list and id (the
                                   object with that id in that list of the module's settings; saved there by core, with
                                   an audit entry), label, disabled, onChange(ref). Draws nothing while the church has one
                                   building. Resolves to { select, value(), set(ref) } or null.
     buildingTag(row, module, list, id)  mark the row or card that shows that equipment, so the "Show building" control
                                   the page then gets can leave it out.
     buildingName(frame, ref)      a building's name from its ref, "" for the whole church.

   Do not copy one of these into a module script: use it from here, and add what is missing here
   (tests/test_ui_contract.py enforces this). Loaded before every script that uses it. */
(function (root) {
  'use strict';

  function can(perm) { return typeof root.relayCan !== 'function' || !!root.relayCan(perm); }

  async function api(method, path, body, opts) {
    const o = opts || {};
    const init = { method: method, credentials: 'same-origin', headers: { 'Content-Type': 'application/json' },
      body: body === undefined || body === null ? undefined : JSON.stringify(body) };
    if (o.cache) init.cache = o.cache;
    const res = await root.fetch(path, init);
    if (o.reload && o.reload.indexOf(res.status) !== -1) { root.location.reload(); return null; }
    const out = await res.json().catch(function () { return {}; });
    if (!res.ok) {
      if (o.session && root.RelayAdmin && root.RelayAdmin.sessionEnded) root.RelayAdmin.sessionEnded(res, out);
      const text = out.error || out.detail || (o.status ? 'HTTP ' + res.status : 'That did not work.');
      if (o.note) { o.note.textContent = text; return null; }
      const err = new Error(text);
      err.status = res.status; err.data = out;
      throw err;
    }
    if (o.note) o.note.textContent = '';
    return out;
  }

  function client(opts) { return function (method, path, body) { return api(method, path, body, opts); }; }

  function add(node, child) {
    if (child === null || child === undefined || child === false || child === '') return;
    if (Array.isArray(child)) { child.forEach(function (c) { add(node, c); }); return; }
    node.appendChild(typeof child === 'object' && child.nodeType ? child : root.document.createTextNode(String(child)));
  }

  // HTML attribute names whose property is spelled differently. Writing `node[name]` for these sets nothing on the page.
  const PROPS = { class: 'className', for: 'htmlFor' };

  function el(tag, attrs) {
    const node = root.document.createElement(tag);
    if (typeof attrs === 'string') { if (attrs) node.className = attrs; }
    else if (attrs) {
      Object.keys(attrs).forEach(function (k) {
        if (k === 'text') { if (attrs.text !== undefined && attrs.text !== null) node.textContent = attrs.text; }
        else {
          const prop = PROPS[k] || k, v = attrs[k];
          // `list` is a read-only property. Anything else the element has no property for (data-*, aria-*, colspan,
          // maxlength) is an attribute: assigning it would be silently ignored.
          if (typeof v === 'function' || (prop !== 'list' && prop in node)) node[prop] = v;
          else if (v !== undefined && v !== null && v !== false) node.setAttribute(k, v);
        }
      });
    }
    for (let i = 2; i < arguments.length; i++) add(node, arguments[i]);
    return node;
  }

  function say(target, text, bad, opts) {
    const node = typeof target === 'string' ? root.document.getElementById(target) : target;
    if (!node) return;
    const o = opts || {};
    const t = text === undefined || text === null ? '' : String(text);
    if (node.textContent !== t) node.textContent = t;   // the same words are not announced again
    if (!o.plain) {
      node.classList.toggle('err', !!bad);
      node.classList.toggle('ok', !bad && !!t);
    }
    if (o.hide) node.hidden = !t;
    if (o.ms) {
      node.hidden = false;
      clearTimeout(node.relaySayTimer);
      node.relaySayTimer = setTimeout(function () { node.hidden = true; }, o.ms);
    }
  }

  // An in-page dialog, not the browser's own: the desktop app's web view replaces window.confirm with one that answers
  // before the operator does, and has no window.prompt. Escape closes it with the cancelled answer.
  function modal(content, ok, cancelled, focus) {
    return new Promise(function (resolve) {
      let answer = cancelled;
      const go = el('button', { type: 'submit', className: ok.cls, text: 'OK' });
      const cancel = el('button', { type: 'button', text: 'Cancel' });
      const form = el('form', '', content, el('div', 'ctl', go, cancel));
      const box = el('dialog', 'ask', form);
      form.onsubmit = function (e) { e.preventDefault(); answer = ok.value(); box.close(); };
      cancel.onclick = function () { box.close(); };
      box.addEventListener('close', function () { box.remove(); resolve(answer); });
      root.document.body.appendChild(box);
      box.showModal();
      focus(go, cancel);
    });
  }

  function confirm(text, opts) {
    const danger = !!(opts && opts.danger);
    return modal(el('p', '', String(text)), { cls: danger ? 'danger' : 'primary', value: function () { return true; } },
      false, function (go, cancel) { (danger ? cancel : go).focus(); });
  }

  function ask(text, value) {
    const input = el('input', { type: 'text', value: value === undefined || value === null ? '' : String(value) });
    return modal(field(text, input), { cls: 'primary', value: function () { return input.value; } },
      null, function () { input.select(); });
  }

  function stream(url, opts) {
    const o = opts || {};
    const first = o.wait || 2000, max = o.max || Math.max(first, 30000);
    let es = null, timer = 0, wait = first;
    function close() {
      clearTimeout(timer);
      if (es) es.close();
      es = null;
    }
    function open() {
      const mine = es = new root.EventSource(typeof url === 'function' ? url() : url);
      mine.onopen = function (ev) { if (mine !== es) return; wait = first; if (o.open) o.open(ev); };
      mine.onmessage = function (ev) { if (mine !== es) return; wait = first; if (o.message) o.message(ev); };
      mine.onerror = function () {
        if (mine !== es) return;
        const closed = mine.readyState === 2;
        const again = !o.error || o.error(closed) !== false;
        if (mine !== es) return;                       // the handler closed it
        if (again && !closed && !o.fresh) return;      // the browser is already retrying
        close();
        if (!again) return;
        timer = setTimeout(open, wait);
        wait = Math.min(max, wait * 2);
      };
    }
    open();
    return { close: close, live: function () { return !!es; } };
  }

  function button(text, fn, opts) {
    const o = typeof opts === 'string' || !opts ? { cls: opts || '' } : opts;
    const b = el('button', o.cls || '', text);
    b.type = 'button';
    if (typeof o.error === 'function') {
      b.onclick = async function () {
        o.error(''); b.disabled = true;
        try { await fn(); } catch (e) { o.error(e.message); }
        b.disabled = false;
      };
    } else if (fn) b.addEventListener('click', fn);
    return b;
  }

  function buttons(error) { return function (text, fn, cls) { return button(text, fn, { cls: cls, error: error }); }; }

  function note(target) { return function (text) { say(target, text, true, { plain: true, hide: true }); }; }

  let fieldSerial = 0;
  function field(label, control, id) {
    const l = el('label', '', label);
    if (id) control.id = id;
    if (!control.id && /^(INPUT|SELECT|TEXTAREA)$/.test(control.tagName)) control.id = 'relay-field-' + (++fieldSerial);
    if (control.id) l.htmlFor = control.id;
    return el('div', 'field', l, control);
  }

  function fieldError(control, text) {
    const id = control.id + '-error', old = root.document.getElementById(id);
    if (old) old.remove();
    const about = (control.getAttribute('aria-describedby') || '').split(' ').filter(function (x) { return x && x !== id; });
    if (text) about.push(id);
    if (about.length) control.setAttribute('aria-describedby', about.join(' ')); else control.removeAttribute('aria-describedby');
    if (!text) { control.removeAttribute('aria-invalid'); return; }
    control.setAttribute('aria-invalid', 'true');
    // A new node each time, so the same words are announced again when the same mistake is saved again.
    const msg = el('div', 'note err', text);
    msg.id = id;
    msg.setAttribute('role', 'alert');
    control.after(msg);
    control.addEventListener('input', function () { fieldError(control, ''); }, { once: true });
    control.focus({ preventScroll: true });
    (control.closest('.field') || control).scrollIntoView({ block: 'center' });
  }

  // The roles say what the tags already do: a browser may stop treating a table as one once its rows are laid out as cards.
  function stackRows(body, id) {
    const table = body.closest('table');
    const heads = Array.from(table.querySelectorAll('thead th'));
    const names = heads.map(function (th) { return th.querySelector('.sr') ? '' : th.textContent.replace(/ [\u25b2\u25bc]$/, '').trim(); });
    table.setAttribute('role', 'table');
    heads.forEach(function (th) { th.setAttribute('role', 'columnheader'); th.parentNode.setAttribute('role', 'row'); });
    Array.from(body.rows).forEach(function (row) {
      row.setAttribute('role', 'row');
      const cells = Array.from(row.cells);
      cells.forEach(function (cell, i) {
        cell.setAttribute('role', 'cell');
        if (cells.length !== names.length) return;        // one cell across the table, such as "None yet"
        if (i === (id || 0)) cell.classList.add('rowid');
        else if (names[i]) cell.dataset.label = names[i];
        else cell.classList.add('rowact');
      });
    });
  }

  function editRow(row, name, edit) {
    const button = el('button', { type: 'button', class: 'row-edit', 'aria-label': 'Edit ' + name, onclick: edit });
    row.addEventListener('click', function (event) {
      if (!event.target.closest('button, input, label, a') && !window.getSelection().toString()) button.click();
    });
    return button;
  }

  function pill(text, cls) { return el('span', 'spill ' + (cls || ''), el('span', 'dot'), text); }

  function link(text, href) {
    const a = el('a', '', text);
    a.href = href; a.target = '_blank'; a.rel = 'noopener noreferrer';
    return a;
  }

  const WALK_PILL = { ok: 'on', fail: 'err', unknown: 'warn', skipped: 'idle' };
  const WALK_WORD = { ok: 'OK', fail: 'Problem', unknown: 'Cannot tell', skipped: 'Not checked' };
  const WALK_VERDICT = {
    sound: 'Sound is reaching Relay, so the problem is after its input.',
    stopped: 'Found where the sound stops.',
    unknown: 'Relay found nothing wrong along the way. Check the source.',
    off: 'Relay is not capturing.',
  };

  function noSoundWalk(host, url) {
    const out = el('div'), msg = el('div', 'note');
    const request = client({ cache: 'no-store', note: msg });
    function draw(w) {
      out.textContent = '';
      out.appendChild(el('p', '', WALK_VERDICT[w.verdict] || ''));
      const list = el('ol', 'nosound-steps');
      (w.steps || []).forEach(function (st) {
        const item = el('li', '', pill(WALK_WORD[st.state] || st.state, WALK_PILL[st.state] || ''), ' ', el('b', '', st.title),
          st.checked ? el('div', 'note', st.checked) : null,
          st.look && st.state !== 'ok' && st.state !== 'skipped' ? el('div', '', 'Next: ' + st.look) : null);
        list.appendChild(item);
      });
      out.appendChild(list);
    }
    function run() { return request('GET', url).then(function (w) { if (w) { say(msg, ''); draw(w); } }); }
    host.appendChild(button('Check now', run, { cls: 'primary', error: function (m) { say(msg, m, !!m); } }));
    host.appendChild(msg);
    host.appendChild(out);
    return { run: run };
  }

  function kv(dl, term, value) {
    if (!value) return;
    dl.appendChild(el('dt', '', term));
    dl.appendChild(el('dd', '', value));
  }

  function shown(node) {
    const panel = node.closest('[role=tabpanel]');
    const page = node.closest('.page'); // the admin's own pages are hidden without being tab panels
    return !(panel && panel.hidden) && !(page && page.hidden) && root.document.visibilityState === 'visible';
  }

  function picker(select, picks, saved, noneLabel) {
    select.textContent = '';
    const none = el('option', '', noneLabel || 'None'); none.value = ''; select.appendChild(none);
    picks.forEach(function (p) {
      const o = el('option', '', p.label); o.value = p.ref; o.dataset.name = p.name || ''; select.appendChild(o);
    });
    if (saved && !saved.ref && saved.name) {
      const o = el('option', '', saved.name + ' (not matched to Planning Center)');
      o.value = ''; o.dataset.name = saved.name; select.appendChild(o); o.selected = true;
    } else select.value = saved ? saved.ref : '';
  }

  function pickedName(select) {
    const o = select.options[select.selectedIndex];
    return o ? (o.dataset.name || '') : '';
  }


  // ---- the shared pickers (#546) -------------------------------------------------------------------------------
  const KIND_NAMES = { eth: 'Ethernet', sfp: 'SFP', sdi: 'SDI', hdmi: 'HDMI', xlr: 'XLR', trs: 'Jack', usb: 'USB', iec: 'Mains',
    dc: 'DC power', other: 'Connector', audio: 'Audio', video: 'Video', talk: 'Talk' };
  const SEND = client({ cache: 'no-store' });
  let drawer = null;
  // Pickers drawn together (a row each) share one read of a list: a read is reused for two seconds.
  const lists = {};
  function list(path) {
    const hit = lists[path], now = Date.now();
    if (hit && now - hit.at < 2000) return hit.p;
    const p = SEND('GET', path);
    lists[path] = { at: now, p: p };
    p.catch(function () { delete lists[path]; });
    return p;
  }

  function portItems(r) {
    const out = [];
    (r.gear || []).forEach(function (g) {
      g.ports.forEach(function (p) {
        out.push({ id: p.ref, kind: p.kind, group: g.name, title: p.shown, badge: KIND_NAMES[p.kind] || p.kind, missing: p.missing,
          text: g.name + ' ' + p.shown + ' ' + p.key });
      });
    });
    return out;
  }

  function channelItems(r) {
    return (r.channels || []).map(function (c) {
      const dirs = c.ends.map(function (e) { return e.direction; });
      const group = c.gear_name || (c.providers || []).join(', ') || 'Other';
      return { id: c.ref, kind: c.kind, dir: c.direction, dirs: dirs, group: group, title: c.shown, number: c.number,
        sub: c.ends.length + (c.ends.length === 1 ? ' end' : ' ends'), badge: (KIND_NAMES[c.kind] || c.kind) + ' ' + c.direction,
        missing: c.missing, text: group + ' ' + c.shown + ' ' + c.kind };
    });
  }

  function closeDrawer() {
    if (!drawer) return;
    drawer.veil.hidden = true; drawer.box.hidden = true;
    if (drawer.opener && drawer.opener.focus) drawer.opener.focus();
  }

  function ensureDrawer() {
    if (drawer) return drawer;
    const veil = el('div', 'pk-veil'), box = el('aside', 'pk-drawer');
    veil.hidden = box.hidden = true;
    box.setAttribute('role', 'dialog'); box.setAttribute('aria-modal', 'true');
    veil.onclick = closeDrawer;
    root.document.addEventListener('keydown', function (e) { if (e.key === 'Escape' && !box.hidden) closeDrawer(); });
    root.document.body.appendChild(veil); root.document.body.appendChild(box);
    drawer = { veil: veil, box: box, opener: null };
    return drawer;
  }

  function segment(label, options, value, onPick) {
    const seg = el('div', 'seg');
    seg.setAttribute('role', 'group'); seg.setAttribute('aria-label', label);
    [['', 'Any']].concat(options).forEach(function (o) {
      const b = el('button', '', o[1]); b.type = 'button';
      b.setAttribute('aria-pressed', String(o[0] === value));
      b.onclick = function () { onPick(o[0]); };
      seg.appendChild(b);
    });
    return seg;
  }

  // One browse drawer for both pickers; they differ in the items, the filters and the words.
  function browse(host, o) {
    const state = { value: o.value || null, items: [], fixed: o.fixed || {}, filter: {}, gear: '', ready: false, error: '' };
    const btn = el('button', 'pk-btn'); btn.type = 'button'; btn.disabled = !!o.disabled;
    btn.setAttribute('aria-haspopup', 'dialog');
    host.appendChild(btn);

    function current() { return state.items.filter(function (x) { return x.id === state.value; })[0]; }
    function show() {
      btn.textContent = '';
      const c = current();
      btn.appendChild(el('span', 'pk-val' + (c ? '' : ' muted'), c ? c.title : (state.error || o.empty)));
      if (c) btn.appendChild(el('span', 'badge muted', c.badge));
      btn.appendChild(el('span', 'muted', '…'));
      btn.setAttribute('aria-label', o.label + ': ' + Array.from(btn.children, child => child.textContent).join(' '));
    }
    function load() {
      return o.load().then(function (items) { state.items = items; state.ready = true; state.error = ''; show(); })
        .catch(function (e) { state.error = e.message; show(); });
    }
    function visible(q) {
      return state.items.filter(function (x) {
        const fixed = state.fixed;
        for (const k in fixed) if (fixed[k] && x[k] !== fixed[k]) return false;
        for (const k in state.filter) if (state.filter[k] && x[k] !== state.filter[k]) return false;
        return !q || x.text.toLowerCase().indexOf(q) >= 0;
      });
    }
    function open() {
      const d = ensureDrawer();
      d.opener = btn; state.gear = '';
      const q = el('input', 'sm'); q.type = 'search'; q.placeholder = 'Search everything'; q.setAttribute('aria-label', 'Search');
      const tools = el('div', 'pk-tools', q);
      const side = el('div', 'pk-side'), body = el('div', 'pk-body');
      const close = el('button', 'sm quiet', 'Close'); close.type = 'button'; close.onclick = closeDrawer;
      const clear = el('button', 'sm quiet', 'Clear choice'); clear.type = 'button';
      clear.onclick = function () { state.value = null; show(); closeDrawer(); if (o.onChange) o.onChange(null); };
      function draw() {
        tools.textContent = ''; tools.appendChild(q);
        (o.filters || []).forEach(function (f) {
          if (state.fixed[f.key]) { tools.appendChild(el('span', 'badge muted', f.label + ': ' + (KIND_NAMES[state.fixed[f.key]] || state.fixed[f.key]))); return; }
          tools.appendChild(segment(f.label, f.options, state.filter[f.key] || '', function (v) { state.filter[f.key] = v; draw(); }));
        });
        const vis = visible(q.value.trim().toLowerCase()), groups = {}, order = [];
        vis.forEach(function (x) { (groups[x.group] = groups[x.group] || (order.push(x.group), [])).push(x); });
        if (state.gear && !groups[state.gear]) state.gear = '';
        side.textContent = '';
        function gbtn(name, label, count) {
          const b = el('button', 'pk-gb', label + ' ', el('span', 'note', String(count))); b.type = 'button';
          b.setAttribute('aria-pressed', String(state.gear === name));
          b.onclick = function () { state.gear = name; draw(); };
          side.appendChild(b);
        }
        gbtn('', 'All gear', vis.length);
        order.forEach(function (g) { gbtn(g, g, groups[g].length); });
        body.textContent = '';
        const shown = state.gear ? groups[state.gear] : vis;
        if (!shown.length) body.appendChild(el('p', 'note', state.ready ? o.none : 'Loading…'));
        shown.forEach(function (x) {
          const r = el('button', 'pk-row', el('span', 'pk-ot', el('span', 'strong', x.title), el('div', 'note', x.group + (x.sub ? ' · ' + x.sub : ''))),
            x.missing ? el('span', 'badge warn', 'missing') : null, el('span', 'badge muted', x.badge));
          r.type = 'button'; r.setAttribute('aria-pressed', String(x.id === state.value));
          r.onclick = function () { state.value = x.id; show(); closeDrawer(); if (o.onChange) o.onChange(x.id, x); };
          body.appendChild(r);
        });
      }
      q.oninput = draw;
      d.box.textContent = '';
      d.box.appendChild(el('div', 'pk-dh', el('strong', '', o.title), close));
      d.box.appendChild(tools);
      d.box.appendChild(el('div', 'pk-split', side, body));
      d.box.appendChild(el('div', 'pk-df', clear, el('span', 'note', 'Names are the gear\'s own. A Relay-only name shows with the gear\'s name beside it.')));
      draw(); d.veil.hidden = d.box.hidden = false; q.focus();
      if (!state.ready) load().then(draw);
    }
    btn.onclick = open;
    show(); load();
    return { value: function () { return state.value; }, set: function (v) { state.value = v || null; show(); },
      lock: function (k) { state.fixed = Object.assign({}, state.fixed, { kind: k || '' }); if (state.value && !current()) state.value = null; show(); } };
  }

  function portPicker(host, opts) {
    const o = opts || {};
    const kinds = Object.keys(KIND_NAMES).slice(0, 10).map(function (k) { return [k, KIND_NAMES[k]]; });
    return browse(host, { label: o.label || 'Port', title: (o.label || 'Port') + ': choose a port', empty: 'Choose a port', none: 'No port matches.',
      value: o.value, disabled: o.disabled, fixed: { kind: o.kind || '' }, onChange: o.onChange, filters: [{ key: 'kind', label: 'Kind', options: kinds }],
      load: function () { return list('/api/admin/network/cables').then(portItems); } });
  }

  function channelPicker(host, opts) {
    const o = opts || {};
    return browse(host, { label: o.label || 'Channel', title: (o.label || 'Channel') + ': choose a channel', empty: o.empty || 'Choose a channel',
      none: 'No channel matches.', value: o.value, disabled: o.disabled, fixed: { kind: o.kind || '', dir: o.direction || '' }, onChange: o.onChange,
      filters: [{ key: 'kind', label: 'Kind', options: [['audio', 'Audio'], ['video', 'Video'], ['talk', 'Talk']] },
        { key: 'dir', label: 'Direction', options: [['source', 'Source'], ['destination', 'Destination']] }],
      load: function () { return list('/api/admin/network/channels').then(channelItems); } });
  }

  // ---- buildings (#1028) -----------------------------------------------------------------------------------------
  // The church's buildings come from core and nowhere else. With one building nothing here draws anything.
  function buildings() {
    return list('/api/admin/buildings');
  }

  // A building's name from its ref ("building:relay:<id>"), '' for the whole church or a building that is gone.
  function buildingName(frame, ref) {
    const b = ((frame && frame.buildings) || []).filter(function (x) { return x.ref === ref; })[0];
    return b ? b.name : '';
  }

  function buildingOptions(frame, first) {
    return first.concat(frame.buildings.map(function (b) { return [b.ref, b.name]; })).map(function (o) {
      return el('option', { value: o[0] }, o[1]);
    });
  }

  // What each module page is filtered to: '' everything, 'church' what belongs to the whole church, else a building ref.
  const picked = {};
  function filterRow(row) {
    const want = picked[row.dataset.bmod] || '';
    row.classList.toggle('bfiltered', !!want && (row.dataset.building || 'church') !== want);
  }

  // Mark a row or card as showing one piece of equipment (the object with that id in that list of the module's settings), so
  // the page's building filter can leave it out. Needs no permission to change anything.
  function buildingTag(row, module, list, id) {
    const key = module + '/' + list + '/' + id;
    row.dataset.bmod = module; row.dataset.bkey = key;
    return buildings().then(function (frame) {
      filterBar(module, frame);
      row.dataset.building = (frame.assigned || {})[key] || '';
      filterRow(row);
    }, function () {});
  }

  // Choose the building a piece of equipment is in. host: where to draw it. opts: module, list and id name the equipment, as
  // for buildingTag; the choice is shown from core and saved there, with an audit entry. label, disabled, onChange(ref, error).
  // Without them, value is shown and nothing is saved. A second call on the same host replaces the first. Draws nothing, and
  // returns null, while the church has one building or for equipment that has no id yet (not saved).
  // Handle: { select, value(), set(ref) }.
  function buildingPicker(host, opts) {
    const o = opts || {};
    return buildings().then(function (frame) {
      host.querySelectorAll(':scope > .bpick').forEach(function (old) { old.remove(); });
      const saves = !!(o.module && o.list && o.id);
      if (!frame.several || (o.module && !saves)) return null;
      let value = (saves ? (frame.assigned || {})[o.module + '/' + o.list + '/' + o.id] : o.value) || '';
      const id = 'bp-' + Math.random().toString(36).slice(2, 8);
      const select = el('select', { id: id, disabled: !!o.disabled || !can('settings.manage') }, buildingOptions(frame, [['', 'Whole church']]));
      select.value = value;
      if (select.value !== value) select.value = '';
      // Every row showing this equipment follows the choice.
      function mark() {
        if (!saves) return;
        const key = o.module + '/' + o.list + '/' + o.id;
        root.document.querySelectorAll('[data-bkey="' + key + '"]').forEach(function (row) { row.dataset.building = value; filterRow(row); });
      }
      select.addEventListener('change', function () {
        const chosen = select.value;
        const done = saves
          ? SEND('PUT', '/api/admin/buildings/equipment', { module: o.module, list: o.list, id: String(o.id), building: chosen })
          : Promise.resolve();
        done.then(function () { delete lists['/api/admin/buildings']; say(failed, '', false, { hide: true }); value = chosen; mark(); if (o.onChange) o.onChange(chosen); },
          function (e) { select.value = value; say(failed, e.message, true, { hide: true }); if (o.onChange) o.onChange(null, e); });
      });
      const failed = el('div', 'note err'); failed.hidden = true;
      host.appendChild(el('div', 'bpick', field(o.label || 'Building', select, id), failed));
      return { select: select, value: function () { return select.value; }, set: function (ref) { select.value = ref || ''; } };
    }, function () { return null; });
  }

  // The page's "show one building" control, under its heading: there while the church has several buildings.
  function filterBar(module, frame) {
    const page = root.document.getElementById('page-' + module);
    if (!page) return;
    let bar = page.querySelector('.bfbar');
    const sig = frame.several ? JSON.stringify(frame.buildings.map(function (b) { return [b.ref, b.name]; })) : '';
    if (!sig) { picked[module] = ''; if (bar) bar.remove(); return; }
    if (bar && bar.dataset.sig === sig) return;
    if (!bar) {
      bar = el('div', 'bfbar');
      const after = page.querySelector('.sub') || page.querySelector('.title');
      if (after) after.after(bar); else page.prepend(bar);
    }
    bar.dataset.sig = sig;
    bar.textContent = '';
    const id = 'bf-' + module;
    const select = el('select', { id: id }, buildingOptions(frame, [['', 'All buildings'], ['church', 'Whole church']]));
    select.value = picked[module] || '';
    if (select.value !== (picked[module] || '')) picked[module] = select.value = '';
    select.addEventListener('change', function () {
      picked[module] = select.value;
      root.document.querySelectorAll('[data-bmod="' + module + '"]').forEach(filterRow);
    });
    bar.appendChild(field('Show building', select, id));
  }

  const STATE_TEXT = { same:['ok', 'Applied by the gear'], differs: ['warn', 'Gear differs'], wanted: ['info', 'Waiting for the gear'],
    actual: ['muted', 'Set on the gear'], none: ['muted', 'No source'] };

  // A route editor's presets: save what its destinations take now, take one back, update or delete it. Core gates each
  // change on network.manage. Returns the function that draws the list; the name box stays, so a reload keeps its text.
  function presets(host, scope, destinations, fail, changed, msg) {
    const may = can('network.manage');
    const listed = el('div'), name = el('input', { type: 'text', className: 'sm', maxLength: 60 });
    host.appendChild(el('h3', '', 'Presets'));
    host.appendChild(listed);
    function send(method, path, body) {
      return SEND(method, '/api/admin/routes/salvos' + path, body).then(function (got) {
        return changed().then(function () {
          const problems = (got && got.problems) || [];
          if (problems.length) say(msg, problems.join(' '), true, { hide: true });
          return true;
        });
      }).catch(function (e) { fail(e); return false; });
    }
    function save(body) {
      return send('POST', '', Object.assign({ destinations: destinations(), scope: scope }, body));
    }
    if (may) {
      host.appendChild(el('div', 'ctl', field('New preset name', name), button('Save current routes', function () {
        return save({ name: name.value }).then(function (ok) { if (ok) name.value = ''; });
      }, 'sm')));
    }
    return function (all) {
      const mine = all.filter(function (p) { return p.scope === scope; });
      listed.textContent = '';
      if (!mine.length) { listed.appendChild(el('p', 'note', 'No presets yet.')); return; }
      mine.forEach(function (p) {
        const row = el('div', 'ctl', el('strong', 'grow', p.name));
        if (may) {
          row.appendChild(button('Take', async function () {
            if (await confirm('Take the preset "' + p.name + '"? It changes every route saved in it.')) await send('POST', '/' + p.id + '/take');
          }, 'sm primary'));
          row.appendChild(button('Update to current', async function () {
            if (await confirm('Replace the preset "' + p.name + '" with the routes shown now?')) await save({ id: p.id, name: p.name });
          }, 'sm'));
          row.appendChild(button('Delete', async function () {
            if (await confirm('Delete the preset "' + p.name + '"?', { danger: true })) await send('DELETE', '/' + p.id);
          }, 'sm danger'));
        }
        listed.appendChild(row);
      });
    };
  }

  function routeEditor(host, opts) {
    const o = opts || {};
    const box = el('div', 'tablescroll'), msg = el('div', 'note err'); msg.hidden = true;
    host.appendChild(box); host.appendChild(msg);
    function fail(e) { say(msg, e.message, true, { hide: true }); }
    let shownDests = [];   // the destinations in the table: what a preset saves
    const saved = o.presets ? presets(host, o.presets, function () { return shownDests; }, fail,
      function () { if (o.onChange) o.onChange(); return load(); }, msg) : null;
    function change(path, body) {
      return SEND('POST', path, body).then(function () { if (o.onChange) o.onChange(); return load(); }).catch(fail);
    }
    function draw(chans, routes) {
      const byDest = {}; routes.forEach(function (r) { byDest[r.destination] = r; });
      const kind = o.kind || '', may = can('network.manage') || (!!o.perm && can(o.perm));
      // A channel counts here by its own ends: an end of this direction, on this module and gear, that is reported now.
      function has(c, dir, scoped) {
        return c.ends.some(function (e) {
          return e.direction === dir && !e.missing && (!scoped || ((!o.provider || e.provider === o.provider) && (o.gear == null || e.gear === o.gear)));
        });
      }
      const live = function (c) { return !c.missing && (!kind || c.kind === kind); };
      const srcs = chans.filter(function (c) { return live(c) && has(c, 'source', !o.anySource) && (!o.source || o.source(c)); });
      const dests = chans.filter(function (c) { return live(c) && has(c, 'destination', true) && (!o.destination || o.destination(c)); });
      shownDests = dests.map(function (d) { return d.ref; });
      box.textContent = '';
      if (!dests.length) { box.appendChild(el('p', 'note', o.empty || 'Nothing to route yet: a module has to report a source and a destination.')); return; }
      if (!srcs.length) { box.appendChild(el('p', 'note', 'No source to route from yet.')); }
      const head = el('tr', '', el('th', '', 'Destination'));
      srcs.forEach(function (s) { head.appendChild(el('th', 'pk-xh', el('span', '', s.shown), s.gear_name !== s.shown ? el('small', '', s.gear_name) : null)); });
      head.appendChild(el('th', '', 'State'));
      const body = el('tbody');
      dests.forEach(function (d) {
        const v = byDest[d.ref] || { sources: [], state: 'none', gain: false };
        const row = el('tr', '', el('td', '', el('div', 'strong', d.shown), d.gear_name !== d.shown ? el('div', 'note', d.gear_name) : null,
          o.extra ? o.extra(d) : null));
        srcs.forEach(function (s) {
          const on = v.sources.filter(function (x) { return x.ref === s.ref; })[0];
          const b = el('button', 'pk-x' + (on ? ' on' : '')); b.type = 'button';
          b.setAttribute('aria-pressed', String(!!on)); b.setAttribute('aria-label', s.shown + ' to ' + d.shown);
          b.disabled = !may;
          b.onclick = function () { change(on ? '/api/admin/routes/clear' : '/api/admin/routes', { destination: d.ref, source: s.ref }); };
          const cell = el('td', 'pk-xc', b);
          if (on && v.gain) {
            const g = el('input', 'sm pk-g'); g.type = 'number'; g.value = on.gain_db === null || on.gain_db === undefined ? 0 : on.gain_db;
            g.setAttribute('aria-label', 'Gain in dB for ' + s.shown); g.disabled = !may;
            g.onchange = function () { change('/api/admin/routes', { destination: d.ref, source: s.ref, gain_db: Number(g.value) }); };
            cell.appendChild(g);
          }
          row.appendChild(cell);
        });
        const st = STATE_TEXT[v.state] || STATE_TEXT.none;
        row.appendChild(el('td', '', el('span', 'badge ' + st[0], st[1]),
          v.state === 'differs' ? el('div', 'note', 'Gear: ' + ((v.actual || []).map(function (a) { return a.name; }).join(', ') || 'nothing')) : null));
        body.appendChild(row);
      });
      box.appendChild(el('table', 'pk-mx', el('thead', '', head), body));
    }
    function load() {
      return Promise.all([SEND('GET', '/api/admin/network/channels'), SEND('GET', '/api/admin/routes' + (o.provider ? '?provider=' + encodeURIComponent(o.provider) : ''))])
        .then(function (r) {
          say(msg, '', false, { hide: true });
          draw(r[0].channels || [], r[1].routes || []);
          if (saved) saved(r[1].salvos || []);
        }).catch(fail);
    }
    load();
    return { reload: load };
  }

  // Task panels stay mounted so fields, permission checks and device updates
  // keep their original owners. Never reuse a nested control's hidden flag.
  let taskId = 0;
  function taskTabs(host) {
    const items = Array.from(host.querySelectorAll(':scope > [data-task]'));
    if (items.length < 2) return;
    const bar = el('div', 'tabs task-tabs');
    bar.setAttribute('role', 'tablist');
    const title = host.closest('.page').querySelector('.title');
    bar.setAttribute('aria-label', title ? title.textContent.trim() : 'Tasks');
    items[0].before(bar);
    const groups = new Map();
    const observer = new MutationObserver(refresh);
    for (const item of items) {
      const label = item.dataset.task;
      const heading = item.querySelector(':scope > h3:first-child');
      if (heading && !heading.children.length && heading.textContent.trim() === label) heading.classList.add('task-title');
      if (!groups.has(label)) {
        // Static task panels can own hidden. Live sections keep their own visibility
        // (permissions, selected equipment, connection state) inside a separate panel.
        const panel = host.hasAttribute('data-tasks') ? item : el('div', 'task-panel');
        if (panel !== item) item.before(panel);
        if (!panel.id) panel.id = 'task-panel-' + (++taskId);
        const tab = el('button', { type: 'button', id: panel.id + '-tab' }, label);
        tab.setAttribute('role', 'tab');
        tab.setAttribute('aria-controls', panel.id);
        panel.setAttribute('role', 'tabpanel');
        panel.setAttribute('aria-labelledby', tab.id);
        panel.tabIndex = 0;
        const group = { panel, tab, members: [] };
        groups.set(label, group);
        tab.onclick = function () { select(group); };
        panel.addEventListener('invalid', function () { select(group); }, true);
        panel.addEventListener('relay:reveal', function () { select(group); });
      }
      const group = groups.get(label);
      group.members.push(item);
      if (item !== group.panel) {
        group.panel.appendChild(item);
        observer.observe(item, { attributes: true, attributeFilter: ['hidden'] });
      }
    }
    const ordered = Array.from(groups.values());
    const first = ordered.findIndex(g => g.members.some(m => m.hasAttribute('data-task-first')));
    if (first > 0) ordered.unshift(ordered.splice(first, 1)[0]);
    ordered.forEach(g => bar.appendChild(g.tab));
    let current;
    function select(active) {
      current = active;
      for (const group of ordered) {
        const selected = group === active;
        group.tab.setAttribute('aria-selected', String(selected));
        group.tab.tabIndex = selected ? 0 : -1;
        group.panel.hidden = !selected;
        if (selected) {
          for (const member of group.members) {
            if (member.tagName === 'DETAILS') member.open = true;
          }
        }
      }
    }
    function refresh() {
      for (const group of ordered) {
        const visible = group.members.filter(m => m === group.panel || !m.hidden);
        group.tab.hidden = !visible.length;
        if (group.panel !== group.members[0]) group.panel.classList.toggle('task-pair', visible.length === 2);
      }
      const available = ordered.filter(g => !g.tab.hidden);
      bar.hidden = available.length < 2;
      if (!current || current.tab.hidden) select(available[0]);
    }
    bar.onkeydown = function (event) {
      const available = ordered.filter(g => !g.tab.hidden);
      const index = available.indexOf(current);
      const count = available.length;
      const next = { ArrowLeft: (index + count - 1) % count, ArrowRight: (index + 1) % count, Home: 0, End: count - 1 };
      if (!Object.hasOwn(next, event.key)) return;
      event.preventDefault();
      select(available[next[event.key]]);
      current.tab.focus();
    };
    refresh();
  }

  // "Test against my gear": runs one device's guided check (#936), lists each step's result and offers the report,
  // already scrubbed by the server, as a file. `channels` ([{value, label}]) offers a write check on a chosen
  // channel, which runs only once the operator confirms it.
  const BENCH_PILL = { pass: 'on', fail: 'err', unexpected: 'warn', check: 'warn', skipped: 'idle' };
  function bench(url, opts) {
    const o = opts || {};
    const error = el('div', 'note err');
    error.hidden = true;
    const capture = el('input', { type: 'checkbox' });
    const watch = el('input', { type: 'number', min: '0', max: '20', value: '5', className: 'sm' });
    const pick = o.channels ? el('select', '', el('option', { value: '', text: 'No write check' }),
      o.channels.map(function (c) { return el('option', { value: c.value, text: c.label }); })) : null;
    const results = el('div');
    results.setAttribute('role', 'status');
    async function run() {
      const body = { capture: capture.checked, watch: Math.max(0, Math.min(20, parseInt(watch.value, 10) || 0)) };
      if (pick && pick.value) {
        const name = pick.options[pick.selectedIndex].text;
        if (!(await confirm('The test mutes ' + name + ' for a moment and then puts it back. Use a channel that is not '
          + 'on air. A desk that cannot be asked ends unmuted unless Relay knew it was muted. Continue?'))) return;
        body.strip = pick.value;
        body.confirm = true;
      }
      results.replaceChildren(el('p', 'note', 'Testing. Move a fader or press a mute on the device now.'));
      let report;
      try { report = await api('POST', url, body); } catch (e) { results.replaceChildren(); throw e; }
      results.replaceChildren.apply(results, report.steps.map(function (s) {
        return el('div', 'ctl', pill(s.result, BENCH_PILL[s.result]), el('span', '', s.label), el('span', 'muted', s.detail));
      }));
      results.appendChild(button('Download report', function () {
        const link = el('a', { download: 'relay-' + report.module + '-test.json' });
        link.href = root.URL.createObjectURL(new root.Blob([JSON.stringify(report, null, 2)], { type: 'application/json' }));
        link.click();
        root.URL.revokeObjectURL(link.href);
      }, 'sm'));
    }
    const box = el('details', 'sect', el('summary', '', 'Test against my gear'),
      el('p', 'note', 'Checks this device step by step on a connection of its own. Nothing is changed'
        + (pick ? ' unless you pick a test channel.' : '.')),
      el('label', '', capture, ' Include the protocol trace, with names and addresses removed'),
      field('Seconds to watch for a change made on the device', watch));
    if (pick) box.appendChild(field('Test channel', pick));
    box.appendChild(el('div', 'ctl', button('Run test', run, { error: note(error) })));
    add(box, [error, results]);
    return box;
  }

  // The rack planner and network map share the catalogs of enabled modules.
  const deviceCatalogs = new Map();
  function deviceFace(...models) {
    for (const model of models) {
      if (!model) continue;
      for (const catalog of deviceCatalogs.values()) {
        const img = catalog.face(model);
        if (img) return img;
      }
    }
    return null;
  }

  function deviceModels() {
    return Array.from(deviceCatalogs.values(), catalog => catalog.names).flat().sort();
  }

  // Only catalog entries can become image paths. Controller strings are lookup
  // keys, never file names. An unknown model keeps the normal live schematic.
  function deviceArt(moduleId, names, aliases, clean = name => name) {
    const normal = name => String(name || '').toLowerCase().replace(/[^a-z0-9]/g, '');
    const index = new Map();
    const entries = names.trim().split(/\s*\n\s*/).map(name => {
      const file = name.replaceAll(' ', '-').replaceAll('/', '');
      const entry = { name, src: '/static/modules/' + moduleId + '/' + file + '.svg', key: normal(name) };
      index.set(entry.key, entry);
      return entry;
    });
    for (const [alias, name] of Object.entries(aliases)) {
      const entry = index.get(normal(name));
      if (entry) index.set(normal(alias), entry);
    }
    function image(entry) {
      const img = el('img', { className: 'device-art', alt: entry.name, decoding: 'async', loading: 'lazy', draggable: false, src: entry.src });
      img.onerror = function () { img.hidden = true; };
      return img;
    }
    function face(...models) {
      for (const model of models) {
        if (!model) continue;
        const entry = index.get(normal(model)) || index.get(normal(clean(String(model))));
        if (entry) return image(entry);
      }
      return null;
    }
    function attach(container, ...models) {
      const img = face(...models);
      if (img) container.appendChild(img);
    }
    deviceCatalogs.set(moduleId, { face, names: entries.map(entry => entry.name) });
    function gallery(container) {
      if (!container) return;
      const search = el('input', { type: 'search', placeholder: 'Find a model', maxLength: 100 });
      search.setAttribute('aria-label', 'Find a model');
      const count = el('span', 'muted');
      count.setAttribute('role', 'status');
      const grid = el('div', 'device-gallery');
      const more = el('button', { type: 'button', text: 'Show more models' });
      let results, shown;
      function appendBatch() {
        for (const entry of results.slice(shown, shown + 18)) {
          const link = el('a', { href: entry.src, target: '_blank', rel: 'noopener' });
          const img = image(entry);
          img.alt = '';
          link.append(img, el('span', '', entry.name));
          grid.appendChild(link);
          shown++;
        }
        count.textContent = shown + ' of ' + results.length + ' models';
        more.hidden = shown >= results.length;
      }
      function filter() {
        const query = normal(search.value);
        const exact = index.get(query);
        results = entries.filter(entry => entry !== exact && entry.key.includes(query));
        if (exact) results.unshift(exact);
        shown = 0;
        grid.replaceChildren();
        appendBatch();
      }
      search.oninput = filter;
      more.onclick = appendBatch;
      container.replaceChildren(el('div', 'ctl', search, count), grid, more);
      filter();
    }
    return { attach, face, gallery };
  }

  root.relayUI = { deviceFace, deviceModels, deviceArt: deviceArt, taskTabs: taskTabs, can: can, api: api, client: client, el: el, say: say, confirm: confirm, ask: ask, stream: stream,
    button: button, buttons: buttons, note: note, field: field, fieldError: fieldError, stackRows: stackRows, editRow: editRow, pill: pill, link: link, bench: bench, noSoundWalk: noSoundWalk, kv: kv, shown: shown,
    picker: picker, pickedName: pickedName,
    portPicker: portPicker, channelPicker: channelPicker, routeEditor: routeEditor,
    buildings: buildings, buildingName: buildingName, buildingPicker: buildingPicker,
    buildingTag: buildingTag };
})(typeof window !== 'undefined' ? window : globalThis);
