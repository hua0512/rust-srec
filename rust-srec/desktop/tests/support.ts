import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { createInterface } from 'node:readline';

import electronPath from 'electron';
import {
  _electron,
  type ElectronApplication,
  type Page,
} from 'playwright-core';
import { expect, onTestFinished } from 'vitest';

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

  /** `settings` are the app's saved ones, `null` for its first start. */
  constructor(
    settings: Record<string, unknown> | null = { closeChoiceMade: true },
  ) {
    onTestFinished(() =>
      fs.rmSync(this.path, { recursive: true, force: true, maxRetries: 5 }),
    );
    for (const folder of ['data', 'config', 'cache', 'Videos']) {
      fs.mkdirSync(path.join(this.path, folder));
    }
    if (settings) {
      fs.mkdirSync(this.dataDir);
      fs.writeFileSync(this.settingsFile, JSON.stringify(settings));
    }
  }

  get dataDir(): string {
    return path.join(this.path, 'data/com.hua0512.rust-srec');
  }

  get settingsFile(): string {
    return path.join(this.dataDir, 'desktop_settings.json');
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

export interface LaunchOptions {
  args?: string[];
  /** Added to the user's environment. */
  env?: Record<string, string>;
}

/** Starts the app without waiting for a window. */
export async function start(
  home: Home,
  { args = [], env = {} }: LaunchOptions = {},
): Promise<Omit<RunningApp, 'page'>> {
  const electron = await _electron.launch({
    executablePath: ELECTRON,
    // Tests use X11 also where `WAYLAND_DISPLAY` is set.
    args: ['--ozone-platform=x11', ROOT, ...args],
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
  return { electron, exited };
}

export async function launch(
  home: Home,
  options?: LaunchOptions,
): Promise<RunningApp> {
  const app = await start(home, options);
  const page = await app.electron.firstWindow();
  // Shorter than the limit of a test, whose message would not say what is
  // missing.
  page.setDefaultTimeout(60_000);
  return { ...app, page };
}

export interface Relay {
  /** Sends an event in the name of the backend. */
  emit: (event: string, payload: unknown) => Promise<void>;
  /** Answers every later call of `method` in the name of the backend. */
  answer: (method: string, ok: unknown) => Promise<void>;
}

export async function launchWithRelay(
  home: Home,
  { args, env }: LaunchOptions = {},
): Promise<RunningApp & Relay> {
  const socket = path.join(home.path, 'relay.sock');
  const app = await launch(home, {
    args,
    env: {
      ...env,
      RUST_SREC_DESKTOP_HOST: path.join(import.meta.dirname, 'relay-host.mjs'),
      RELAY_TARGET: HOST,
      RELAY_SOCKET: socket,
    },
  });
  const relay = net.connect(socket);
  await once(relay, 'connect');
  onTestFinished(() => void relay.destroy());
  const confirmations = createInterface({ input: relay });
  const send = async (message: object) => {
    const confirmed = once(confirmations, 'line');
    relay.write(`${JSON.stringify(message)}\n`);
    await confirmed;
  };
  return {
    ...app,
    emit: (event, payload) => send({ event, payload }),
    answer: (method, ok) => send({ answer: method, ok }),
  };
}

/** Starts the app while it already runs, as a click on a link does. */
export async function launchAgain(
  home: Home,
  ...args: string[]
): Promise<unknown> {
  const child = spawn(ELECTRON, ['--ozone-platform=x11', ROOT, ...args], {
    env: home.env,
    stdio: 'ignore',
  });
  const [code] = await once(child, 'exit');
  return code;
}

/** The process id of the backend. */
export function hostPid(electron: ElectronApplication): number {
  const parent = String(electron.process().pid);
  return Number(
    execFileSync('pgrep', ['-P', parent, '-f', 'rust-srec-desktop-host']),
  );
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

/** Answers every question of the app with the button of that number. */
export async function answerDialogs(
  electron: ElectronApplication,
  response: number,
) {
  await electron.evaluate(({ dialog }, button) => {
    const questions: string[] = [];
    Object.assign(globalThis, { questions });
    dialog.showMessageBox = async (...args: unknown[]) => {
      questions.push((args.at(-1) as Electron.MessageBoxOptions).message);
      return { response: button, checkboxChecked: false };
    };
  }, response);
}

/** The questions since the last call of `answerDialogs`. */
export function questionsAsked(
  electron: ElectronApplication,
): Promise<string[]> {
  return electron.evaluate(
    () => (globalThis as unknown as { questions: string[] }).questions,
  );
}

/** What the app handed to the desktop, which tests cannot click there. */
export interface Handed {
  menu?: Electron.Menu;
  notification?: Electron.Notification;
}

export async function keepWhatIsHanded(electron: ElectronApplication) {
  await electron.evaluate(({ Menu, Notification }) => {
    const build = Menu.buildFromTemplate.bind(Menu);
    Menu.buildFromTemplate = (template) => {
      const menu = build(template);
      Object.assign(globalThis, { menu });
      return menu;
    };
    Notification.prototype.show = function show(this: Electron.Notification) {
      Object.assign(globalThis, { notification: this });
    };
  });
}

/** Waits for a notification and clicks it. */
export async function clickNotification(
  electron: ElectronApplication,
  title: string,
) {
  await expect
    .poll(
      () =>
        electron.evaluate((_electron, wanted) => {
          const { notification } = globalThis as unknown as Handed;
          return notification?.title === wanted && notification.emit('click');
        }, title),
      SOON,
    )
    .toBe(true);
}
