import { QueryClient } from '@tanstack/react-query';

import { queryKeys } from '@/api/query-keys';
import { UploadTerminalStatus } from '@/api/proto/gen/download_progress_pb.js';
import {
  applyCredentialBlock,
  applyDanmuLink,
  applyUnrecordableFromCheck,
  checkHistoryEntryFromWire,
  handleUploadTerminal,
} from '../WebSocketProvider';

function terminal(status: UploadTerminalStatus) {
  return {
    jobId: 'job-1',
    streamerId: 'streamer-1',
    status,
    error: status === UploadTerminalStatus.FAILED ? 'quota exceeded' : '',
    filesSucceeded: 1,
    filesFailed: status === UploadTerminalStatus.FAILED ? 2 : 0,
  };
}

describe('handleUploadTerminal', () => {
  it.each([UploadTerminalStatus.COMPLETED, UploadTerminalStatus.RETRYING])(
    'removes the live upload and invalidates only its durable records for status %s',
    async (status) => {
      const queryClient = new QueryClient();
      const targetKey = queryKeys.pipeline.jobs.uploads('job-1');
      const otherKey = queryKeys.pipeline.jobs.uploads('job-2');
      queryClient.setQueryData(targetKey, { items: [] });
      queryClient.setQueryData(otherKey, { items: [] });
      const removeUpload = vi.fn();
      const failUpload = vi.fn();

      await handleUploadTerminal(queryClient, terminal(status), {
        removeUpload,
        failUpload,
      });

      expect(removeUpload).toHaveBeenCalledExactlyOnceWith('job-1');
      expect(failUpload).not.toHaveBeenCalled();
      expect(queryClient.getQueryState(targetKey)?.isInvalidated).toBe(true);
      expect(queryClient.getQueryState(otherKey)?.isInvalidated).toBe(false);
    },
  );

  it('keeps a failed upload, with its error, instead of removing it', async () => {
    const removeUpload = vi.fn();
    const failUpload = vi.fn();

    await handleUploadTerminal(
      new QueryClient(),
      terminal(UploadTerminalStatus.FAILED),
      { removeUpload, failUpload },
    );

    expect(removeUpload).not.toHaveBeenCalled();
    expect(failUpload).toHaveBeenCalledExactlyOnceWith({
      jobId: 'job-1',
      streamerId: 'streamer-1',
      error: 'quota exceeded',
      filesSucceeded: 1,
      filesFailed: 2,
    });
  });
});

describe('applyCredentialBlock', () => {
  const streamer = (id: string) => ({
    id,
    name: id,
    url: `https://example.com/${id}`,
    platform_config_id: 'platform-bilibili',
    state: 'NOT_LIVE',
    priority: 'NORMAL',
    enabled: true,
    consecutive_error_count: 0,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    credential_blocked: null,
  });

  it('patches the streamer in every cached list and its own page', () => {
    const queryClient = new QueryClient();
    const listKey = queryKeys.streamers.list({ page: 1 });
    const dashboardKey = queryKeys.streamers.list({ state: 'LIVE' });
    const filtersKey = queryKeys.streamers.filters('blocked');
    const detailKey = queryKeys.streamers.detail('blocked');
    const filters = [{ id: 'filter' }];
    queryClient.setQueryData(listKey, {
      items: [streamer('blocked'), streamer('other')],
      total: 2,
    });
    queryClient.setQueryData(dashboardKey, { items: [streamer('other')] });
    queryClient.setQueryData(filtersKey, filters);
    queryClient.setQueryData(detailKey, streamer('blocked'));
    const dashboardBefore = queryClient.getQueryData(dashboardKey);

    applyCredentialBlock(queryClient, {
      streamerId: 'blocked',
      blocked: true,
      reason: 'login_required',
      platformId: 'platform-bilibili',
      sinceMs: 1_700_000_000_000n,
    });

    const block = {
      reason: 'login_required',
      platform_id: 'platform-bilibili',
      since: new Date(1_700_000_000_000).toISOString(),
    };
    const list = queryClient.getQueryData<{
      items: { id: string; credential_blocked: unknown }[];
      total: number;
    }>(listKey);
    expect(list?.total).toBe(2);
    expect(list?.items.map((item) => item.credential_blocked)).toEqual([
      block,
      null,
    ]);
    expect(
      queryClient.getQueryData<{ credential_blocked: unknown }>(detailKey)
        ?.credential_blocked,
    ).toEqual(block);
    // Lists without the streamer and non-list entries are left alone.
    expect(queryClient.getQueryData(dashboardKey)).toBe(dashboardBefore);
    expect(queryClient.getQueryData(filtersKey)).toBe(filters);

    applyCredentialBlock(queryClient, {
      streamerId: 'blocked',
      blocked: false,
      reason: '',
      platformId: '',
      sinceMs: 0n,
    });
    expect(
      queryClient.getQueryData<{ items: { credential_blocked: unknown }[] }>(
        listKey,
      )?.items[0].credential_blocked,
    ).toBeNull();
  });
});

describe('applyDanmuLink', () => {
  it('applies the outage and the signed-out state independently', () => {
    const queryClient = new QueryClient();
    const key = queryKeys.streamers.detail('streamer-1');
    queryClient.setQueryData(key, { id: 'streamer-1' });
    const link = () => {
      const streamer = queryClient.getQueryData<{
        danmu_down_since?: string | null;
        danmu_signed_out?: boolean;
      }>(key);
      return [streamer?.danmu_down_since, streamer?.danmu_signed_out];
    };

    applyDanmuLink(queryClient, {
      streamerId: 'streamer-1',
      downSinceMs: 1_700_000_000_000n,
      signedOut: true,
    });
    expect(link()).toEqual(['2023-11-14T22:13:20.000Z', true]);

    applyDanmuLink(queryClient, { streamerId: 'streamer-1', signedOut: true });
    expect(link()).toEqual([null, true]);

    applyDanmuLink(queryClient, { streamerId: 'streamer-1', signedOut: false });
    expect(link()).toEqual([null, false]);
  });
});

describe('checkHistoryEntryFromWire and applyUnrecordableFromCheck', () => {
  const wireBase = {
    $typeName: 'download_progress.StreamerCheckRecorded' as const,
    streamerId: 's-1',
    checkedAtMs: 1_700_000_000_000n,
    durationMs: 15,
    outcome: 'offline',
    fatalKind: '',
    filterReason: '',
    errorMessage: '',
    streamsExtracted: 0,
    streamSelectedJson: '',
    title: '',
    category: '',
    viewerCount: 0n,
    streamsExtractedJson: '',
    source: 'individual',
    unrecordableReason: '',
    unrecordableUntilMs: 0n,
    unrecordableAccount: '',
  };

  it('decodes known, absent, and unknown unrecordable reasons from wire frames', () => {
    const plain = checkHistoryEntryFromWire(wireBase);
    expect(plain?.unrecordable_reason).toBeNull();
    expect(plain?.unrecordable_until).toBeNull();

    const banned = checkHistoryEntryFromWire({
      ...wireBase,
      unrecordableReason: 'banned',
      unrecordableUntilMs: 1_700_003_600_000n,
    });
    expect(banned?.unrecordable_reason).toBe('banned');
    expect(banned?.unrecordable_until).toBe(
      new Date(1_700_003_600_000).toISOString(),
    );

    const unknown = checkHistoryEntryFromWire({
      ...wireBase,
      unrecordableReason: 'future_reason',
    });
    expect(unknown?.unrecordable_reason).toBe('unknown');
  });

  it('syncs unrecordable diagnostics to cached streamers and preserves on transient error', () => {
    const queryClient = new QueryClient();
    const listKey = queryKeys.streamers.list({ page: 1 });
    const detailKey = queryKeys.streamers.detail('s-1');
    const baseStreamer = {
      id: 's-1',
      name: 's-1',
      url: 'https://live.bilibili.com/1',
      platform_config_id: 'platform-bilibili',
      state: 'NOT_LIVE',
      priority: 'NORMAL',
      enabled: true,
      consecutive_error_count: 0,
      created_at: '2026-01-01T00:00:00Z',
      updated_at: '2026-01-01T00:00:00Z',
      credential_blocked: null,
      unrecordable: null,
    };
    queryClient.setQueryData(listKey, { items: [baseStreamer], total: 1 });
    queryClient.setQueryData(detailKey, baseStreamer);

    // Unchanged routine offline checks keep existing cache object references intact.
    const listBefore = queryClient.getQueryData(listKey);
    const detailBefore = queryClient.getQueryData(detailKey);
    applyUnrecordableFromCheck(queryClient, 's-1', {
      outcome: 'offline',
      unrecordable_reason: null,
      unrecordable_until: null,
    });
    expect(queryClient.getQueryData(listKey)).toBe(listBefore);
    expect(queryClient.getQueryData(detailKey)).toBe(detailBefore);

    applyUnrecordableFromCheck(
      queryClient,
      's-1',
      {
        outcome: 'offline',
        unrecordable_reason: 'permission_restricted',
        unrecordable_until: null,
      },
      'none',
    );
    const detailWithDiag = queryClient.getQueryData<{ unrecordable: unknown }>(
      detailKey,
    );
    expect(detailWithDiag?.unrecordable).toEqual({
      reason: 'permission_restricted',
      until: null,
      account: 'none',
    });

    // Repeated identical restriction does not churn the cache.
    applyUnrecordableFromCheck(
      queryClient,
      's-1',
      {
        outcome: 'offline',
        unrecordable_reason: 'permission_restricted',
        unrecordable_until: null,
      },
      'none',
    );
    expect(queryClient.getQueryData(detailKey)).toBe(detailWithDiag);

    // Selecting an account changes what the user has to do, not the reason.
    applyUnrecordableFromCheck(
      queryClient,
      's-1',
      {
        outcome: 'offline',
        unrecordable_reason: 'permission_restricted',
        unrecordable_until: null,
      },
      'used',
    );

    // Transient errors leave the last observed room diagnostic in place.
    applyUnrecordableFromCheck(queryClient, 's-1', {
      outcome: 'transient_error',
      unrecordable_reason: null,
      unrecordable_until: null,
    });
    expect(
      queryClient.getQueryData<{ unrecordable: unknown }>(detailKey)
        ?.unrecordable,
    ).toEqual({
      reason: 'permission_restricted',
      until: null,
      account: 'used',
    });

    // Plain offline clears it across both list and detail caches.
    applyUnrecordableFromCheck(queryClient, 's-1', {
      outcome: 'offline',
      unrecordable_reason: null,
      unrecordable_until: null,
    });
    expect(
      queryClient.getQueryData<{ unrecordable: unknown }>(detailKey)
        ?.unrecordable,
    ).toBeNull();
    expect(
      queryClient.getQueryData<{ items: { unrecordable: unknown }[] }>(listKey)
        ?.items[0].unrecordable,
    ).toBeNull();
  });
});
