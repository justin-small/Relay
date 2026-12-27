/* Find devices, on the network discovery page: one press looks at the network, the list says what each device seems to be,
   and Add puts it in the module that works with it. */
(function () {
  const page = document.getElementById('page-discovery');
  if (!window.RelayAdmin || !page) return;
  const $ = window.RelayAdmin.$;
  const { api, el, field, pill, say } = relayUI;
  const manage = relayUI.can('network_discovery.manage');
  const SURE = { sure: ['Sure', 'on'], likely: ['Likely', 'warn'], maybe: ['Maybe', 'idle'], unknown: ['Not known', 'idle'] };
  let last = null, timer = 0;

  const fail = relayUI.note($('ndfErr'));
  const button = relayUI.buttons(fail);

  // What can be done with a device: the best answer, and any other that is at least likely (one computer can run several programs).
  function offers(d) {
    return d.matches.filter((m, i) => m.setup !== 'listed' && (i === 0 || m.level === 'sure' || m.level === 'likely'));
  }

  function control(f) {
    if (f.choices.length) {
      const s = el('select', {}, el('option', { value: '' }, 'Choose'), f.choices.map((c) => el('option', { value: c.value }, c.label)));
      s.value = f.value;
      return s;
    }
    return el('input', { type: f.secret ? 'password' : 'text', autocomplete: f.secret ? 'new-password' : 'off', maxlength: 300 });
  }

  async function add(d, m, name, fields) {
    const out = await api('POST', '/api/admin/discovery/devices/add', { ip: d.ip, module: m.module, sign: m.sign, name: name, fields: fields });
    draw(out);
    say('ndfStage', out.said, false, { plain: true });
  }

  // The name, what it is, and anything only the operator knows. `first` is chosen to begin with.
  function form(d, first, box) {
    const key = (m) => m.module + ' ' + m.sign;
    const own = d.matches.filter((m) => m.setup === 'add');
    const all = own.concat(last.kinds.filter((k) => !own.some((m) => key(m) === key(k))));
    const name = el('input', { type: 'text', maxlength: 40, value: d.name });
    const kind = el('select', {}, first ? null : el('option', { value: '' }, 'Choose'),
      all.map((m) => el('option', { value: key(m) }, m.what + ' (' + m.module_name + ')')));
    kind.value = first ? key(first) : '';
    const rest = el('div', 'row');
    const about = el('p', 'note');
    let inputs = {};
    const chosen = () => all.find((m) => key(m) === kind.value);
    function fill() {
      const m = chosen();
      inputs = {};
      rest.replaceChildren(...(m ? m.fields : []).map(function (f) {
        inputs[f.id] = control(f);
        return field(f.label + (f.required ? '' : ' (optional)'), inputs[f.id]);
      }));
      about.textContent = m && !m.module_on ? 'This also switches ' + m.module_name + ' on.' : '';
    }
    kind.onchange = fill;
    fill();
    const go = button('Add', async function () {
      const m = chosen();
      if (!m) { relayUI.fieldError(kind, 'Choose what the device is.'); return; }
      const missing = m.fields.find((f) => f.required && !inputs[f.id].value.trim());
      if (missing) { relayUI.fieldError(inputs[missing.id], 'Fill this in.'); return; }
      const fields = {};
      m.fields.forEach(function (f) { fields[f.id] = inputs[f.id].value; });
      await add(d, m, name.value, fields);
    }, 'primary');
    box.replaceChildren(el('div', 'notice', el('div', 'row', field('What it is', kind), field('Name in Relay', name)), rest, about,
      el('div', 'ctl', go, relayUI.button('Cancel', function () { box.replaceChildren(); }))));
    (first ? name : kind).focus();
  }

  function device(d) {
    const best = d.matches[0];
    const [word, look] = SURE[d.level] || SURE.unknown;
    const box = el('div');
    const facts = [best && best.model, d.ip, d.maker, d.mac].filter(Boolean).join(' · ');
    const info = el('div', 'grow', el('div', 'strong', d.name || d.what), d.name && el('div', '', d.what),
      el('div', 'note', (d.here ? 'This computer · ' : '') + facts), best && best.why.length > 0 && el('div', 'note', 'Because: ' + best.why.join(', ')),
      best && best.note && el('div', 'note', best.note));
    const can = offers(d), acts = [];
    can.forEach(function (m) {
      if (m.added) acts.push(pill('In ' + m.module_name, 'on'));
      else if (manage && m.setup === 'switch_on') acts.push(button('Switch on ' + m.module_name, () => add(d, m, d.name, {})));
      else if (manage) acts.push(relayUI.button('Add to ' + m.module_name, () => form(d, m, box), 'primary'));
    });
    if (manage && !can.some((m) => m.added)) {
      acts.push(relayUI.button(can.length ? 'It is something else' : 'Choose what it is', () => form(d, null, box)));
    }
    return el('div', 'lrow stack', el('div', 'lrow wraps tight', info, pill(word, look), el('div', 'ctl', acts)), box);
  }

  function group(title, devices) {
    return devices.length ? [el('h4', '', title + ' (' + devices.length + ')')].concat(devices.map(device)) : [];
  }

  function found(s) {
    if (s.ended && !s.devices.length && !s.problem) return [el('p', 'note', 'No devices were found.')];
    const added = s.devices.filter((d) => offers(d).some((m) => m.added));
    const ready = s.devices.filter((d) => !added.includes(d) && offers(d).length);
    const other = s.devices.filter((d) => !added.includes(d) && !ready.includes(d));
    return group('Ready to add', ready).concat(group('Already in Relay', added), group('Everything else', other));
  }

  const saveRanges = (ranges) => api('PUT', '/api/admin/discovery/devices/ranges', { ranges: ranges });

  function rangeRow(r) {
    return el('div', 'lrow tight', el('span', 'mono', r),
      manage && button('Remove', async function () { draw(await saveRanges(last.ranges.filter((x) => x !== r))); }));
  }

  function draw(s) {
    last = s;
    $('ndfGo').disabled = !manage || s.running;
    say('ndfStage', s.running ? s.stage + '…' : s.ended ? s.devices.length + (s.devices.length === 1 ? ' device' : ' devices') + ' found at '
      + new Date(s.ended * 1000).toLocaleTimeString() : '', false, { plain: true });
    $('ndfLooked').textContent = s.looked.length ? 'Looked at: ' + s.looked.join(', ') + ' (' + s.asked + ' addresses)'
      + (s.left_out ? '. ' + s.left_out + ' more were left out: look at a smaller range.' : '') : '';
    fail(s.problem);
    $('ndfList').replaceChildren(...(s.running ? [] : found(s)));
    $('ndfRanges').replaceChildren(...s.ranges.map(rangeRow));
    $('ndfRange').disabled = $('ndfAddRange').disabled = !manage;
    clearTimeout(timer);
    if (s.running) timer = setTimeout(refresh, 1500);
  }

  async function refresh() {
    try { draw(await api('GET', '/api/admin/discovery/devices')); } catch (e) {
      fail(e.message);
      if (last && last.running) timer = setTimeout(refresh, 5000);
    }
  }

  $('ndfGo').onclick = async function () {
    $('ndfGo').disabled = true;
    fail('');
    try { draw(await api('POST', '/api/admin/discovery/devices/find', {})); } catch (e) {
      fail(e.message);
      $('ndfGo').disabled = false;
    }
  };

  async function addRange() {
    const typed = $('ndfRange').value.split(/[\s,]+/).filter(Boolean);
    if (!typed.length || !last) return;
    try {
      draw(await saveRanges(last.ranges.concat(typed.filter((r) => !last.ranges.includes(r)))));
      $('ndfRange').value = '';
    } catch (e) { relayUI.fieldError($('ndfRange'), e.message); }
  }
  $('ndfAddRange').onclick = addRange;
  $('ndfRange').onkeydown = function (e) { if (e.key === 'Enter') { e.preventDefault(); addRange(); } };
  refresh();
})();
