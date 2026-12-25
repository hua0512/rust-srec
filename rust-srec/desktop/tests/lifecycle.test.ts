import fs from 'node:fs';
import path from 'node:path';

import { expect, it } from 'vitest';

import type { DesktopBridge } from '@bridge';

import {
  answerDialogs,
  closeWindow,
  Home,
  hostPid,
  launch,
  launchAgain,
  launchWithRelay,
  questionsAsked,
  SOON,
  start,
  windowVisible,
} from './support';

const RECORDING = {
  title: 'Something is being recorded',
  message: 'It ends with the app.',
  confirm: 'End it',
  cancel: 'Keep on',
};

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
  // What a command throws reaches the page without Electron's own words.
  expect(
    await page.evaluate(async () => {
      const { rustSrecDesktop } = globalThis as unknown as {
        rustSrecDesktop: DesktopBridge;
      };
      return await rustSrecDesktop
        .invoke('open_external', {})
        .catch((error: Error) => error.message);
    }),
  ).toBe("Missing 'url'.");

  await closeWindow(electron);
  await expect.poll(() => windowVisible(electron), SOON).toBe(false);
  const host = hostPid(electron);
  expect(alive(host)).toBe(true);

  await electron.evaluate(({ app }) => void setImmediate(() => app.quit()));
  expect(await exited).toEqual([0, null]);
  expect(alive(host)).toBe(false);
});

it('starts in the tray with the session and opens when started again', async () => {
  const home = new Home();
  const { electron } = await start(home, { args: ['--minimized'] });
  // The backend opens it after the shell has decided whether to show a window.
  await expect
    .poll(() => fs.existsSync(path.join(home.dataDir, 'srec.db')), SOON)
    .toBe(true);
  expect(await windowVisible(electron)).toBe(false);

  expect(await launchAgain(home)).toBe(0);
  // Playwright does not always attach to a window that opens this late, so
  // `firstWindow` could wait for ever.
  await expect.poll(() => windowVisible(electron), SOON).toBe(true);
});

it('explains why the backend cannot start, and closing then quits', async () => {
  const home = new Home();
  fs.writeFileSync(
    path.join(home.dataDir, 'srec.db'),
    'not a database'.repeat(99),
  );
  // In the tray, nobody would see that nothing is recorded.
  const { electron, page, exited } = await launch(home, {
    args: ['--minimized'],
  });
  await page
    .getByRole('heading', { name: 'The database is damaged.' })
    .waitFor();
  await expect.poll(() => windowVisible(electron), SOON).toBe(true);
  await closeWindow(electron);
  expect(await exited).toEqual([0, null]);
});

it('asks for what it needs on the first start only', async () => {
  const home = new Home(null);
  const first = await launch(home);
  await first.page
    .getByRole('heading', { name: 'Never miss a stream.' })
    .waitFor();
  // It would wait for nobody's streamers in the tray.
  await closeWindow(first.electron);
  expect(await first.exited).toEqual([0, null]);

  const second = await launch(home);
  await second.page.getByRole('button', { name: 'Skip for now' }).click();
  await second.page.getByText('System Overview').waitFor();
  await second.page.reload();
  await second.page.getByText('System Overview').waitFor();
  // The folder that the first page named, not one inside the app's own data.
  expect(fs.existsSync(path.join(home.path, 'Videos/Rust-Srec'))).toBe(true);
});

it('ends without a question when an installer asks for it', async () => {
  const home = new Home();
  const { electron, page, exited, answer } = await launchWithRelay(home);
  await page.getByText('System Overview').waitFor();
  await answer('exit_prompt', RECORDING);
  await answerDialogs(electron, 1);
  expect(await launchAgain(home, '--quit')).toBe(0);
  expect(await exited).toEqual([0, null]);
  // With nothing to end, it does not start the app either.
  expect(await launchAgain(home, '--quit')).toBe(0);
});

it('asks before closing the window ends a recording', async () => {
  const home = new Home({ closeToTray: false, closeChoiceMade: true });
  const { electron, page, exited, answer } = await launchWithRelay(home);
  await page.getByText('System Overview').waitFor();
  await answer('exit_prompt', RECORDING);

  await answerDialogs(electron, 1);
  await closeWindow(electron);
  await expect
    .poll(() => questionsAsked(electron), SOON)
    .toEqual([RECORDING.title]);
  expect(await windowVisible(electron)).toBe(true);

  await answerDialogs(electron, 0);
  await closeWindow(electron);
  expect(await exited).toEqual([0, null]);
});

it('asks once what closing the window does', async () => {
  const home = new Home({});
  const { electron, page, exited } = await launch(home);
  await page.getByText('System Overview').waitFor();

  await closeWindow(electron);
  const question = page.getByRole('dialog', { name: /Keep recording/ });
  await question.getByRole('button', { name: 'Cancel' }).click();
  await question.waitFor({ state: 'hidden' });
  expect(await windowVisible(electron)).toBe(true);

  await closeWindow(electron);
  // A mouse click is confirmed by the page, which stops once it is hidden.
  await question
    .getByRole('button', { name: 'Close window' })
    .dispatchEvent('click');
  await expect.poll(() => windowVisible(electron), SOON).toBe(false);
  expect(JSON.parse(fs.readFileSync(home.settingsFile, 'utf8'))).toMatchObject({
    closeToTray: true,
    closeChoiceMade: true,
  });

  await electron.evaluate(({ app }) => void setImmediate(() => app.quit()));
  expect(await exited).toEqual([0, null]);
});
