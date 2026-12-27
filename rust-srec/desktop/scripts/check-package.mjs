// Starts an installed or unpacked app, waits until it shows its data, and quits:
//
//   node scripts/check-package.mjs <program> [arguments for the app]
//
// On Linux it needs an X display, such as that of `xvfb-run`, and gives the app
// folders of its own. Elsewhere the app uses those of the current user, so run
// this on a machine without a Rust-Srec of yours.
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

import { chromium } from 'playwright-core';

// The first start of a new program is slow where a virus scanner reads it.
const LIMIT_MS = 120_000;

const [program, ...extraArgs] = process.argv.slice(2);
if (!program) throw new Error('Which program?');

const home = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-check-'));
const env = { ...process.env, RUST_SREC_LICENSE_OFFLINE: '1' };
const args = [...extraArgs];
let config;
switch (process.platform) {
  case 'win32':
    config = process.env['APPDATA'];
    break;
  case 'darwin':
    config = path.join(os.homedir(), 'Library/Application Support');
    break;
  default:
    config = path.join(home, 'config');
    Object.assign(env, {
      HOME: home,
      XDG_CONFIG_HOME: config,
      XDG_DATA_HOME: path.join(home, 'data'),
      XDG_CACHE_HOME: path.join(home, 'cache'),
      LANG: 'en_US.UTF-8',
    });
    delete env['WAYLAND_DISPLAY'];
    args.push('--ozone-platform=x11');
}
const portFile = path.join(config, 'rust-srec-desktop/DevToolsActivePort');

/** What the app has written to the file, which is nothing at first. */
function readPortFile() {
  try {
    return fs.readFileSync(portFile, 'utf8');
  } catch (error) {
    // Windows does not open the file while the app writes it.
    if (error.code === 'ENOENT' || error.code === 'EBUSY') return '';
    throw error;
  }
}
fs.rmSync(portFile, { force: true });

const app = spawn(program, [...args, '--remote-debugging-port=0'], {
  env,
  stdio: 'inherit',
});
const exited = once(app, 'exit');
const limit = setTimeout(() => {
  console.error('The app took too long.');
  app.kill('SIGKILL');
  process.exit(1);
}, LIMIT_MS);

let written;
while (!(written = readPortFile())) {
  if (app.exitCode !== null) throw new Error(`It ended with ${app.exitCode}.`);
  await sleep(100);
}
const [port] = written.split('\n');
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
const [context] = browser.contexts();
const page = context.pages()[0] ?? (await context.waitForEvent('page'));
page.setDefaultTimeout(LIMIT_MS);
const overview = page.getByText('System Overview');
const skip = page.getByRole('button', { name: 'Skip for now' });
await overview.or(skip).waitFor();
if (await skip.isVisible()) await skip.click();
// It is signed in to the backend, which so has started and made its database.
await overview.waitFor();
console.log('The app has started.');

// The limit above cannot end the script while this runs.
execFileSync(program, [...args, '--quit'], {
  env,
  stdio: 'inherit',
  timeout: LIMIT_MS,
});
const [code] = await exited;
clearTimeout(limit);
if (code !== 0) throw new Error(`It ended with ${code}.`);
fs.rmSync(home, { recursive: true, force: true, maxRetries: 5 });
console.log('The app has quit.');
process.exit(0);
