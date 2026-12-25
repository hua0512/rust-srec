// Runs the desktop app from the sources. The page comes from the frontend's
// development server and updates while the app runs; a change to the main
// process, the preload script or the backend needs a new start.
import { spawn } from 'node:child_process';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

import electron from 'electron';
import { build } from 'vite';

const root = path.resolve(import.meta.dirname, '..');
const PAGE = 'http://127.0.0.1:15275/index.desktop.html';

/** Resolves with the exit code. */
function ended(child) {
  return new Promise((resolve, reject) => {
    child.on('error', reject);
    child.on('exit', (code) => resolve(code ?? 1));
  });
}

async function buildHost() {
  const cargo = spawn(
    'cargo',
    ['build', '--locked', '-p', 'rust-srec-desktop-host'],
    { cwd: path.resolve(root, '../..'), stdio: 'inherit' },
  );
  if ((await ended(cargo)) !== 0) throw new Error('The backend did not build.');
}

async function buildShell() {
  await build({ root, logLevel: 'warn' });
  await build({ root, mode: 'preload', logLevel: 'warn' });
}

async function pageServed(server) {
  while (server.exitCode === null) {
    const served = await fetch(PAGE).then(
      (reply) => reply.ok,
      () => false,
    );
    if (served) return;
    await delay(200);
  }
  throw new Error('The development server of the page ended.');
}

await Promise.all([buildHost(), buildShell()]);

// In its own folder and process, because its plugins look for files there.
const server = spawn(
  process.execPath,
  [
    path.resolve(root, '../frontend/node_modules/vite/bin/vite.js'),
    'dev',
    '--config',
    'vite.desktop.config.ts',
  ],
  {
    cwd: path.resolve(root, '../frontend'),
    env: { ...process.env, VITE_DESKTOP: '1' },
    stdio: 'inherit',
  },
);
try {
  await pageServed(server);
  const app = spawn(electron, [root, ...process.argv.slice(2)], {
    env: { ...process.env, RUST_SREC_DESKTOP_PAGE: PAGE },
    stdio: 'inherit',
  });
  process.exitCode = await ended(app);
} finally {
  server.kill();
}
