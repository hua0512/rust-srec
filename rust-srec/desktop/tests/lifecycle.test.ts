import fs from 'node:fs';
import path from 'node:path';

import { expect, it } from 'vitest';

import {
  closeWindow,
  Home,
  hostPid,
  launch,
  SOON,
  windowVisible,
} from './support';

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

it('opens signed in, hides in the tray and quits with its backend', async () => {
  const home = new Home();
  const { electron, page, exited } = await launch(home);
  await page.getByText('System Overview').waitFor();
  await expect.poll(() => windowVisible(electron), SOON).toBe(true);
  expect(
    await page.evaluate(() => [typeof globalThis.process, 'require' in window]),
  ).toEqual(['undefined', false]);

  await closeWindow(electron);
  await expect.poll(() => windowVisible(electron), SOON).toBe(false);
  const host = await hostPid(electron);
  expect(alive(host)).toBe(true);

  await electron.evaluate(({ app }) => void setImmediate(() => app.quit()));
  expect(await exited).toEqual([0, null]);
  expect(alive(host)).toBe(false);
});

it('explains why the backend cannot start, and closing then quits', async () => {
  const home = new Home();
  fs.mkdirSync(home.dataDir, { recursive: true });
  fs.writeFileSync(
    path.join(home.dataDir, 'srec.db'),
    'not a database'.repeat(99),
  );
  const { electron, page, exited } = await launch(home);
  await page.getByRole('button', { name: /open data/i }).waitFor();
  await expect.poll(() => windowVisible(electron), SOON).toBe(true);
  await closeWindow(electron);
  expect(await exited).toEqual([0, null]);
});
