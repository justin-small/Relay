/**
 * The Chromium each worker drives. e2e has no switch for a certificate the browser does not know, and the operator panel's is
 * its own, minted for each throwaway server, so the browser is started here with that check off and e2e attaches to it. It only
 * ever opens servers the tests started themselves.
 */
import { createServer, type AddressInfo } from 'node:net';
import { chromium, type Browser } from 'playwright-core';

/** Where support/page-log.ts finds the same browser. */
export const ADDRESS = 'RELAY_E2E_BROWSER';

let running: Promise<Browser> | undefined;

export async function freePort(): Promise<number> {
  const server = createServer();
  await new Promise<void>((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const { port } = server.address() as AddressInfo;
  await new Promise((resolve) => server.close(resolve));
  return port;
}

export async function cdpEndpoint(): Promise<string> {
  if (running === undefined || !(await running).isConnected()) {
    const port = await freePort();
    // Without a display Chromium cannot open a window on a developer's screen.
    const { DISPLAY: _display, WAYLAND_DISPLAY: _wayland, ...env } = process.env as Record<string, string>;
    running = chromium.launch({ env, args: [`--remote-debugging-port=${port}`, '--ignore-certificate-errors'] });
    await running;
    process.env[ADDRESS] = `http://127.0.0.1:${port}`;
  }
  return process.env[ADDRESS] as string;
}
