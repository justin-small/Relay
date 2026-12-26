/* The Command Center admin page (#494): the chat, what waits for a yes, which tools are on and the pipelines. Loaded by
   admin.html only while the module is on. Everything from a model or from the gear is shown as text, never as markup. */
(function () {
  const R = window.RelayAdmin;
  if (!R || !document.getElementById('page-commandcenter')) return;
  const $ = R.$;
  const can = relayUI.can;
  const send = relayUI.api;
  const el = relayUI.el;
  const showError = relayUI.note($('ccErr'));
  const button = relayUI.buttons(showError);

  const BASE = '/api/admin/mcp';
  const GROUPS = { desk: 'Sound desks', rf: 'Wireless mics', stream: 'YouTube', obs: 'OBS', reaper: 'REAPER',
    propresenter: 'ProPresenter', blackmagic: 'Blackmagic', ndi: 'NDI', dante: 'Dante', captions: 'Captions' };
  let state = null;
  let conversation = null;
  let busy = false;
  let steps = [];
  let answers = {};

  const endpoint = window.location.origin + '/api/mcp';
  $('ccEndpoint').textContent = endpoint;
  $('ccCommand').textContent = 'claude mcp add --transport http relay ' + endpoint + ' --header "Authorization: Bearer <your key>"';

  function detail(entry) {
    if (entry.state === null || entry.state === undefined) return null;
    return el('details', '', el('summary', '', 'What it reads now'), el('pre', '', JSON.stringify(entry.state, null, 1)));
  }

  function line(entry) {
    if (entry.kind === 'call') {
      return el('div', 'cc-line call' + (entry.ok ? '' : ' bad'), el('div', '', entry.text), el('div', 'note', entry.result), detail(entry));
    }
    return el('div', 'cc-line ' + entry.kind, entry.text);
  }

  function ask(call) {
    const row = el('div', 'cc-ask', el('span', '', call.words));
    const choose = function (yes) {
      return async function () {
        answers[call.call] = yes;
        row.replaceChildren(el('span', '', call.words), el('span', 'note', yes ? 'Yes' : 'No'));
        if (conversation.pending.every(function (p) { return p.call in answers; })) await turn('/chat/confirm', { answers: answers });
      };
    };
    row.append(button('Yes', choose(true), 'primary sm'), button('No', choose(false), 'sm'));
    return row;
  }

  function drawChat() {
    const log = conversation ? conversation.log : [];
    $('ccLog').replaceChildren.apply($('ccLog'), log.map(line));
    $('ccLog').scrollTop = $('ccLog').scrollHeight;
    answers = {};
    const ready = !!(state && state.ai.ready);
    // With no key nothing can be sent or answered: earlier conversations can still be read and deleted.
    const pending = conversation && ready ? conversation.pending : [];
    $('ccPending').replaceChildren.apply($('ccPending'), pending.map(ask));
    $('ccSend').disabled = busy || pending.length > 0;
    $('ccCompose').hidden = $('ccNew').hidden = !ready;
    $('ccTalk').hidden = !ready && !(state && state.conversations.length);
    $('ccForget').hidden = !(conversation && conversation.id);
  }

  function drawConversations() {
    const options = [el('option', { value: '' }, 'New conversation')].concat((state.conversations || []).map(function (c) {
      return el('option', { value: String(c.id) }, c.title);
    }));
    $('ccConversation').replaceChildren.apply($('ccConversation'), options);
    $('ccConversation').value = conversation && conversation.id ? String(conversation.id) : '';
  }

  function drawApprovals(list) {
    $('ccWaiting').hidden = !list.length;
    $('ccApprovals').replaceChildren.apply($('ccApprovals'), list.map(function (a) {
      const answer = function (yes) {
        return async function () { drawApprovals((await send('POST', BASE + '/approvals/' + a.id, { allow: yes })).approvals); };
      };
      return el('div', 'cc-ask', el('span', '', a.words + ' (' + a.client + ', as ' + a.name + ')'),
        button('Yes', answer(true), 'primary sm'), button('No', answer(false), 'sm'));
    }));
  }

  function toolRow(t, off) {
    const box = el('input', { type: 'checkbox', checked: t.on, disabled: !state.manage });
    box.addEventListener('change', async function () {
      showError('');
      if (box.checked) off.delete(t.id); else off.add(t.id);
      try { show(await send('PUT', BASE + '/tools', { disabled: Array.from(off) })); } catch (e) { showError(e.message); }
    });
    return el('div', 'cc-tool', el('label', 'check', box, ' ', el('code', '', t.name)),
      relayUI.pill(t.reads_only ? 'Reads' : (t.risk === 'confirm' ? 'Asks first' : 'Runs'), t.risk === 'confirm' ? 'warn' : 'on'),
      el('span', 'note', t.label + (t.mine ? '' : ' (not for your role)') + (t.available ? '' : ' (not available now)')));
  }

  function drawTools() {
    const find = $('ccFind').value.trim().toLowerCase();
    const off = new Set(state.tools.filter(function (t) { return !t.on; }).map(function (t) { return t.id; }));
    const groups = new Map();
    state.tools.forEach(function (t) {
      if (find && (t.name + ' ' + t.label + ' ' + t.description).toLowerCase().indexOf(find) < 0) return;
      if (!groups.has(t.group)) groups.set(t.group, []);
      groups.get(t.group).push(t);
    });
    const open = new Set(Array.from($('ccTools').querySelectorAll('details[open]')).map(function (d) { return d.dataset.group; }));
    $('ccTools').replaceChildren.apply($('ccTools'), Array.from(groups.keys()).sort().map(function (g) {
      const d = el('details', '', el('summary', '', (GROUPS[g] || g.replace(/_/g, ' ')) + ' (' + groups.get(g).length + ')'),
        groups.get(g).map(function (t) { return toolRow(t, off); }));
      d.dataset.group = g;
      d.open = !!find || open.has(g);
      return d;
    }));
  }

  function argument(step, arg) {
    const id = 'ccArg' + steps.indexOf(step) + arg.name;
    let control;
    if (arg.choices.length) {
      control = el('select', '', el('option', { value: '' }, arg.required ? 'Choose' : 'None'),
        arg.choices.map(function (c) { return el('option', { value: c[0] }, c[1] || c[0]); }));
    } else {
      control = el('input', { maxLength: 500, placeholder: arg.about });
    }
    control.value = step.args[arg.name] === undefined ? '' : String(step.args[arg.name]);
    control.addEventListener('input', function () {
      if (control.value === '') delete step.args[arg.name];
      else step.args[arg.name] = arg.list ? control.value.split(',').map(function (s) { return s.trim(); }).filter(Boolean) : control.value;
    });
    return relayUI.field(arg.name.replace(/_/g, ' ') + (arg.required ? '' : ' (optional)'), control, id);
  }

  function drawSteps() {
    $('ccSteps').replaceChildren.apply($('ccSteps'), steps.map(function (step, i) {
      const pick = el('select', { ariaLabel: 'Tool of step ' + (i + 1) }, el('option', { value: '' }, 'Choose a tool'),
        state.tools.filter(function (t) { return t.on; }).map(function (t) { return el('option', { value: t.id }, t.name + ': ' + t.label); }));
      pick.value = step.command;
      pick.addEventListener('change', function () { step.command = pick.value; step.args = {}; drawSteps(); });
      const tool = state.tools.find(function (t) { return t.id === step.command; });
      return el('li', '', pick, el('div', 'row', tool ? tool.args.map(function (a) { return argument(step, a); }) : null),
        button('Remove step', function () { steps.splice(i, 1); drawSteps(); }, 'quiet sm'));
    }));
  }

  let editing = null;   // the id of the pipeline in the editor, so a rename replaces it and a new name never overwrites one

  function edit(pipeline) {
    editing = pipeline ? pipeline.id : null;
    $('ccName').value = pipeline ? pipeline.name : '';
    $('ccAbout').value = pipeline ? pipeline.description : '';
    steps = pipeline ? JSON.parse(JSON.stringify(pipeline.steps)) : [];
    drawSteps();
  }

  async function savePipelines(list) {
    show(await send('PUT', BASE + '/pipelines', { pipelines: list }));
  }

  function drawPipelines() {
    $('ccEditor').hidden = !state.manage || !can('mcp.manage');
    $('ccPipelines').replaceChildren.apply($('ccPipelines'), state.pipelines.map(function (p) {
      return el('div', 'cc-tool', el('code', '', p.tool || 'pipeline-' + p.id),
        el('span', 'note', p.name + ': ' + p.steps.map(function (s) { return s.command; }).join(', then ') + (p.available ? '' : ' (a step is not available)')),
        state.manage ? [button('Edit', function () { edit(p); }, 'sm'),
          button('Delete', async function () {
            if (!await relayUI.confirm('Delete the pipeline ' + p.name + '?', { danger: true })) return;
            await savePipelines(state.pipelines.filter(function (q) { return q.id !== p.id; }));
          }, 'sm danger')] : null);
    }));
  }

  function show(s) {
    state = s;
    $('ccRehearsal').hidden = !s.rehearsal;
    if (s.ai.ready) $('ccModel').textContent = 'Model: ' + s.ai.model + (s.ai.warning ? '. ' + s.ai.warning : '');
    else {
      $('ccModel').replaceChildren(el('span', '', 'The chat needs a Vercel AI Gateway key, or one for the provider picked on the AI models page. '), can('credentials.manage')
        ? el('a', { href: '#credentials' }, 'Save one on the Credentials page') : el('span', '', 'Ask an Owner to save one on the Credentials page.'));
    }
    drawApprovals(s.approvals);
    drawConversations();
    drawChat();
    drawTools();
    drawPipelines();
    drawSteps();
  }

  async function refresh() {
    try { show(await send('GET', BASE)); } catch (e) { showError(e.message); }
  }

  async function turn(path, body) {
    showError('');
    busy = true;
    $('ccSend').disabled = true;
    try {
      conversation = await send('POST', BASE + path, Object.assign({ conversation: conversation && conversation.id }, body));
      if (path === '/chat') $('ccSay').value = '';
    } catch (e) { showError(e.message); }
    busy = false;
    await refresh();
  }

  $('ccSend').addEventListener('click', function () {
    const message = $('ccSay').value.trim();
    if (message) turn('/chat', { message: message });
  });
  $('ccSay').addEventListener('keydown', function (e) {
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); $('ccSend').click(); }
  });
  $('ccNew').addEventListener('click', function () { conversation = null; drawConversations(); drawChat(); $('ccSay').focus(); });
  $('ccConversation').addEventListener('change', async function () {
    showError('');
    const id = $('ccConversation').value;
    try { conversation = id ? await send('GET', BASE + '/conversations/' + id) : null; } catch (e) { showError(e.message); }
    drawChat();
  });
  $('ccForget').addEventListener('click', async function () {
    if (!conversation || !await relayUI.confirm('Delete this conversation?', { danger: true })) return;
    try {
      const s = await send('DELETE', BASE + '/conversations/' + conversation.id);
      conversation = null;
      show(s);
    } catch (e) { showError(e.message); }
  });
  $('ccFind').addEventListener('input', function () { if (state) drawTools(); });
  $('ccAddStep').addEventListener('click', function () { if (steps.length < 20) { steps.push({ command: '', args: {} }); drawSteps(); } });
  $('ccSavePipeline').addEventListener('click', async function () {
    showError('');
    const name = $('ccName').value.trim();
    const kept = steps.filter(function (s) { return s.command; });
    if (!name || !kept.length) { showError('Give the pipeline a name and at least one step.'); return; }
    try {
      await savePipelines(state.pipelines.filter(function (p) { return p.id !== editing; })
        .concat([{ name: name, description: $('ccAbout').value, steps: kept }]));
      edit(null);
    } catch (e) { showError(e.message); }
  });

  refresh();
  // Back from saving a key, the chat is offered without a reload.
  $('page-commandcenter').addEventListener('relay:tab', function () { if (state && !state.ai.ready) refresh(); });
  // Calls from AI apps wait at most a minute, so look often while the page is in front.
  setInterval(async function () {
    if (!relayUI.shown($('page-commandcenter'))) return;
    try { drawApprovals((await send('GET', BASE + '/approvals')).approvals); } catch (e) { /* the page keeps what it shows */ }
  }, 2000);
})();
