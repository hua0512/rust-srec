import type { ComponentType } from 'react';
import { fireEvent, screen, waitFor } from '@testing-library/react';

import type { Streamer, StreamerGroup } from '@/api/schemas/streamer';
import { Route } from '../index.lazy';
import { listStreamers } from '@/server/functions/streamers';
import { renderWithProviders } from '@/test/render';

const search = vi.hoisted(() => ({ current: {} as { group?: StreamerGroup } }));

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
vi.mock('@/server/functions/sessions');
vi.mock('@/components/shared/bigo-notifications', () => ({
  BigoNotificationsAlert: () => null,
}));

const Page = (Route as unknown as { component: ComponentType }).component;

const NO_COUNTS = { live: 0, attention: 0, waiting: 0, disabled: 0 };

function streamer(name: string, group: StreamerGroup = 'waiting'): Streamer {
  return {
    id: name,
    name,
    url: 'https://live.bilibili.com/1',
    platform_config_id: 'platform-bilibili',
    state: group === 'disabled' ? 'DISABLED' : 'NOT_LIVE',
    group,
    priority: 'NORMAL',
    enabled: group !== 'disabled',
    consecutive_error_count: 0,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  };
}

function pageOf(...items: Streamer[]) {
  return {
    items,
    total: items.length,
    limit: 24,
    offset: 0,
    group_counts: items.reduce(
      (counts, { group }) => ({ ...counts, [group]: counts[group] + 1 }),
      NO_COUNTS,
    ),
  };
}

beforeEach(() => {
  search.current = {};
});

it('selects no streamer of the previous filter while the next one loads', async () => {
  vi.mocked(listStreamers).mockResolvedValueOnce(pageOf(streamer('Old')));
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
  search.current = { group: 'live' };
  rerender(<Page />);

  expect(screen.getByText('Old').closest('[inert]')).not.toBeNull();
  expect(selectPage).toBeDisabled();

  load(pageOf(streamer('New', 'live')));
  await screen.findByText('New');
  expect(screen.getByText('New').closest('[inert]')).toBeNull();
  await waitFor(() => expect(selectPage).toBeEnabled());
});

it('suggests changing filters only when a filter is active', async () => {
  vi.mocked(listStreamers).mockResolvedValue(pageOf());
  const { rerender } = renderWithProviders(<Page />);
  expect(await screen.findByText('No streamers yet')).toBeInTheDocument();

  search.current = { group: 'live' };
  rerender(<Page />);
  expect(await screen.findByText('No streamers found')).toBeInTheDocument();
});

it('shows the disabled streamers when unfolded or while selecting', async () => {
  vi.mocked(listStreamers).mockResolvedValue(
    pageOf(streamer('Active'), streamer('Retired', 'disabled')),
  );
  renderWithProviders(<Page />);
  await screen.findByText('Active');
  expect(screen.queryByText('Retired')).toBeNull();

  const fold = screen.getByRole('button', { name: 'Disabled 1' });
  fireEvent.click(fold);
  expect(screen.getByText('Retired')).toBeInTheDocument();
  fireEvent.click(fold);
  expect(screen.queryByText('Retired')).toBeNull();

  // "Select current page" takes them too, so they must be in sight.
  fireEvent.click(screen.getByRole('button', { name: 'Select streamers' }));
  expect(screen.getByText('Retired')).toBeInTheDocument();
});
