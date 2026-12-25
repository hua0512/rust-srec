import { expect, it, vi } from 'vitest';

import { handlerEntry } from './links';

vi.mock('electron', () => ({ app: {} }));

it('names a program with special characters so that the desktop finds it', () => {
  expect(handlerEntry('/home/me/My $Apps/100%.AppImage')).toContain(
    'Exec="/home/me/My \\\\$Apps/100%%.AppImage" %u\n',
  );
});
