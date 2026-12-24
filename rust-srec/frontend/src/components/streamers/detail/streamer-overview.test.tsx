import { act, screen } from '@testing-library/react';

import type { Streamer } from '@/api/schemas/streamer';
import { useStreamerLiveState } from '@/components/streamers/card/use-live-state';
import { useDownloadStore } from '@/store/downloads';
import { renderWithProviders } from '@/test/render';
import { StreamerOverview } from './streamer-overview';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));
vi.mock('@/hooks/use-access-token', () => ({ useAccessToken: () => null }));
vi.mock('@/server/functions/sessions', () => ({
  listSessions: async () => ({ items: [], total: 0, limit: 4, offset: 0 }),
}));
vi.mock('./status-check-history', () => ({ StatusCheckHistory: () => null }));

const STREAMER: Streamer = {
  id: 'aurora',
  name: 'Aurora',
  url: 'https://www.twitch.tv/aurora',
  platform_config_id: 'platform-twitch',
  state: 'LIVE',
  group: 'live',
  priority: 'NORMAL',
  enabled: true,
  consecutive_error_count: 0,
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-01T00:00:00Z',
};

function Overview({ streamer }: { streamer: Streamer }) {
  return (
    <StreamerOverview
      streamer={streamer}
      live={useStreamerLiveState(streamer)}
    />
  );
}

afterEach(() => {
  act(() => useDownloadStore.getState().clearAll());
});

it('shows the error that stopped the checks, although none was counted', () => {
  renderWithProviders(
    <Overview
      streamer={{
        ...STREAMER,
        state: 'FATAL_ERROR',
        group: 'attention',
        last_error: 'The channel is region locked',
      }}
    />,
  );
  expect(screen.getByText('The channel is region locked')).toBeInTheDocument();
});

it('waits for the list of downloads before it says that none runs', () => {
  renderWithProviders(<Overview streamer={STREAMER} />);
  expect(screen.queryByText('Recording is about to start')).toBeNull();

  act(() => useDownloadStore.getState().setSnapshot([], []));

  expect(screen.getByText('Recording is about to start')).toBeVisible();
});
