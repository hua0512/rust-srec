import path from 'node:path';

import { BrowserWindow, dialog, nativeTheme } from 'electron';

import type { DesktopEvent } from '@bridge';

import { logProblem } from './log';
import { showContextMenus } from './menus';
import { iconPath, pageUrl, routeOf } from './paths';
import { confineToPage } from './security';
import { text } from './texts';

/**
 * How long a new window waits for the page's first content. After that it is
 * shown as it is, so a click on the icon never seems to do nothing.
 */
const SHOW_LIMIT_MS = 1_500;

/** A page that crashes more often within a minute is not loaded again by itself. */
const RELOAD_LIMIT = 3;
const CRASH_WINDOW_MS = 60_000;

export interface WindowOptions {
  backendUrl: () => string | null | undefined;
  /** What the close button does: hide the window, or quit the app. */
  onClose: () => void;
  onMinimize: () => void;
  /** `away` changed. */
  onAway: () => void;
  /** The page cannot be shown. `reload` tries again. */
  onBroken: () => void;
}

/**
 * The app's only window. It is created when it is first opened, and again when
 * it is opened after `release`.
 */
export class MainWindow {
  readonly #options: WindowOptions;
  #window: BrowserWindow | null = null;
  /** Shown once the page has something to show. */
  #opening = false;
  /** Put away with `hide`, as opposed to minimized or hidden by the system. */
  #away = false;
  /** Where a released page was. Only kept in memory. */
  #route = '';
  /** The size the window has, or has again once it is no longer minimized. */
  #maximized = false;
  /** Electron saved a released window without that size. */
  #maximizeNext = false;
  #pageReady = false;
  /** The page is being replaced on purpose, so its unsaved edits go. */
  #replacing = false;
  #crashes: number[] = [];
  #broken = false;
  #showTimer: NodeJS.Timeout | undefined;

  constructor(options: WindowOptions) {
    this.#options = options;
  }

  get visible(): boolean {
    return this.#window?.isVisible() ?? false;
  }

  /** Whether there is a window that waits to be opened again. */
  get away(): boolean {
    return this.#away && this.#window !== null;
  }

  /** Whether the page has drawn its first content. */
  get ready(): boolean {
    return this.#pageReady;
  }

  /** The window to attach a dialog to, if the user can see it. */
  get visibleWindow(): BrowserWindow | undefined {
    return this.visible ? (this.#window ?? undefined) : undefined;
  }

  /** Brings the window to the user. */
  open(): void {
    this.#setAway(false);
    this.#window ??= this.#create();
    if (this.#broken) this.reload();
    if (this.#pageReady || this.visible) {
      this.#show();
      return;
    }
    if (this.#opening) return;
    this.#opening = true;
    this.#showTimer = setTimeout(() => this.#show(), SHOW_LIMIT_MS);
  }

  /** Puts a window that was not opened yet among the minimized ones. */
  openMinimized(): void {
    if (this.#window) return;
    this.#window = this.#create();
    this.#window.showInactive();
    this.#window.minimize();
  }

  minimize(): void {
    this.#window?.minimize();
  }

  hide(): void {
    clearTimeout(this.#showTimer);
    this.#opening = false;
    this.#setAway(true);
    const window = this.#window;
    if (process.platform === 'darwin' && window?.isFullScreen()) {
      // Hidden in full screen, a window leaves its empty space behind.
      window.once('leave-full-screen', () => {
        // It may have been opened again in the meantime.
        if (this.#away) window.hide();
      });
      window.setFullScreen(false);
      return;
    }
    window?.hide();
  }

  toggle(): void {
    if (this.visible && !this.#window?.isMinimized()) this.hide();
    else this.open();
  }

  /** The page has drawn its first content. */
  pageReady(): void {
    this.#pageReady = true;
    if (this.#opening) this.#show();
  }

  /** Loads the page from the start, for example for another backend. */
  reload(): void {
    this.forgetRoute();
    if (!this.#window) return;
    this.#replacing = true;
    this.#broken = false;
    this.#crashes = [];
    this.#load(this.#window);
  }

  /**
   * Ends the page and its process. The next `open` starts a new one where this
   * one was. It asks nothing, so unsaved edits have to be ruled out before.
   */
  release(): void {
    const window = this.#window;
    if (!window) return;
    this.#route = routeOf(window.webContents.getURL());
    this.#maximizeNext = window.isMinimized() && this.#maximized;
    this.#window = null;
    this.#pageReady = false;
    this.#crashes = [];
    this.#setAway(false);
    window.destroy();
  }

  /** Has the next page start from the beginning. */
  forgetRoute(): void {
    this.#route = '';
  }

  send(event: DesktopEvent, payload?: unknown): void {
    this.#window?.webContents.send('desktop:event', event, payload);
  }

  #setAway(away: boolean): void {
    if (this.#away === away) return;
    this.#away = away;
    this.#options.onAway();
  }

  #create(): BrowserWindow {
    const window = new BrowserWindow({
      // Needed for `windowStatePersistence`.
      name: 'main',
      windowStatePersistence: true,
      width: 1280,
      height: 1024,
      minWidth: 800,
      minHeight: 600,
      show: false,
      title: 'Rust-Srec',
      icon: process.platform === 'linux' ? iconPath('icon.png') : undefined,
      backgroundColor: nativeTheme.shouldUseDarkColors ? '#09090b' : '#ffffff',
      webPreferences: {
        preload: path.join(import.meta.dirname, 'preload.cjs'),
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false,
        spellcheck: false,
      },
    });
    window.setMenuBarVisibility(false);

    window.on('close', (event) => {
      event.preventDefault();
      this.#options.onClose();
    });
    window.on('minimize', () => this.#options.onMinimize());
    window.on('show', () => {
      this.#maximized = window.isMaximized();
      this.#setAway(false);
    });
    window.on('maximize', () => (this.#maximized = true));
    // Minimizing a maximized window does not emit it.
    window.on('unmaximize', () => (this.#maximized = false));

    const contents = window.webContents;
    confineToPage(contents, this.#options.backendUrl);
    showContextMenus(contents);
    contents.on('did-navigate', () => {
      this.#replacing = false;
    });
    contents.on('will-prevent-unload', (event) => {
      if (this.#replacing) {
        event.preventDefault();
        return;
      }
      const choice = dialog.showMessageBoxSync(window, {
        type: 'question',
        message: text('unsavedTitle'),
        detail: text('unsavedMessage'),
        buttons: [text('leave'), text('stay')],
        defaultId: 1,
        cancelId: 1,
        noLink: true,
      });
      if (choice === 0) event.preventDefault();
    });
    contents.on('render-process-gone', (_event, { reason }) => {
      if (reason === 'clean-exit' || window !== this.#window) return;
      logProblem('The page ended by itself:', reason);
      const now = Date.now();
      this.#crashes = this.#crashes.filter((at) => now - at < CRASH_WINDOW_MS);
      this.#crashes.push(now);
      if (this.#crashes.length <= RELOAD_LIMIT) this.#load(window);
      else this.#gaveUp();
    });

    this.#load(window, this.#route);
    this.forgetRoute();
    return window;
  }

  #load(window: BrowserWindow, route = ''): void {
    this.#pageReady = false;
    window.loadURL(pageUrl() + route).catch((error: NodeJS.ErrnoException) => {
      // Loading it again ends an earlier try, and so does releasing it.
      if (error.code === 'ERR_ABORTED' || window !== this.#window) return;
      logProblem('Could not load the page:', error);
      this.#gaveUp();
    });
  }

  /** Behind the user's back this waits until the window is opened again. */
  #gaveUp(): void {
    this.#broken = true;
    if (this.visible || this.#opening) this.#options.onBroken();
  }

  #show(): void {
    clearTimeout(this.#showTimer);
    this.#opening = false;
    const window = this.#window;
    if (!window) return;
    if (window.isMinimized()) window.restore();
    window.show();
    if (this.#maximizeNext) window.maximize();
    this.#maximizeNext = false;
    window.focus();
  }
}
