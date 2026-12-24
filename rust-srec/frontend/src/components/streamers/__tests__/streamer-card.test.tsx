import { act, screen } from '@testing-library/react';

import type { Streamer } from '@/api/schemas/streamer';
import { renderWithProviders } from '@/test/render';
import { StreamerCard } from '../streamer-card';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));

afterEach(() => {
  vi.useRealTimers();
});

it('stops showing a pause once it has run out', () => {
  vi.useFakeTimers();
  const streamer: Streamer = {
    id: 'streamer-1',
    name: 'Streamer One',
    url: 'https://live.bilibili.com/1',
    platform_config_id: 'platform-bilibili',
    state: 'NOT_LIVE',
    priority: 'NORMAL',
    enabled: true,
    consecutive_error_count: 3,
    disabled_until: new Date(Date.now() + 60_000).toISOString(),
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  };
  renderWithProviders(
    <StreamerCard streamer={streamer} onDelete={vi.fn()} onToggle={vi.fn()} />,
  );
  expect(screen.getByText('Temporarily Paused')).toBeInTheDocument();

  act(() => {
    vi.advanceTimersByTime(61_000);
  });

  expect(screen.queryByText('Temporarily Paused')).not.toBeInTheDocument();
  expect(screen.getByText('Offline')).toBeInTheDocument();
});
