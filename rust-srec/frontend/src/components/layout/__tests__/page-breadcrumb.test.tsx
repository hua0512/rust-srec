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
      ]),
    ]),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  renderWithProviders(<RouterProvider router={router} />);
}

const linkTargets = () =>
  screen.getAllByRole('link').map((link) => link.getAttribute('href'));

it('links only the segments that have a page', async () => {
  renderAt('/streamers/abc/edit');

  expect(await screen.findByText('abc')).toBeInTheDocument();
  expect(linkTargets()).toEqual(['/dashboard', '/streamers', null]);
});

it('does not link a group of pages that has no page itself', async () => {
  renderAt('/system/health');

  expect(await screen.findByText('System')).toBeInTheDocument();
  expect(linkTargets()).toEqual(['/dashboard', null]);
});
