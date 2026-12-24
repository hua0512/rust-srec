import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from '@tanstack/react-router';
import { screen, within } from '@testing-library/react';

import type { Streamer } from '@/api/schemas/streamer';
import { useStreamerLiveState } from '@/components/streamers/card/use-live-state';
import { renderWithProviders } from '@/test/render';
import { StreamerHeader, type StreamerTabName } from './streamer-header';

const streamer: Streamer = {
  id: 'aurora',
  name: 'Aurora',
  url: 'https://www.twitch.tv/aurora',
  platform_config_id: 'platform-twitch',
  state: 'NOT_LIVE',
  group: 'waiting',
  priority: 'NORMAL',
  enabled: true,
  consecutive_error_count: 0,
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-01T00:00:00Z',
};

function Header({ tab }: { tab: StreamerTabName }) {
  const live = useStreamerLiveState(streamer);
  return (
    <StreamerHeader
      streamer={streamer}
      live={live}
      tab={tab}
      onToggle={() => {}}
      onDelete={() => {}}
    />
  );
}

it.each<[string, StreamerTabName, string]>([
  ['Overview', undefined, '/streamers/aurora'],
  ['Recordings', 'recordings', '/streamers/aurora?tab=recordings&page=2'],
  ['Settings', 'settings', '/streamers/aurora?tab=settings&stage=session'],
])('marks only %s as open', async (name, tab, address) => {
  const rootRoute = createRootRoute();
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      createRoute({
        getParentRoute: () => rootRoute,
        path: '/streamers/$id/',
        component: () => <Header tab={tab} />,
      }),
    ]),
    history: createMemoryHistory({ initialEntries: [address] }),
  });
  renderWithProviders(<RouterProvider router={router} />);

  const tabs = await screen.findByRole('navigation', { name: 'Aurora' });
  const open = within(tabs)
    .getAllByRole('link')
    .filter((link) => link.getAttribute('aria-current') === 'page');
  expect(open.map((link) => link.textContent)).toEqual([name]);
});
