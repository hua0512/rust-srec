import { expect, it } from 'vitest';

import type { Streamer } from '@/api/schemas/streamer';
import { monitoringState } from './recovery-state';
import { streamerProblem } from './streamer-problem';

it('sends a restricted streamer to its settings only when its account goes unused', () => {
  const fix = (account?: 'unused' | 'used') => {
    const streamer = {
      enabled: true,
      state: 'NOT_LIVE',
      platform_config_id: 'platform-douyin',
      unrecordable: { reason: 'permission_restricted', until: null, account },
    } as Streamer;
    return streamerProblem(streamer, monitoringState(streamer, false, null))
      ?.fix;
  };
  const accounts = { kind: 'accounts', platformId: 'platform-douyin' };

  // The account may be fine; what it is used for is set per streamer.
  expect(fix('unused')).toEqual({ kind: 'settings' });
  expect(fix('used')).toEqual(accounts);
  // An older backend does not say how the account was used.
  expect(fix()).toEqual(accounts);
});
