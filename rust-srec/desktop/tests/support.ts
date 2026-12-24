import { spawn } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

import electronPath from 'electron';
import {
  _electron,
  type ElectronApplication,
  type Page,
} from 'playwright-core';
import { onTestFinished } from 'vitest';

const ROOT = path.resolve(import.meta.dirname, '..');

const HOST =
  process.env['RUST_SREC_DESKTOP_HOST'] ??
  path.join(ROOT, '../../target/debug/rust-srec-desktop-host');

/** For what a running app does at once, unless the machine is very busy. */
export const SOON = { timeout: 15_000, interval: 50 };

/** Electron's package exports the path of its program outside of Electron. */
const ELECTRON = electronPath as unknown as string;

/** The folders of one user, so tests share nothing with each other or with you. */
export class Home {
  readonly path = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-app-'));

  constructor() {
    onTestFinished(() =>
      fs.rmSync(this.path, { recursive: true, force: true, maxRetries: 5 }),
    );
    for (const folder of ['data', 'config', 'cache']) {
      fs.mkdirSync(path.join(this.path, folder));
    }
  }

  get dataDir(): string {
    return path.join(this.path, 'data/com.hua0512.rust-srec');
  }

  get env(): Record<string, string> {
    const env: Record<string, string> = {};
    for (const [name, value] of Object.entries(process.env)) {
      if (value !== undefined) env[name] = value;
    }
    for (const name of [
      'JWT_SECRET',
      'RUST_LOG',
      'RUST_SREC_LOCALE',
      'WAYLAND_DISPLAY',
    ]) {
      delete env[name];
    }
    return {
      ...env,
      HOME: this.path,
      XDG_DATA_HOME: path.join(this.path, 'data'),
      XDG_CONFIG_HOME: path.join(this.path, 'config'),
      XDG_CACHE_HOME: path.join(this.path, 'cache'),
      LANG: 'en_US.UTF-8',
      // No update check.
      RUST_SREC_LICENSE_OFFLINE: '1',
    };
  }
}

export interface RunningApp {
  electron: ElectronApplication;
  page: Page;
  exited: Promise<unknown>;
}

/** `env` is added to the user's environment. */
export async function launch(
  home: Home,
  env: Record<string, string> = {},
): Promise<RunningApp> {
  const electron = await _electron.launch({
    executablePath: ELECTRON,
    // Tests use X11 also where `WAYLAND_DISPLAY` is set.
    args: ['--ozone-platform=x11', ROOT],
    env: { ...home.env, ...env },
    chromiumSandbox: true,
  });
  const child = electron.process();
  const exited = once(child, 'exit');
  onTestFinished(async () => {
    if (child.exitCode !== null || child.signalCode !== null) return;
    // Losing its input makes the backend process end as well.
    child.kill('SIGKILL');
    await exited;
  });
  return { electron, page: await electron.firstWindow(), exited };
}

/** Like `launch`, with a way to send events in the name of the backend. */
export async function launchWithEvents(
  home: Home,
  env: Record<string, string> = {},
): Promise<RunningApp & { emit: (event: string, payload: unknown) => void }> {
  const socket = path.join(home.path, 'relay.sock');
  const app = await launch(home, {
    ...env,
    RUST_SREC_DESKTOP_HOST: path.join(import.meta.dirname, 'relay-host.mjs'),
    RELAY_TARGET: HOST,
    RELAY_SOCKET: socket,
  });
  const relay = net.connect(socket);
  await once(relay, 'connect');
  onTestFinished(() => void relay.destroy());
  return {
    ...app,
    emit: (event, payload) => {
      relay.write(`${JSON.stringify({ event, payload })}\n`);
    },
  };
}

/** Starts the app while it already runs, as a click on a link does. */
export async function launchAgain(home: Home, arg: string): Promise<unknown> {
  const child = spawn(ELECTRON, ['--ozone-platform=x11', ROOT, arg], {
    env: home.env,
    stdio: 'ignore',
  });
  const [code] = await once(child, 'exit');
  return code;
}

/** The process id of the backend, from Electron's list of its children. */
export async function hostPid(electron: ElectronApplication): Promise<number> {
  return await electron.evaluate(() => {
    const handles = (
      process as unknown as {
        _getActiveHandles(): { spawnfile?: string; pid?: number }[];
      }
    )._getActiveHandles();
    const host = handles.find((handle) =>
      handle.spawnfile?.includes('rust-srec-desktop-host'),
    );
    if (!host?.pid) throw new Error('The backend is not running.');
    return host.pid;
  });
}

export function windowVisible(electron: ElectronApplication): Promise<boolean> {
  return electron.evaluate(
    ({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]?.isVisible() ?? false,
  );
}

/** What the close button of the window does. */
export async function closeWindow(electron: ElectronApplication) {
  await electron.evaluate(({ BrowserWindow }) => {
    // Not within the call, because it may end the app.
    setImmediate(() => BrowserWindow.getAllWindows()[0]?.close());
  });
}
