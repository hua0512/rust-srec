import { expect, it } from 'vitest';

import { Home, hostPid, launch } from './support';

it('starts a killed backend again behind the open page', async () => {
  const { electron, page } = await launch(new Home());
  await page.getByText('System Overview').waitFor();
  const loadedAt = await page.evaluate(() => performance.timeOrigin);
  const first = await hostPid(electron);

  process.kill(first, 'SIGKILL');
  await page.getByText('starting again').waitFor();
  await page.getByText('starting again').waitFor({ state: 'detached' });

  expect(await hostPid(electron)).not.toBe(first);
  expect(await page.evaluate(() => performance.timeOrigin)).toBe(loadedAt);
  await page.getByRole('link', { name: 'Streamers' }).first().click();
  await page.getByText('No streamers', { exact: false }).first().waitFor();
});
