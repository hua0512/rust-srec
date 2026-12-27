import type { ElectronApplication, Page } from 'playwright-core';
import { expect, it } from 'vitest';

import {
  clickNotification,
  closeWindow,
  Home,
  hostPid,
  keepWhatIsHanded,
  launch,
  launchAgain,
  launchWithRelay,
  type RunningApp,
  SOON,
  windowVisible,
} from './support';

/**
 * Goes to `route` and has the app wait half a second where it otherwise waits
 * minutes. `addresses` tells what the pages that open after this were asked for.
 */
async function prepare({ electron, page }: RunningApp, route: string) {
  await page.getByText('System Overview').waitFor();
  await electron.evaluate(({ app }) => {
    const wait = globalThis.setTimeout;
    const shortened = (run: () => void, delay?: number) =>
      wait(run, delay && delay >= 60_000 && delay <= 300_000 ? 500 : delay);
    globalThis.setTimeout = Object.assign(shortened, wait);

    const loaded: string[] = [];
    Object.assign(globalThis, { loaded });
    app.on('browser-window-created', (_event, window) => {
      const load = window.loadURL.bind(window);
      window.loadURL = (url, options) => {
        loaded.push(url);
        return load(url, options);
      };
    });
  });
  await page.evaluate((hash) => {
    location.hash = hash;
  }, route);
}

/**
 * Closes the window to the tray once the page has stopped moving. With
 * Playwright attached, a page hidden while it draws can stay blocked until it
 * is shown again, and then answers nobody.
 */
async function putAway({ electron, page }: RunningApp) {
  await page.waitForFunction(() =>
    document
      .getAnimations()
      .every(
        (animation) =>
          animation.playState !== 'running' ||
          animation.effect?.getComputedTiming().endTime === Infinity,
      ),
  );
  await page.evaluate(
    () =>
      new Promise((drawn) =>
        requestAnimationFrame(() => requestAnimationFrame(drawn)),
      ),
  );
  await closeWindow(electron);
}

/** Empties `field` after the call, whose answer a released page cannot send. */
function emptyLater(page: Page, field: string): Promise<void> {
  return page.evaluate((selector) => {
    setTimeout(() => {
      const input = document.querySelector<HTMLInputElement>(selector);
      input?.focus();
      input?.select();
      document.execCommand('delete');
    });
  }, field);
}

/** The addresses that new pages were asked for. */
function addresses(electron: ElectronApplication): Promise<string[]> {
  return electron.evaluate(
    () => (globalThis as unknown as { loaded: string[] }).loaded,
  );
}

function windowCount(electron: ElectronApplication): Promise<number> {
  return electron.evaluate(
    ({ BrowserWindow }) => BrowserWindow.getAllWindows().length,
  );
}

it('ends a page that waits in the tray and opens it where it was', async () => {
  const home = new Home();
  const app = await launch(home);
  const { electron, page } = app;
  const host = hostPid(electron);
  await prepare(app, '#/sessions?search=night');
  await page.getByRole('searchbox').waitFor();
  const address = page.url();

  await putAway(app);
  await expect.poll(() => windowCount(electron), SOON).toBe(0);
  expect(hostPid(electron)).toBe(host);

  const opened = electron.waitForEvent('window', { timeout: SOON.timeout });
  expect(await launchAgain(home)).toBe(0);
  await expect.poll(() => windowVisible(electron), SOON).toBe(true);
  expect(await addresses(electron)).toEqual([address]);
  await (await opened).getByRole('searchbox').waitFor();
});

it('keeps a page with something typed until that is gone', async () => {
  const app = await launch(new Home());
  const { electron, page } = app;
  await prepare(app, '#/downloads');
  await page.locator('#direct-url').fill('https://example.com/live.flv');

  await putAway(app);
  await expect.poll(() => windowVisible(electron), SOON).toBe(false);
  // Several questions later.
  await page.waitForTimeout(3_000);
  expect(await windowCount(electron)).toBe(1);

  await emptyLater(page, '#direct-url');
  await expect.poll(() => windowCount(electron), SOON).toBe(0);
});

it('opens what a notification names instead of where the page was', async () => {
  const app = await launchWithRelay(new Home());
  const { electron, page, emit } = app;
  await keepWhatIsHanded(electron);
  await prepare(app, '#/streamers');
  await page.getByRole('searchbox').waitFor();
  const [start] = page.url().split('#');
  await putAway(app);
  await expect.poll(() => windowCount(electron), SOON).toBe(0);

  await emit('notify', {
    title: 'Recording finished',
    body: '',
    streamerId: null,
    sessionId: 'session-1',
  });
  // Nothing opens the window before the click.
  expect(await windowCount(electron)).toBe(0);
  await clickNotification(electron, 'Recording finished');
  await expect.poll(() => windowVisible(electron), SOON).toBe(true);
  // The page fetches the target itself.
  expect(await addresses(electron)).toEqual([start]);
});
