import fs from 'node:fs';
import path from 'node:path';

import { expect, it, vi } from 'vitest';

import {
  closeWindow,
  Home,
  launch,
  launchAgain,
  SOON,
  windowVisible,
} from './support';

it('hands a license link to the app that already runs', async () => {
  const home = new Home();
  const { electron, page } = await launch(home);
  await page.getByText('System Overview').waitFor();
  await closeWindow(electron);
  await expect.poll(() => windowVisible(electron), SOON).toBe(false);

  const token = 'rsl1.eyJsaWMiOiJ0ZXN0In0.c2lnbmF0dXJl';
  expect(await launchAgain(home, `rust-srec://license?token=${token}`)).toBe(0);
  // Which of the two depends on whether the backend was built with a license key.
  await page
    .getByText(/Activate license\?|does not support license management/)
    .waitFor();
  expect(await windowVisible(electron)).toBe(true);
});

it('saves files of the page and opens foreign links in the browser', async () => {
  const home = new Home();
  const downloads = path.join(home.path, 'Downloads');
  const { electron, page } = await launch(home);
  await page.getByText('System Overview').waitFor();
  const address = page.url();
  await electron.evaluate(({ app, shell }, folder) => {
    app.setPath('downloads', folder);
    const opened: string[] = [];
    Object.assign(globalThis, { opened });
    shell.openExternal = async (url) => void opened.push(url);
  }, downloads);

  await page.evaluate(() => {
    window.open('https://example.com/new-window');
    window.open('file:///etc/passwd');
    location.href = 'https://example.com/navigation';
  });
  await vi.waitFor(async () => {
    expect(
      await electron.evaluate(
        () => (globalThis as unknown as { opened: string[] }).opened,
      ),
    ).toEqual([
      'https://example.com/new-window',
      'https://example.com/navigation',
    ]);
  }, SOON);
  expect(page.url()).toBe(address);

  for (const text of ['first', 'second']) {
    await page.evaluate((content) => {
      const link = document.createElement('a');
      link.href = URL.createObjectURL(new Blob([content]));
      link.download = 'notes.txt';
      link.click();
    }, text);
  }
  await vi.waitFor(() => {
    const files = fs.readdirSync(downloads).toSorted();
    expect(files).toEqual(['notes (1).txt', 'notes.txt']);
    expect(
      files.map((file) => fs.readFileSync(path.join(downloads, file), 'utf8')),
    ).toEqual(['second', 'first']);
  }, SOON);
});
