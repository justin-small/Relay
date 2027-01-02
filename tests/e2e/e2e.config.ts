import { web } from '@e2e-dev/web';
import { defineConfig } from 'e2e';
import { cdpEndpoint } from './support/chromium.ts';
import { server } from './support/server.ts';

// e2e reports how it is used to its makers unless it is told not to.
process.env.E2E_TELEMETRY_DISABLED ??= '1';

export default defineConfig({
  projectId: 'relay',
  tests: '*.e2e.ts',
  // Each test opens the address of a Relay of its own (support/live.ts), so the one address e2e asks for here leads nowhere.
  targets: [{ engine: web({ viewport: { width: 1280, height: 800 }, connect: { cdpEndpoint } }), app: { url: 'http://127.0.0.1:9' } }],
  services: { server },
  // Every test says what it waits for, so nothing needs longer than this.
  actionTimeout: 5000,
  assertionTimeout: 5000,
  retries: 0,
  workers: 4,
});
