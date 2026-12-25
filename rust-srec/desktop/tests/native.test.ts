import type { ElectronApplication } from 'playwright-core';
import { expect, it } from 'vitest';

import {
  answerDialogs,
  clickNotification,
  closeWindow,
  type Handed,
  Home,
  keepWhatIsHanded,
  launch,
  launchWithRelay,
  SOON,
  windowVisible,
} from './support';

const TRAY = {
  recording: true,
  tooltip: 'Recording',
  status: 'Recording: 1 stream',
  streamers: [
    {
      id: 'streamer-1',
      name: 'Rock & Roll',
      avatarUrl: null,
      startedAt: 0,
      sizeBytes: 0,
    },
  ],
  menu: {
    showHide: 'Show',
    openRecordings: null,
    openLogs: 'Logs',
    openData: 'Data',
    checkUpdates: 'Updates',
    quit: 'Quit',
  },
};

/** Clicks an item of the tray menu once it is there. */
async function clickTray(electron: ElectronApplication, name: string) {
  await expect
    .poll(
      () =>
        electron.evaluate((_electron, label) => {
          const { menu } = globalThis as unknown as Handed;
          const item = menu?.items.find((each) => each.label === label);
          item?.click();
          return item !== undefined;
        }, name),
      SOON,
    )
    .toBe(true);
}

it('opens what a click on the tray menu or on a notification names', async () => {
  const { electron, page, emit, answer } = await launchWithRelay(new Home());
  await page.getByText('System Overview').waitFor();
  await keepWhatIsHanded(electron);
  await closeWindow(electron);
  await expect.poll(() => windowVisible(electron), SOON).toBe(false);

  await emit('tray', TRAY);
  await clickTray(electron, 'Rock && Roll');
  await page.waitForURL('**/streamers/streamer-1');
  expect(await windowVisible(electron)).toBe(true);

  await emit('notify', {
    title: 'Recording finished',
    body: 'Rock & Roll',
    streamerId: 'streamer-1',
    sessionId: 'session-1',
  });
  await clickNotification(electron, 'Recording finished');
  await page.waitForURL('**/sessions/session-1');

  // The page, though visible, says nothing when there is no newer version.
  await answer('check_for_updates_from_tray', {
    info: null,
    notification: {
      title: 'No newer version',
      body: '',
      streamerId: null,
      sessionId: null,
    },
  });
  await clickTray(electron, 'Updates');
  await clickNotification(electron, 'No newer version');
});

it('minimizes instead of hiding where the desktop shows no tray icons', async () => {
  const { electron, page, emit } = await launchWithRelay(new Home(), {
    env: { WAYLAND_DISPLAY: 'none' },
  });
  await page.getByText('System Overview').waitFor();
  await keepWhatIsHanded(electron);
  // Without a window manager, as on test machines, nothing gets minimized.
  await electron.evaluate(({ BrowserWindow }) => {
    const [window] = BrowserWindow.getAllWindows();
    if (window) {
      window.minimize = () => void Object.assign(globalThis, { minimized: 1 });
    }
  });
  // An icon that goes away again, as when a panel ends.
  await emit('tray-area', { shown: true });
  await emit('tray', TRAY);
  await clickTray(electron, 'Rock && Roll');
  await emit('tray-area', { shown: false });
  await emit('notify', {
    title: 'After the icon',
    body: '',
    streamerId: null,
    sessionId: null,
  });
  await clickNotification(electron, 'After the icon');
  await closeWindow(electron);
  await expect
    .poll(() => electron.evaluate(() => 'minimized' in globalThis), SOON)
    .toBe(true);
  expect(await windowVisible(electron)).toBe(true);
});

it('offers a way out when the page keeps crashing', async () => {
  const { electron, page, exited } = await launch(new Home());
  await page.getByText('System Overview').waitFor();
  // The last button quits.
  await answerDialogs(electron, 2);
  await electron.evaluate(({ BrowserWindow }) => {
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
