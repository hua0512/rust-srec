import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from '@tanstack/react-router';
import { screen } from '@testing-library/react';

import { renderWithProviders } from '@/test/render';
import { PageBreadcrumb } from '../page-breadcrumb';

function renderAt(path: string) {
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
        page('/streamers/$id/edit'),
        page('/system/health'),
        page('/notifications/'),
        page('/notifications/events'),
        page('/sessions/'),
        page('/pipeline/executions/$pipelineId'),
      ]),
    ]),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  renderWithProviders(<RouterProvider router={router} />);
}

// The last crumb is the current page, which has the role of a link but leads
// nowhere.
const crumbs = () =>
  screen
    .getAllByRole('link')
    .map((link) => [link.textContent, link.getAttribute('href')]);

it('links only the segments that have a page', async () => {
  renderAt('/streamers/abc/edit');

  expect(await screen.findByText('abc')).toBeInTheDocument();
  expect(crumbs()).toEqual([
    ['Home', '/dashboard'],
    ['Streamers', '/streamers'],
    ['Edit', null],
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
