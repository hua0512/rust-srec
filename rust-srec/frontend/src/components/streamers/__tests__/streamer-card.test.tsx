import { act, fireEvent, screen } from '@testing-library/react';

import type { Streamer } from '@/api/schemas/streamer';
import { renderWithProviders } from '@/test/render';
import { useDownloadStore } from '@/store/downloads';
import { StreamerCard } from '../streamer-card';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));

afterEach(() => {
  vi.useRealTimers();
  act(() => useDownloadStore.getState().clearAll());
});

const STREAMER: Streamer = {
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
};

it('names the stream in the tooltip of a live badge', async () => {
  renderWithProviders(
    <StreamerCard
      streamer={{ ...STREAMER, state: 'LIVE', group: 'live' }}
      title="Morning coffee talk"
      onDelete={vi.fn()}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.queryByText('Morning coffee talk')).toBeNull();

  fireEvent.pointerMove(screen.getByText('Live'), { pointerType: 'mouse' });

  expect(await screen.findByRole('tooltip')).toHaveTextContent(
    'Morning coffee talk',
  );
});

it('stops showing a pause once it has run out', () => {
  vi.useFakeTimers();
  const streamer: Streamer = {
    ...STREAMER,
    group: 'attention',
    consecutive_error_count: 3,
    disabled_until: new Date(Date.now() + 60_000).toISOString(),
  };
  renderWithProviders(
    <StreamerCard streamer={streamer} onDelete={vi.fn()} onToggle={vi.fn()} />,
  );
  expect(screen.getByText('Temporarily Paused')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Check now' })).toBeVisible();

  act(() => {
    vi.advanceTimersByTime(61_000);
  });

  expect(screen.queryByText('Temporarily Paused')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Check now' })).toBeNull();
  expect(screen.getByText('Streamer One')).toBeInTheDocument();
});

it('takes the word of the server for a recording until the downloads are listed', () => {
  renderWithProviders(
    <StreamerCard
      streamer={{
        ...STREAMER,
        state: 'LIVE',
        group: 'live',
        credential_blocked: {
          reason: 'login_required',
          platform_id: 'platform-bilibili',
          since: '2026-01-01T00:00:00Z',
        },
      }}
      onDelete={vi.fn()}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByText('Recording')).toBeInTheDocument();
  expect(screen.queryByRole('link', { name: 'Manage accounts' })).toBeNull();

  act(() => useDownloadStore.getState().setSnapshot([], []));

  expect(screen.queryByText('Recording')).toBeNull();
  expect(screen.getByRole('link', { name: 'Manage accounts' })).toBeVisible();
});

it('names the output folder as the problem while checks pause for it', () => {
  renderWithProviders(
    <StreamerCard
      streamer={{
        ...STREAMER,
        state: 'OUT_OF_SPACE',
        group: 'attention',
        disabled_until: new Date(Date.now() + 60_000).toISOString(),
      }}
      onDelete={vi.fn()}
      onToggle={vi.fn()}
    />,
  );
  expect(
    screen.getByText(/output folder is full or unavailable/),
  ).toBeVisible();
});
