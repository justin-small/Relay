/* The AI models page (#495): each AI task's provider (the Vercel AI Gateway, OpenRouter or OpenAI key) and model,
   picked from the provider's own model list with each model's price, free models first. Live transcription picks a
   transcription backend instead, because a module can add its own. Every change goes through the server, which
   normalises it; switching translation moves only the translator, so captions keep running. Everything from the
   server is set as text. */
(function () {
  const $ = function (id) { return document.getElementById(id); };
  const page = $('page-aimodels');
  if (!page) return;

  const h = relayUI.el;
  const request = relayUI.client({ cache: 'no-store', status: true, session: true });
  const showError = relayUI.note('aiError');
  const PROVIDERS = [['vercel', 'Vercel AI Gateway'], ['openrouter', 'OpenRouter'], ['openai', 'OpenAI key']];
  let state = null;
  let models = [];             // Vercel's list
  let openrouterModels = [];   // OpenRouter's; empty until its key is saved
  let drawn = {};   // card id -> the card and the saved values it shows: only a card whose values change is redrawn
  let timer = 0;

  /* A model <select>: the free ones, then the priced ones, then the ones listed with no price. The saved id is
     always offered, so a model no longer listed still shows what is saved. */
  function modelSelect(list, saved, strip) {
    const sel = h('select');
    const groups = [['Free', function (m) { return m.free; }],
                    ['Priced', function (m) { return !m.free && m.price !== 'price not listed'; }],
                    ['No price listed', function (m) { return !m.free && m.price === 'price not listed'; }]];
    let found = false;
    groups.forEach(function (g) {
      const picks = list.filter(g[1]);
      if (!picks.length) return;
      const og = h('optgroup', { label: g[0] });
      picks.forEach(function (m) {
        const id = strip ? m.id.slice(strip.length) : m.id;
        if (id === saved) found = true;
        og.appendChild(h('option', { value: id, text: m.name + ' (' + id + ') · ' + m.price }));
      });
      sel.appendChild(og);
    });
    if (!found && saved) sel.insertBefore(h('option', { value: saved, text: saved + ' (saved)' }), sel.firstChild);
    sel.value = saved;
    return sel;
  }

  function ofType(type, filter, list) {
    return (list || models).filter(function (m) { return m.type === type && (!filter || filter(m)); });
  }
  function openaiOnly(m) { return m.id.indexOf('openai/') === 0; }

  function providerSelect(value) {
    const sel = h('select');
    PROVIDERS.forEach(function (p) {
      const missing = !state.keys[p[0]];
      sel.appendChild(h('option', { value: p[0], text: p[1] + (missing ? ' (key not set)' : '') }));
    });
    sel.value = value;
    return sel;
  }

  async function save(body, id) {
    showError('');
    try {
      await request('POST', '/api/admin/config', body);
      delete drawn[id];                // show what the server kept
      await load(false);
      if (drawn[id]) relayUI.say(drawn[id].card.said, 'Saved.', false, { ms: 2500 });
    } catch (e) { showError(e.message); }
  }

  function running(t) {
    if (t.warning) return h('p', 'note warn', t.warning);
    if (!t.has_key) return h('p', 'note err', 'No key is saved for this provider, so this task cannot run.');
    const names = { vercel: 'the Vercel AI Gateway', openrouter: 'OpenRouter', openai: 'the OpenAI key' };
    return h('p', 'note', 'Runs on ' + names[t.running_provider] + ' with ' + t.running_model + '.');
  }

  function taskCard(t) {
    const prov = providerSelect(t.provider);
    const vModel = modelSelect(ofType(t.kind), t.model, '');
    const rModel = modelSelect(ofType(t.kind, null, openrouterModels), t.openrouter_model, '');
    const oModel = modelSelect(ofType(t.kind, openaiOnly), t.openai_model, 'openai/');
    const vField = relayUI.field('Model through Vercel', vModel);
    const rField = relayUI.field('Model through OpenRouter', rModel);
    const oField = relayUI.field('Model through the OpenAI key', oModel);
    const said = h('span', 'note');
    function shown() {
      vField.hidden = prov.value !== 'vercel';
      rField.hidden = prov.value !== 'openrouter';
      oField.hidden = prov.value !== 'openai';
    }
    prov.addEventListener('change', shown);
    shown();
    const body = { ai: { tasks: {} } };
    const btn = relayUI.button('Save', function () {
      body.ai.tasks[t.id] = { provider: prov.value, model: vModel.value, openrouter_model: rModel.value,
        openai_model: oModel.value };
      return save(body, t.id);
    }, 'primary');
    return { said: said, node: h('section', '', h('h3', '', t.label), h('p', 'note', t.note),
      h('div', 'row', relayUI.field('Provider', prov), vField, rField, oField), running(t), h('div', 'ctl', btn, said)) };
  }

  function megabytes(bytes) { return Math.round(bytes / 1e6) + ' MB'; }

  /* The offline model: which one, whether it is downloaded, and whether it takes over when the service is unreachable. */
  function offlineFields(x) {
    let off = x.offline;
    const model = h('select');
    off.models.forEach(function (m) {
      model.appendChild(h('option', { value: m.id, text: m.label + (m.installed ? ' · downloaded' : ' · ' + megabytes(m.size)) }));
    });
    model.value = x.offline_model;
    const fallback = h('input', { type: 'checkbox', checked: x.offline_fallback });
    const after = h('input', { type: 'number', min: 5, max: 120, value: x.offline_after_s });
    const said = h('span', 'note');
    function chosen() { return off.models.find(function (m) { return m.id === model.value; }); }
    const get = relayUI.button('Download', async function () {
      showError('');
      try {
        await request('POST', '/api/admin/ai/offline', { model: model.value });
        await load(false);
      } catch (e) { showError(e.message); }
    });
    function shown() {
      const m = chosen();
      get.hidden = !off.supported || !m || (m.installed && off.speakers) || !!off.downloading;
    }
    model.addEventListener('change', shown);
    const status = h('p');
    // A download's progress changes only these; the choices above stay as they are on screen.
    function update(next) {
      off = next;
      Array.from(model.children).forEach(function (o, i) {
        const m = off.models[i];
        if (m) o.textContent = m.label + (m.installed ? ' · downloaded' : ' · ' + megabytes(m.size));
      });
      let text = '';
      clearTimeout(timer);
      if (!off.supported) text = 'Offline captions are not available for this kind of computer.';
      else if (off.downloading) {
        const m = off.models.find(function (each) { return each.id === off.downloading; });
        text = m && m.installed
          ? 'Downloading speaker labels: ' + megabytes(off.downloaded) + ' of ' + megabytes(off.speakers_size) + '.'
          : 'Downloading: ' + megabytes(off.downloaded) + ' of ' + megabytes(m ? m.size : 0) + '.';
        timer = setTimeout(function () { if (!page.hidden) load(false); }, 2000);
      } else {
        text = off.error || 'Download while the internet is working. Offline captions need no key.';
        if (!off.error && !off.speakers) text += ' Download also gets speaker labels for Talkback (' + megabytes(off.speakers_size) + ').';
      }
      status.className = off.error && !off.downloading ? 'note err' : 'note';
      status.textContent = text;
      shown();
    }
    update(off);
    return {
      update: update,
      body: function () {
        return { offline_model: model.value, offline_fallback: fallback.checked, offline_after_s: Number(after.value) };
      },
      nodes: [h('h4', '', 'Offline'), h('div', 'row', relayUI.field('Offline model', model),
        h('label', 'check', fallback, ' Switch to it when the service cannot be reached'),
        relayUI.field('After this many seconds', after)),
      status, h('div', 'ctl', get, said)]
    };
  }

  function transcriptionCard(x) {
    const backend = h('select');
    const offline = offlineFields(x);
    x.backends.forEach(function (b) {
      const price = b.price_per_hour == null ? '' : ' · $' + b.price_per_hour.toFixed(2) + ' per hour';
      backend.appendChild(h('option', { value: b.id, text: b.label + price + (b.available ? '' : ' (key not set)') }));
    });
    backend.value = x.backend;
    const streaming = ofType('transcription', function (m) { return m.streaming; });
    const scribe = modelSelect(streaming, x.scribe_model, '');
    const oModel = modelSelect(ofType('transcription', openaiOnly), x.openai_model, 'openai/');
    const sField = relayUI.field('Model through Vercel', scribe);
    const oField = relayUI.field('Model through the OpenAI key', oModel);
    function shown() { sField.hidden = backend.value !== 'scribe'; oField.hidden = backend.value !== 'openai'; }
    backend.addEventListener('change', shown);
    shown();
    const said = h('span', 'note');
    const btn = relayUI.button('Save', function () {
      const realtime = { backend: backend.value, scribe_model: scribe.value, transcribe_model: oModel.value };
      return save({ realtime: Object.assign(realtime, offline.body()) }, 'transcription');
    }, 'primary');
    const status = x.warning ? h('p', 'note warn', x.warning)
      : h('p', 'note', 'Saving restarts the live captions, which takes a second or two.');
    return { said: said, offline: offline, node: h('div', '', h('div', 'row', relayUI.field('Who transcribes', backend), sField, oField), offline.nodes,
      status, h('div', 'ctl', btn, said)) };
  }

  /* The card for `id`, kept while the values it shows are the same. */
  function card(id, values, make) {
    const key = JSON.stringify([state.keys, models, openrouterModels, values]);
    if (!drawn[id] || drawn[id].key !== key) drawn[id] = { key: key, card: make() };
    return drawn[id].card;
  }

  function place(box, nodes) {
    const same = box.children.length === nodes.length && nodes.every(function (n, i) { return box.children[i] === n; });
    if (!same) box.replaceChildren.apply(box, nodes);   // moving a card would take the focus from the control in it
  }

  function render() {
    const x = state.transcription;
    const values = Object.assign({}, x, { offline: x.offline.supported });
    const transcription = card('transcription', values, function () { return transcriptionCard(x); });
    transcription.offline.update(x.offline);
    place($('aiTranscription'), [transcription.node]);
    place($('aiTasks'), state.tasks.map(function (t) { return card(t.id, t, function () { return taskCard(t); }).node; }));
  }

  function listNote(whose, list, error) {
    const free = list.filter(function (m) { return m.free; }).length;
    return error || (list.length + ' models from ' + whose + '\'s list, ' + free + ' of them free. Prices are ' +
      whose + '\'s and are read once an hour.');
  }

  async function load(refresh) {
    try {
      const got = await Promise.all([request('GET', '/api/admin/ai'),
        request('GET', '/api/admin/ai/models' + (refresh ? '?refresh=1' : ''))]);
      state = got[0];
      models = got[1].models || [];
      const openrouter = got[1].openrouter;   // null until its key is saved
      openrouterModels = (openrouter && openrouter.models) || [];
      $('aiCatalogue').textContent = [listNote('Vercel', models, got[1].error),
        openrouter ? listNote('OpenRouter', openrouterModels, openrouter.error) : ''].filter(Boolean).join(' ');
      render();
    } catch (e) { showError(e.message); }
  }

  page.addEventListener('relay:tab', function () { load(false); });
  if (!page.hidden) load(false);
})();
