import type { ComponentType } from 'react';
import { screen, waitFor } from '@testing-library/react';

import { queryKeys } from '@/api/query-keys';
import { Route as EngineRoute } from '@/routes/_authed/_dashboard/config/engines/$engineId.lazy';
import { Route as PlatformRoute } from '@/routes/_authed/_dashboard/config/platforms/$platformId.lazy';
import { Route as TemplateRoute } from '@/routes/_authed/_dashboard/config/templates/$templateId.lazy';
import { Route as StreamerRoute } from '@/routes/_authed/_dashboard/streamers/$id.index.lazy';
import { newQueryClient, renderWithProviders } from '@/test/render';

const { backendDown, editor } = vi.hoisted(() => ({
  backendDown: vi.fn(async () => {
    throw new Error('Backend unreachable');
  }),
  editor: () => <div>the editor</div>,
}));

vi.mock('@tanstack/react-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@tanstack/react-router')>()),
  Link: (await import('@/test/router')).MockLink,
  createLazyFileRoute: () => (options: object) => ({
    ...options,
    useParams: () => ({
      engineId: 'x',
      templateId: 'x',
      platformId: 'x',
      id: 'x',
    }),
    useSearch: () => ({}),
  }),
}));
vi.mock('@/hooks/use-go-back', () => ({ useGoBack: () => vi.fn() }));
vi.mock('@/components/config/engines/engine-editor', () => ({
  EngineEditor: editor,
}));
vi.mock('@/components/config/templates/template-editor', () => ({
  TemplateEditor: editor,
}));
vi.mock('@/components/config/platforms/platform-editor', () => ({
  PlatformEditor: editor,
}));
vi.mock('@/server/functions', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/server/functions')>()),
  getEngine: backendDown,
  getTemplate: backendDown,
  getPlatformConfig: backendDown,
}));
vi.mock('@/server/functions/streamers', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/server/functions/streamers')>()),
  getStreamer: backendDown,
}));

function pageOf(route: unknown) {
  return (route as { component: ComponentType }).component;
}

it.each([
  ['engine', EngineRoute, queryKeys.engines.detail('x')],
  ['template', TemplateRoute, queryKeys.templates.detail('x')],
  ['platform', PlatformRoute, queryKeys.platformConfigs.detail('x')],
])(
  'keeps the %s editor open when a refetch fails',
  async (_name, route, queryKey) => {
    const Page = pageOf(route);
    const client = newQueryClient();
    client.setQueryData(queryKey, { id: 'x', name: 'Stored' });
    renderWithProviders(<Page />, { client });

    await client.invalidateQueries({ queryKey });
    await waitFor(() =>
      expect(client.getQueryState(queryKey)?.status).toBe('error'),
    );

    expect(screen.getByText('the editor')).toBeInTheDocument();
  },
);

it('says why a streamer could not be loaded and links back to the list', async () => {
  const Page = pageOf(StreamerRoute);
  renderWithProviders(<Page />);

  expect(await screen.findByText('Backend unreachable')).toBeInTheDocument();
  expect(
    screen.getByRole('link', { name: 'Back to streamers' }),
  ).toHaveAttribute('href', '/streamers');
});
