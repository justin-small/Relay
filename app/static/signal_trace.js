/* The Network page's Signal path (#821): pick any connector or channel and see every hop upstream and downstream. */
(function () {
  const section = document.getElementById('nmTrace');
  if (!section) return;
  const $ = function (id) { return document.getElementById(id); };
  const el = relayUI.el;
  const send = relayUI.client({ cache: 'no-store' });
  const showError = relayUI.note('nmTraceErr');
  const STATE = { differs: ['disagrees', 'err'], unknown: ['not confirmed', 'warn'], muted: ['muted', 'warn'], offline: ['offline', 'err'], broken: ['broken', 'err'] };

  function title(node) { return node.name + (node.device ? ' (' + node.device + ')' : ''); }

  function branch(node) {
    const list = el('ul', 'nmpath');
    node.links.forEach(function (link) {
      const st = STATE[link.state];
      list.appendChild(el('li', '',
        el('b', '', title(link.node)),
        ' ', el('small', 'muted', link.by),
        st ? ' ' : '', st ? relayUI.pill(st[0], st[1]) : '',
        link.why ? el('small', '', ' ' + link.why) : '',
        link.node.note ? el('small', 'muted', ' ' + link.node.note) : '',
        link.node.links.length ? branch(link.node) : ''));
    });
    return list;
  }

  function side(heading, tree) {
    return el('div', '', el('h4', '', heading),
      tree.note ? el('p', 'note', tree.note) : '',
      tree.links.length ? branch(tree) : (tree.note ? '' : el('p', 'note', 'Nothing.')));
  }

  async function draw() {
    const from = $('nmTraceFrom').value;
    const out = $('nmTraceOut');
    if (!from) { out.replaceChildren(); return; }
    try {
      const found = await send('GET', '/api/admin/network/trace?from=' + encodeURIComponent(from));
      out.replaceChildren(side('Upstream: where it comes from', found.upstream), side('Downstream: where it goes', found.downstream));
      showError('');
    } catch (e) { out.replaceChildren(); showError(e.message); }
  }

  async function load() {
    const pick = $('nmTraceFrom');
    try {
      const points = (await send('GET', '/api/admin/network/trace')).points;
      const had = pick.value;
      const groups = new Map();
      points.forEach(function (p) {
        const name = p.device || 'Other';
        if (!groups.has(name)) groups.set(name, el('optgroup', ''));
        groups.get(name).label = name;
        groups.get(name).appendChild(el('option', '', p.name)).value = p.id;
      });
      const first = el('option', '', points.length ? 'Pick a connector or channel' : 'Nothing to trace yet');
      first.value = '';
      pick.replaceChildren(first, ...groups.values());
      pick.value = points.some(function (p) { return p.id === had; }) ? had : '';
      await draw();
    } catch (e) { showError(e.message); }
  }

  $('nmTraceFrom').addEventListener('change', draw);
  $('nmTraceRead').addEventListener('click', load);
  // Read when it comes into view, so a hidden tab asks nothing of the gear.
  new IntersectionObserver(function (seen) {
    if (seen.some(function (s) { return s.isIntersecting; })) load();
  }).observe(section);
})();
