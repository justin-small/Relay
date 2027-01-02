/** Builds relay-server once, before any test, as tests/_live.py does for the Python tests. */
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { defineService } from 'e2e';

export const ROOT = resolve(import.meta.dirname, '../../..');
export const NATIVE = join(ROOT, 'native');
export const BINARY = join(NATIVE, 'target/debug', process.platform === 'win32' ? 'relay-server.exe' : 'relay-server');

function build(signal: AbortSignal): Promise<void> {
  return new Promise((done, failed) => {
    let said = '';
    const child = spawn('cargo', ['build', '--locked', '-p', 'relay-server'], { cwd: NATIVE, signal, stdio: ['ignore', 'ignore', 'pipe'] });
    child.stderr.on('data', (text) => { said = (said + text).slice(-8000); });
    child.once('error', (why: NodeJS.ErrnoException) => (why.code === 'ENOENT' && existsSync(BINARY) ? done() : failed(why)));
    child.once('close', (code) => (code === 0 ? done() : failed(new Error(`relay-server does not build:\n${said}`))));
  });
}

export const server = defineService({
  startupTimeout: 900_000, // a cold build compiles every dependency
  async *start({ signal }) {
    await build(signal);
    yield {};
  },
});
