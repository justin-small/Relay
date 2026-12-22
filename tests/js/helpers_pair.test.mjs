// The pairing command on the Helpers page names an address another computer can dial.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../../app/static/helpers.js', import.meta.url), 'utf8');

async function command(hostname, host) {
  const elements = new Map();
  const element = () => ({
    textContent: '', hidden: false, listeners: {},
    getAttribute: () => 'yes', appendChild() {}, addEventListener(type, fn) { this.listeners[type] = fn; },
  });
  const byId = (id) => { if (!elements.has(id)) elements.set(id, element()); return elements.get(id); };
  vm.runInNewContext(source, {
    window: {
      RelayAdmin: {
        api: async () => ({ fingerprint: 'AA:BB', helpers: [] }),
        post: async () => ({ code: 'CODE', expires_in: 600, address: '10.0.0.5:8443' }),
        alertMsg: (m) => assert.fail(m),
      },
      relayUI: { el: element },
      addEventListener() {},
    },
    document: { getElementById: byId },
    location: { hostname, host, hash: '#helpers', protocol: 'https:' },
    setInterval: () => 0,
    clearInterval() {},
  });
  await byId('helperCodeBtn').listeners.click();
  return byId('helperCmd').textContent;
}

test('a page open on this computer gives the address of the network', async () => {
  for (const [name, host] of [['127.0.0.1', '127.0.0.1:51234'], ['localhost', 'localhost:8443']]) {
    assert.equal(await command(name, host), 'relay-helper pair wss://10.0.0.5:8443 CODE --pin AA:BB');
  }
});

test('a page opened over the network gives the address it was opened at', async () => {
  assert.equal(await command('relay.local', 'relay.local'), 'relay-helper pair wss://relay.local CODE --pin AA:BB');
});
