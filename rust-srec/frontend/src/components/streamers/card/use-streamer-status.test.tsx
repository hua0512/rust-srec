import type { ReactNode } from 'react';
import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { CredentialBlock, Streamer } from '@/api/schemas/streamer';
import type { QueuedEntry } from '@/store/downloads';
import { monitoringState } from './recovery-state';
import { useStreamerStatus } from './use-streamer-status';
import { providersWrapper, renderWithProviders } from '@/test/render';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));

const loginRequired: CredentialBlock = {
  reason: 'login_required',
  platform_id: 'platform-bilibili',
  since: '2026-10-01T00:00:00Z',
};

function streamer(overrides: Partial<Streamer> = {}): Streamer {
  return {
    id: 'streamer-1',
    name: 'Streamer One',
    url: 'https://live.bilibili.com/1',
    platform_config_id: 'platform-bilibili',
    state: 'NOT_LIVE',
    group: 'waiting',
    priority: 'NORMAL',
    enabled: true,
    consecutive_error_count: 0,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    credential_blocked: loginRequired,
    ...overrides,
  };
}

function status(
  value: Streamer,
  {
    hasActiveDownload = false,
    hasRecoverySignal = false,
    queuedEntry,
  }: {
    hasActiveDownload?: boolean;
    hasRecoverySignal?: boolean;
    queuedEntry?: QueuedEntry;
  } = {},
) {
  const { result } = renderHook(
    () =>
      useStreamerStatus(
        value,
        monitoringState(value, hasRecoverySignal, new Date()),
        hasActiveDownload,
        queuedEntry,
      ),
    { wrapper: providersWrapper() },
  );
  return result.current;
}

function text(node: ReactNode) {
  return renderWithProviders(node).container.textContent;
}

const queued: QueuedEntry = {
  streamerId: 'streamer-1',
  sessionId: 'session-1',
  streamerName: 'Streamer One',
  engineType: 'mesio',
  queuedAtMs: 1n,
  isHighPriority: false,
};

describe('useStreamerStatus credential blocks', () => {
  it('replaces offline, queued and download-less live states', () => {
    expect(text(status(streamer()).label)).toBe('Account needs login');
    expect(text(status(streamer({ state: 'LIVE' })).label)).toBe(
      'Account needs login',
    );
    expect(
      text(status(streamer({ state: 'LIVE' }), { queuedEntry: queued }).label),
    ).toBe('Account needs login');
    expect(
      text(
        status(
          streamer({
            credential_blocked: {
              ...loginRequired,
              reason: 'profiles_disabled',
            },
          }),
        ).label,
      ),
    ).toBe('Accounts disabled');
    for (const [reason, label] of [
      ['attempts_exhausted', 'Accounts failing'],
      ['bound_profile_unavailable', 'Account unavailable'],
      ['unknown', 'Account unavailable'],
    ] as const)
      expect(
        text(
          status(streamer({ credential_blocked: { ...loginRequired, reason } }))
            .label,
        ),
      ).toBe(label);
  });

  it('keeps states that matter more', () => {
    // A running recording keeps its account.
    expect(
      text(
        status(streamer({ state: 'LIVE' }), { hasActiveDownload: true }).label,
      ),
    ).toBe('Recording');
    expect(
      text(
        status(
          streamer({
            state: 'LIVE',
            consecutive_error_count: 1,
          }),
          { hasActiveDownload: true, hasRecoverySignal: true },
        ).label,
      ),
    ).toBe('Recovering');
    expect(
      text(status(streamer({ state: 'DISABLED', enabled: false })).label),
    ).toBe('Disabled');
    expect(
      text(
        status(
          streamer({
            state: 'TEMPORAL_DISABLED',
            disabled_until: new Date(Date.now() + 60_000).toISOString(),
          }),
        ).label,
      ),
    ).toBe('Temporarily Paused');
    expect(text(status(streamer({ state: 'NOT_FOUND' })).label)).toBe(
      'Streamer not found',
    );
  });
});

describe('useStreamerStatus pause', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('counts down in an open tooltip', () => {
    vi.useFakeTimers();
    const paused = status(
      streamer({
        credential_blocked: null,
        disabled_until: new Date(Date.now() + 30 * 60_000).toISOString(),
      }),
    );
    const { container } = renderWithProviders(paused.tooltip);
    expect(container).toHaveTextContent('in 30 minutes');

    act(() => {
      vi.advanceTimersByTime(10 * 60_000);
    });

    expect(container).toHaveTextContent('in 20 minutes');
  });
});

describe('useStreamerStatus unrecordable room diagnostics', () => {
  it('overrides plain offline while yielding to credential blocks and disabled state', () => {
    const restricted = status(
      streamer({
        credential_blocked: null,
        unrecordable: { reason: 'banned', until: null },
      }),
    );
    expect(text(restricted.label)).toBe('Room locked');

    // Credential block takes precedence over room restrictions.
    expect(
      text(
        status(
          streamer({
            credential_blocked: loginRequired,
            unrecordable: { reason: 'banned', until: null },
          }),
        ).label,
      ),
    ).toBe('Account needs login');

    // A disabled streamer is not checked at all.
    expect(
      text(
        status(
          streamer({
            state: 'DISABLED',
            enabled: false,
            credential_blocked: null,
            unrecordable: { reason: 'banned', until: null },
          }),
        ).label,
      ),
    ).toBe('Disabled');
  });
});
