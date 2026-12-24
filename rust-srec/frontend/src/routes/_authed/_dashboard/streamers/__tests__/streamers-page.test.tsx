import type { ComponentType } from 'react';
import { fireEvent, screen, waitFor } from '@testing-library/react';

import type { Streamer } from '@/api/schemas/streamer';
import { Route } from '../index.lazy';
import { listStreamers } from '@/server/functions/streamers';
import { renderWithProviders } from '@/test/render';

const search = vi.hoisted(() => ({ current: {} as { state?: string } }));

vi.mock('@tanstack/react-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@tanstack/react-router')>()),
  Link: (await import('@/test/router')).MockLink,
  useNavigate: () => vi.fn(),
  createLazyFileRoute: () => (options: object) => ({
    ...options,
    useSearch: () => search.current,
  }),
}));
vi.mock('@/server/functions/streamers');
vi.mock('@/server/functions/config');
vi.mock('@/components/shared/bigo-notifications', () => ({
  BigoNotificationsAlert: () => null,
}));

const Page = (Route as unknown as { component: ComponentType }).component;

function pageOf(name: string) {
  const streamer: Streamer = {
    id: name,
    name,
    url: 'https://live.bilibili.com/1',
    platform_config_id: 'platform-bilibili',
    state: 'NOT_LIVE',
    priority: 'NORMAL',
    enabled: true,
    consecutive_error_count: 0,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  };
  return { items: [streamer], total: 1, limit: 24, offset: 0 };
}

it('selects no streamer of the previous filter while the next one loads', async () => {
  vi.mocked(listStreamers).mockResolvedValueOnce(pageOf('Old'));
  const { rerender } = renderWithProviders(<Page />);
  await screen.findByText('Old');
  fireEvent.click(screen.getByRole('button', { name: 'Select streamers' }));
  const selectPage = screen.getByRole('button', {
    name: 'Select current page',
  });
  expect(selectPage).toBeEnabled();

  let load!: (page: ReturnType<typeof pageOf>) => void;
  vi.mocked(listStreamers).mockReturnValueOnce(
    new Promise((resolve) => {
      load = resolve;
    }),
  );
  search.current = { state: 'LIVE' };
  rerender(<Page />);

  expect(screen.getByText('Old').closest('[inert]')).not.toBeNull();
  expect(selectPage).toBeDisabled();

  load(pageOf('New'));
  await screen.findByText('New');
  expect(screen.getByText('New').closest('[inert]')).toBeNull();
  await waitFor(() => expect(selectPage).toBeEnabled());
});

it('suggests changing filters only when a filter is active', async () => {
  vi.mocked(listStreamers).mockResolvedValue({
    items: [],
    total: 0,
    limit: 24,
    offset: 0,
  });
  search.current = {};
  const { rerender } = renderWithProviders(<Page />);
  expect(await screen.findByText('No streamers yet')).toBeInTheDocument();

  search.current = { state: 'LIVE' };
  rerender(<Page />);
  expect(await screen.findByText('No streamers found')).toBeInTheDocument();
});
