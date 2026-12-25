import { Menu, nativeImage, Tray, type NativeImage } from 'electron';

import type { TraySnapshot } from './host-protocol';
import { iconPath } from './paths';

/** Two clicks closer together than this are one double-click. */
const DOUBLE_CLICK_MS = 500;

/** More would push the other items off a small screen. */
const STREAMER_LIMIT = 10;
const NAME_LIMIT = 40;

export interface TrayActions {
  toggleWindow(): void;
  openWindow(): void;
  openStreamer(id: string): void;
  openRecordings(): void;
  openLogs(): void;
  openData(): void;
  checkUpdates(): void;
  quit(): void;
}

/**
 * Windows and macOS choose between the 16 px file and its `@2x` version. Panels
 * on Linux scale a single larger one.
 */
function trayIcon(name: string): NativeImage {
  const suffix = process.platform === 'linux' ? '-linux' : '';
  return nativeImage.createFromPath(iconPath(`${name}${suffix}.png`));
}

/** Outside macOS a single `&` underlines the letter after it. */
function menuText(name: string): string {
  const short =
    name.length > NAME_LIMIT ? `${name.slice(0, NAME_LIMIT - 1)}…` : name;
  return process.platform === 'darwin' ? short : short.replaceAll('&', '&&');
}

export class AppTray {
  readonly #actions: TrayActions;
  readonly #tray: Tray;
  readonly #icons = {
    idle: trayIcon('tray'),
    recording: trayIcon('tray-recording'),
  };
  #recording = false;
  /** The menu shown now, to replace it only when it changed. */
  #menu = '';
  #macMenu: Menu | null = null;
  #lastClick = 0;

  constructor(actions: TrayActions) {
    this.#actions = actions;
    this.#tray = new Tray(this.#icons.idle);
    this.#tray.setToolTip('Rust-Srec');
    this.#tray.on('click', () => this.#clicked());
    this.#tray.on('double-click', () => actions.openWindow());
    // Setting the menu on macOS would open it on a left click as well.
    if (process.platform === 'darwin') {
      this.#tray.on('right-click', () => {
        if (this.#macMenu) this.#tray.popUpContextMenu(this.#macMenu);
      });
    }
  }

  update(snapshot: TraySnapshot): void {
    this.#tray.setToolTip(snapshot.tooltip);
    if (snapshot.recording !== this.#recording) {
      this.#recording = snapshot.recording;
      this.#tray.setImage(
        snapshot.recording ? this.#icons.recording : this.#icons.idle,
      );
    }
    // Replacing the menu closes it while it is open on some desktops.
    const contents = JSON.stringify([
      snapshot.status,
      snapshot.streamers.map(({ id, name }) => [id, name]),
      snapshot.menu,
    ]);
    if (contents === this.#menu) return;
    this.#menu = contents;
    const menu = this.#build(snapshot);
    if (process.platform === 'darwin') this.#macMenu = menu;
    else this.#tray.setContextMenu(menu);
  }

  destroy(): void {
    this.#tray.destroy();
  }

  /**
   * A double-click must leave the window open, but it also arrives as single
   * clicks. So a click only toggles the window when none came just before it.
   */
  #clicked(): void {
    const now = Date.now();
    const again = now - this.#lastClick < DOUBLE_CLICK_MS;
    this.#lastClick = now;
    if (again) this.#actions.openWindow();
    else this.#actions.toggleWindow();
  }

  #build({ status, streamers, menu }: TraySnapshot): Menu {
    const actions = this.#actions;
    return Menu.buildFromTemplate([
      { label: status, enabled: false },
      ...streamers.slice(0, STREAMER_LIMIT).map(({ id, name }) => ({
        label: menuText(name),
        click: () => actions.openStreamer(id),
      })),
      { type: 'separator' },
      { label: menu.showHide, click: () => actions.toggleWindow() },
      ...(menu.openRecordings
        ? [
            {
              label: menu.openRecordings,
              click: () => actions.openRecordings(),
            },
          ]
        : []),
      { label: menu.openLogs, click: () => actions.openLogs() },
      { label: menu.openData, click: () => actions.openData() },
      { label: menu.checkUpdates, click: () => actions.checkUpdates() },
      { type: 'separator' },
      { label: menu.quit, click: () => actions.quit() },
    ]);
  }
}
