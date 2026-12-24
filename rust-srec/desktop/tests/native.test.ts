import { expect, it } from 'vitest';

import {
  closeWindow,
  Home,
  launch,
  launchWithEvents,
  SOON,
  windowVisible,
} from './support';

const MENU = {
  showHide: 'Show',
  openRecordings: null,
  openLogs: 'Logs',
  openData: 'Data',
  checkUpdates: 'Updates',
  quit: 'Quit',
};

it('opens what a click on the tray menu or on a notification names', async () => {
  const { electron, page, emit } = await launchWithEvents(new Home());
  await page.getByText('System Overview').waitFor();
  // Neither can be clicked from here, so keep what the app hands to the system.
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
  await closeWindow(electron);
  await expect.poll(() => windowVisible(electron), SOON).toBe(false);

  emit('tray', {
    recording: true,
    tooltip: 'Recording',
    status: 'Recording: 1 stream',
    streamers: [{ id: 'streamer-1', name: 'Rock & Roll' }],
    menu: MENU,
  });
  await expect
    .poll(
      () =>
        electron.evaluate(() => {
          const { menu } = globalThis as unknown as { menu?: Electron.Menu };
          const item = menu?.items.find(
            ({ label }) => label === 'Rock && Roll',
          );
          item?.click();
          return item !== undefined;
        }),
      SOON,
    )
    .toBe(true);
  await page.waitForURL('**/streamers/streamer-1');
  expect(await windowVisible(electron)).toBe(true);

  emit('notify', {
    title: 'Recording finished',
    body: 'Rock & Roll',
    streamerId: 'streamer-1',
    sessionId: 'session-1',
  });
  await expect
    .poll(
      () =>
        electron.evaluate(() => {
          const { notification } = globalThis as unknown as {
            notification?: Electron.Notification;
          };
          return notification?.emit('click') ?? false;
        }),
      SOON,
    )
    .toBe(true);
  await page.waitForURL('**/sessions/session-1');
});

it('minimizes instead of hiding where the desktop shows no tray icons', async () => {
  const { electron, page, emit } = await launchWithEvents(new Home(), {
    WAYLAND_DISPLAY: 'none',
  });
  await page.getByText('System Overview').waitFor();
  // Without a window manager, as on test machines, nothing gets minimized.
  await electron.evaluate(({ BrowserWindow }) => {
    const [window] = BrowserWindow.getAllWindows();
    if (window) {
      window.minimize = () => void Object.assign(globalThis, { minimized: 1 });
    }
  });
  emit('tray-area', { shown: false });
  await closeWindow(electron);
  await expect
    .poll(() => electron.evaluate(() => 'minimized' in globalThis), SOON)
    .toBe(true);
  expect(await windowVisible(electron)).toBe(true);
});

it('offers a way out when the page keeps crashing', async () => {
  const { electron, page, exited } = await launch(new Home());
  await page.getByText('System Overview').waitFor();
  await electron.evaluate(({ BrowserWindow, dialog }) => {
    dialog.showMessageBox = async () => {
      // The last button quits.
      return { response: 2, checkboxChecked: false };
    };
    const contents = BrowserWindow.getAllWindows()[0]?.webContents;
    const crash = () => {
      const pid = contents?.getOSProcessId();
      if (pid) process.kill(pid, 'SIGKILL');
    };
    contents?.on('did-finish-load', crash);
    setImmediate(crash);
  });
  expect(await exited).toEqual([0, null]);
});
