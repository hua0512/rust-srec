import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { eventTypeMeta } from '../notification-event-types';

// vitest's root is the frontend package dir (where vitest.config.ts lives).
const catalog = readFileSync(
  resolve(process.cwd(), '../crates/srec-notify/src/events/catalog.rs'),
  'utf8',
);

it('describes every event type the backend offers', () => {
  const offered = [...catalog.matchAll(/^ {8}event_type: "(\w+)"/gm)].map(
    ([, eventType]) => eventType,
  );
  expect(offered).toContain('stream_online');

  const missing = offered.filter((type) => !eventTypeMeta(type).description);
  expect(missing).toEqual([]);
});
