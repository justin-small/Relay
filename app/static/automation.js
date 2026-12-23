/* The Automation page (#933): the list of rules (saved whole, in the order they run), the rule form and what rules did. */
(function () {
  'use strict';

  const ui = window.relayUI;
  const $ = function (id) { return document.getElementById(id); };
  if (!$('page-automation')) return;

  const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
  const RESULT = { ran: 'Ran', preview: 'Rehearsal', failed: 'Problem', skipped: 'Skipped' };
  const PILL = { ran: 'on', preview: 'idle', failed: 'err', skipped: 'warn' };
  const manage = ui.can('automation.manage');
  const call = ui.client({ cache: 'no-store', session: true });
  const fail = ui.note('autoError');
  const button = ui.buttons(fail);
  let data = { rules: [], triggers: [], actions: [], log: [] };
  let editing = null;
  let formRevision = '';
  let timer = null;

  function byKey(list, key, value) { return list.filter(function (x) { return x[key] === value; })[0]; }

  function triggerName(kind) { const t = byKey(data.triggers, 'kind', kind); return t ? t.label : kind + ' (not available now)'; }

  function actionName(id) { const a = byKey(data.actions, 'id', id); return a ? a.label : id + ' (not available now)'; }

  function summary(r) {
    const when = triggerName(r.trigger.kind) + (r.trigger.value ? ': ' + r.trigger.value : '');
    return when + ' → ' + r.actions.map(function (s) { return actionName(s.action) + (s.value ? ' (' + s.value + ')' : ''); }).join(', ');
  }

  let drawn = '';
  async function send(method, path, body) {
    const out = await call(method, path, body);
    // Redrawn only when something changed, so the poll does not replace a button as it is being pressed.
    if (out && out.rules && JSON.stringify(out) !== drawn) { drawn = JSON.stringify(out); data = out; draw(); }
    return out;
  }

  // `revision` is the list the change was made from; the server refuses one that has since changed, and the list is read again.
  function saveRules(rules, revision) {
    return send('PUT', '/api/admin/automation/rules', { rules: rules, revision: revision || data.revision })
      .catch(async function (e) { await load(); throw e; });
  }

  function swapped(i, j) {
    const rules = data.rules.slice();
    const moved = rules[i];
    rules[i] = rules[j];
    rules[j] = moved;
    return rules;
  }

  function row(r, i) {
    const on = ui.el('input', { type: 'checkbox', checked: r.enabled, disabled: !manage });
    on.setAttribute('aria-label', 'Rule on: ' + r.name);
    on.addEventListener('change', function () {
      fail('');
      saveRules(data.rules.map(function (x) { return x.id === r.id ? Object.assign({}, x, { enabled: on.checked }) : x; }))
        .catch(function (e) { fail(e.message); on.checked = r.enabled; });
    });
    const tools = ui.el('div', 'ctl');
    tools.appendChild(button('Preview', async function () {
      const out = await call('POST', '/api/admin/automation/rules/' + encodeURIComponent(r.id) + '/preview', {});
      ui.say('autoPreview', r.name + ': ' + out.detail, false, { plain: true });
    }, 'sm'));
    if (manage) {
      const up = button('Up', function () { return saveRules(swapped(i, i - 1)); }, 'sm');
      const down = button('Down', function () { return saveRules(swapped(i, i + 1)); }, 'sm');
      up.disabled = i === 0;
      down.disabled = i === data.rules.length - 1;
      tools.appendChild(up);
      tools.appendChild(down);
      tools.appendChild(button('Edit', function () { open(r); }, 'sm'));
      tools.appendChild(button('Delete', async function () {
        if (await ui.confirm('Delete the rule "' + r.name + '"?', { danger: true })) await saveRules(data.rules.filter(function (x) { return x.id !== r.id; }));
      }, 'sm danger'));
    }
    return ui.el('tr', '',
      ui.el('td', '', ui.el('div', '', r.name), ui.el('div', 'note', summary(r))),
      ui.el('td', '', ui.el('label', 'switch', on, ui.el('span', 'slider'))),
      ui.el('td', '', tools));
  }

  function fill(body, rows, empty) {
    body.textContent = '';
    if (!rows.length) body.appendChild(ui.el('tr', '', ui.el('td', { className: 'muted', colSpan: 3 }, empty)));
    rows.forEach(function (tr) { body.appendChild(tr); });
  }

  function draw() {
    $('autoRehearsal').checked = !!data.rehearsal;
    $('autoRehearsal').disabled = !manage || !!data.demo;
    ui.say('autoRehearsalNote', data.demo ? 'Relay was started in rehearsal mode (RELAY_DEMO=1).' :
      data.rehearsal ? 'Rules change nothing, except the ones marked to run in rehearsal.' : 'Rules run for real.', false, { plain: true });
    fill($('autoList'), data.rules.map(row), 'No rules yet.');
    fill($('autoLog'), (data.log || []).map(function (e) {
      return ui.el('tr', '',
        ui.el('td', 'muted', new Date(e.at * 1000).toLocaleTimeString()),
        ui.el('td', '', ui.el('div', '', e.rule), ui.el('div', 'note', triggerName(e.trigger) + (e.value ? ': ' + e.value : ''))),
        ui.el('td', '', ui.pill(RESULT[e.outcome] || e.outcome, PILL[e.outcome]), ui.el('div', 'note', e.detail)));
    }), 'Nothing yet.');
  }

  function options(select, items, chosen) {
    select.textContent = '';
    items.forEach(function (it) { select.appendChild(ui.el('option', { value: it[0] }, it[1])); });
    if (chosen && !items.some(function (it) { return it[0] === chosen; })) select.appendChild(ui.el('option', { value: chosen }, chosen + ' (not available now)'));
    select.value = chosen || (items[0] ? items[0][0] : '');
  }

  function suggest(list, values) {
    list.textContent = '';
    // A choice is its value, or {value, name} when the value alone (an id) says nothing.
    (values || []).forEach(function (v) {
      list.appendChild(typeof v === 'string' ? ui.el('option', { value: v }) : ui.el('option', { value: v.value }, v.name));
    });
  }

  function triggerChanged() {
    const t = byKey(data.triggers, 'kind', $('autoTrigger').value);
    suggest($('autoValues'), t && t.values);
  }

  let stepCount = 0;
  function addStep(step) {
    const n = ++stepCount;
    const action = ui.el('select', '');
    const value = ui.el('input', { type: 'text', maxLength: 200, value: (step && step.value) || '' });
    const list = ui.el('datalist', { id: 'autoStepValues' + n });
    value.setAttribute('list', list.id);
    const valueField = ui.field('Value', value, 'autoStepValue' + n);
    const usable = data.actions.filter(function (a) { return a.allowed; });
    options(action, usable.map(function (a) { return [a.id, a.label]; }), step && step.action);
    function changed() {
      const a = byKey(data.actions, 'id', action.value);
      valueField.hidden = !!a && !a.takes;
      valueField.firstChild.textContent = (a && a.takes) || 'Value';
      suggest(list, a && a.choices);
    }
    action.addEventListener('change', function () { value.value = ''; changed(); });
    const box = ui.el('div', 'row', ui.field('Do', action, 'autoStepAction' + n), valueField, list);
    box.appendChild(ui.button('Remove', function () { box.remove(); }, 'sm'));
    box.read = function () { return { action: action.value, value: valueField.hidden ? '' : value.value }; };
    $('autoSteps').appendChild(box);
    changed();
  }

  function open(r) {
    editing = r || null;
    formRevision = data.revision;
    const rule = r || { name: '', trigger: {}, when: {}, actions: [null], cooldown_s: 5 };
    const when = rule.when || {};
    const kinds = data.triggers.map(function (t) { return [t.kind, t.label]; });
    $('autoFormTitle').textContent = r ? 'Change rule' : 'New rule';
    $('autoName').value = rule.name;
    options($('autoTrigger'), kinds, rule.trigger.kind);
    triggerChanged();
    $('autoValue').value = rule.trigger.value || '';
    $('autoOnly').value = when.only || 'any';
    $('autoFrom').value = when.from || '';
    $('autoTo').value = when.to || '';
    Array.from($('autoDays').querySelectorAll('input')).forEach(function (box, i) { box.checked = (when.days || []).indexOf(i) !== -1; });
    options($('autoLastKind'), [['', 'Nothing']].concat(kinds), when.last && when.last.kind);
    $('autoLastValue').value = (when.last && when.last.value) || '';
    $('autoSteps').textContent = '';
    rule.actions.forEach(addStep);
    $('autoCooldown').value = rule.cooldown_s;
    $('autoLive').checked = !!rule.rehearsal_live;
    $('autoForm').hidden = false;
    $('autoName').focus();
  }

  function close() { $('autoForm').hidden = true; editing = null; }

  async function submit(ev) {
    ev.preventDefault();
    fail('');
    const lastKind = $('autoLastKind').value;
    const rule = {
      id: editing ? editing.id : '',
      name: $('autoName').value,
      enabled: editing ? editing.enabled : true,
      trigger: { kind: $('autoTrigger').value, value: $('autoValue').value },
      when: {
        only: $('autoOnly').value,
        from: $('autoFrom').value,
        to: $('autoTo').value,
        days: Array.from($('autoDays').querySelectorAll('input')).map(function (box, i) { return box.checked ? i : null; }).filter(function (d) { return d !== null; }),
        last: lastKind ? { kind: lastKind, value: $('autoLastValue').value } : null,
      },
      actions: Array.from($('autoSteps').children).map(function (box) { return box.read(); }),
      rehearsal_live: $('autoLive').checked,
      cooldown_s: Number($('autoCooldown').value) || 5,
    };
    const kept = editing && data.rules.some(function (x) { return x.id === editing.id; });
    const rules = kept ? data.rules.map(function (x) { return x.id === editing.id ? rule : x; }) : data.rules.concat([rule]);
    try {
      await saveRules(rules, formRevision);
      close();
    } catch (e) {
      // The form stays filled in; saving again is made from the list as it was just read.
      formRevision = data.revision;
      fail(e.message);
    }
  }

  function load() { return send('GET', '/api/admin/automation').catch(function (e) { fail(e.message); }); }

  // What rules did arrives while the page is open; the list is not redrawn under a half-filled form's feet because the form is apart.
  function sync() {
    const here = location.hash === '#automation';
    if (here && !timer) {
      load();
      timer = setInterval(function () { if (!document.hidden && !$('page-automation').contains(document.activeElement)) load(); }, 3000);
    } else if (!here && timer) {
      clearInterval(timer);
      timer = null;
    }
  }

  DAYS.forEach(function (day) {
    if ($('autoDays')) $('autoDays').appendChild(ui.el('label', 'check', ui.el('input', { type: 'checkbox' }), ' ' + day));
  });
  if (manage) {
    $('autoAdd').addEventListener('click', function () { open(null); });
    $('autoCancel').addEventListener('click', close);
    $('autoAddStep').addEventListener('click', function () { addStep(null); });
    $('autoTrigger').addEventListener('change', triggerChanged);
    $('autoForm').addEventListener('submit', submit);
  }
  $('autoRehearsal').addEventListener('change', function () {
    fail('');
    send('POST', '/api/admin/automation/rehearsal', { on: $('autoRehearsal').checked }).catch(function (e) { fail(e.message); drawn = ''; load(); });
  });
  window.addEventListener('hashchange', sync);
  sync();
})();
