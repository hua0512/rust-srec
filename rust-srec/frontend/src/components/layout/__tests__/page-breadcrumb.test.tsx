import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from '@tanstack/react-router';
import type { QueryClient } from '@tanstack/react-query';
import { act, screen } from '@testing-library/react';

import { queryKeys } from '@/api/query-keys';
import { newQueryClient, renderWithProviders } from '@/test/render';
import { PageBreadcrumb } from '../page-breadcrumb';

function renderAt(path: string, client?: QueryClient) {
  const rootRoute = createRootRoute();
  // The app's pages sit under a layout route without a path, as here.
  const layout = createRoute({
    getParentRoute: () => rootRoute,
    id: '_dashboard',
    component: PageBreadcrumb,
  });
  const page = (pagePath: string) =>
    createRoute({ getParentRoute: () => layout, path: pagePath });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      layout.addChildren([
        page('/streamers/'),
        page('/streamers/$id/'),
        page('/system/health'),
        page('/notifications/'),
        page('/notifications/events'),
        page('/sessions/'),
        page('/pipeline/executions/$pipelineId'),
      ]),
    ]),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  renderWithProviders(<RouterProvider router={router} />, { client });
}

// The last crumb is the current page, which has the role of a link but leads
// nowhere.
const crumbs = () =>
  screen
    .getAllByRole('link')
    .map((link) => [link.textContent, link.getAttribute('href')]);

it('names a streamer as soon as their page has loaded them', async () => {
  const client = newQueryClient();
  renderAt('/streamers/abc', client);

  expect(await screen.findByText('abc')).toBeInTheDocument();
  act(() => {
    client.setQueryData(queryKeys.streamers.detail('abc'), { name: 'Aurora' });
  });
  expect(await screen.findByText('Aurora')).toBeInTheDocument();
  expect(crumbs()).toEqual([
    ['Home', '/dashboard'],
    ['Streamers', '/streamers'],
    ['Aurora', null],
  ]);
});

it.each([
  {
    path: '/pipeline/executions/run-1',
    expected: [
      ['Activity', '/pipeline/jobs'],
      ['Jobs', '/pipeline/jobs'],
      ['run-1', null],
    ],
  },
  {
    path: '/notifications/events',
    expected: [
      ['Activity', '/pipeline/jobs'],
      ['Events', null],
    ],
  },
  {
    path: '/notifications',
    expected: [
      ['Settings', '/config'],
      ['Notifications', null],
    ],
  },
  {
    path: '/system/health',
    expected: [
      ['Settings', '/config'],
      ['System Health', null],
    ],
  },
  { path: '/sessions', expected: [['Recordings', null]] },
])('places $path where the menu shows it', async ({ path, expected }) => {
  renderAt(path);

  await screen.findByText('Home');
  expect(crumbs()).toEqual([['Home', '/dashboard'], ...expected]);
});
