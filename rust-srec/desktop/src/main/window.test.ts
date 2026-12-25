import { EventEmitter } from 'node:events';

import { beforeEach, expect, it, vi } from 'vitest';

import { MainWindow } from './window';

const PAGE = 'app://rust-srec/index.desktop.html';

const { windows } = vi.hoisted(() => ({ windows: [] as FakeWindow[] }));

class FakeWindow extends EventEmitter {
  readonly loaded: string[] = [];
  readonly webContents = Object.assign(new EventEmitter(), {
    getURL: () => this.url,
    send: () => {},
    setWindowOpenHandler: () => {},
  });
  url = '';
  shown = false;
  destroyed = false;

  constructor() {
    super();
    windows.push(this);
  }

  async loadURL(url: string) {
    this.url = url;
    this.loaded.push(url);
  }

  show() {
    this.shown = true;
    this.emit('show');
  }

  hide() {
    this.shown = false;
  }

  destroy() {
    this.destroyed = true;
  }

  minimized = false;
  maximized = false;

  /** Only as far as Windows reports it: a minimized one is not maximized. */
  maximize() {
    this.maximized = true;
    this.emit('maximize');
  }

  isVisible = () => this.shown;
  isMinimized = () => this.minimized;
  isMaximized = () => this.maximized && !this.minimized;
  isFullScreen = () => false;
  focus() {}
  setMenuBarVisibility() {}
}

vi.mock('electron', () => ({
  app: { isPackaged: true, getAppPath: () => '/app' },
  nativeTheme: {},
  BrowserWindow: vi.fn(function () {
    return new FakeWindow();
  }),
}));

function openWindow() {
  const window = new MainWindow({
    backendUrl: () => null,
    onClose: () => {},
    onMinimize: () => {},
    onAway: () => {},
    onBroken: () => {},
  });
  window.open();
  window.pageReady();
  return window;
}

/** Puts the window away while it shows `url`, and ends its page. */
function releaseAt(window: MainWindow, url: string) {
  windows.at(-1)!.url = url;
  window.hide();
  window.release();
}

beforeEach(() => {
  windows.length = 0;
});

it('opens a released page where it was', () => {
  const window = openWindow();
  releaseAt(window, `${PAGE}#/sessions?q=a%20b&page=2#files`);
  expect(windows[0]!.destroyed).toBe(true);
  expect(window.away).toBe(false);

  window.open();
  expect(windows).toHaveLength(2);
  expect(windows[1]!.loaded).toEqual([
    `${PAGE}#/sessions?q=a%20b&page=2#files`,
  ]);
});

it.each([
  'https://example.com/#/sessions',
  'app://other/index.desktop.html#/sessions',
  `${PAGE}#//example.com/sessions`,
  '',
])('does not go back to %j, which is not a page of the app', (url) => {
  const window = openWindow();
  releaseAt(window, url);
  window.open();
  expect(windows[1]!.loaded).toEqual([PAGE]);
});

it('starts from the beginning after the backend moved while released', () => {
  const window = openWindow();
  releaseAt(window, `${PAGE}#/sessions/1`);
  window.reload();
  expect(windows).toHaveLength(1);
  window.open();
  expect(windows[1]!.loaded).toEqual([PAGE]);
});

it('does not load a released page again when its process ends', () => {
  const window = openWindow();
  releaseAt(window, `${PAGE}#/sessions`);
  windows[0]!.webContents.emit('render-process-gone', {}, { reason: 'killed' });
  expect(windows[0]!.loaded).toHaveLength(1);
});

it('is away only until it is shown, whoever shows it', () => {
  const window = openWindow();
  window.hide();
  expect(window.away).toBe(true);
  windows[0]!.show();
  expect(window.away).toBe(false);
});

it('is maximized again after it was minimized into the tray', () => {
  const window = openWindow();
  windows[0]!.maximize();
  windows[0]!.minimized = true;
  releaseAt(window, PAGE);
  window.open();
  window.pageReady();
  expect(windows[1]!.maximized).toBe(true);

  // Only what the released window had counts.
  windows[1]!.maximized = false;
  windows[1]!.emit('unmaximize');
  windows[1]!.minimized = true;
  releaseAt(window, PAGE);
  window.open();
  window.pageReady();
  expect(windows[2]!.maximized).toBe(false);
});
