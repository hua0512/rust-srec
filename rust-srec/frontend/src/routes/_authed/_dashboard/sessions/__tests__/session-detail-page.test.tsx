import type { ComponentType } from 'react';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import type { DagSummary } from '@/api/schemas';
import { renderWithProviders } from '@/test/render';
import { Route } from '../$sessionId.lazy';

const mocks = vi.hoisted(() => ({
  listPipelines: vi.fn(),
}));

vi.mock('@tanstack/react-router', async () => ({
  createLazyFileRoute: () => (opts: object) => ({
    ...opts,
    useParams: () => ({ sessionId: 'session' }),
  }),
  Link: (await import('@/test/router')).MockLink,
}));
vi.mock('@/server/functions/sessions', () => ({
  getSession: () =>
    Promise.resolve({
      id: 'session',
      titles: [],
      events: [],
      start_time: '2026-08-25T12:00:00Z',
      end_time: '2026-08-25T13:00:00Z',
    }),
  getSessionDanmuStatistics: () => Promise.reject(new Error('none')),
  listSessionSegments: () => Promise.resolve({ items: [], limit: 100 }),
}));
vi.mock('@/server/functions/pipeline', () => ({
  listPipelines: mocks.listPipelines,
  listPipelineOutputs: () => Promise.resolve({ items: [], total: 0 }),
}));
vi.mock('@/hooks/use-access-token', () => ({ useAccessToken: () => 'token' }));
vi.mock('@/components/sessions/session-header', () => ({
  SessionHeader: () => null,
}));
vi.mock('@/components/sessions/overview-tab', () => ({
  OverviewTab: () => null,
}));

const SessionDetailPage = (Route as unknown as { component: ComponentType })
  .component;

const TOTAL = 45;

function workflow(index: number): DagSummary {
  return {
    id: `dag-${index}`,
    name: `Workflow ${index}`,
    status: 'COMPLETED',
    total_steps: 1,
    completed_steps: 1,
    failed_steps: 0,
    progress_percent: 100,
    created_at: 0,
    updated_at: 0,
  };
}

it('reaches every workflow of a session that has more than one page', async () => {
  mocks.listPipelines.mockImplementation(
    ({ data }: { data: { limit?: number; offset?: number } }) => {
      const offset = data.offset ?? 0;
      const limit = data.limit ?? 20;
      const count = Math.max(0, Math.min(limit, TOTAL - offset));
      return Promise.resolve({
        dags: Array.from({ length: count }, (_, i) => workflow(offset + i)),
        total: TOTAL,
        limit,
        offset,
      });
    },
  );
  renderWithProviders(<SessionDetailPage />);

  const tab = await screen.findByRole('tab', { name: /Jobs/ });
  await waitFor(() => expect(tab).toHaveTextContent(String(TOTAL)));
  fireEvent.mouseDown(tab, { button: 0 });
  for (
    let next = await screen.findByRole('button', { name: /next page/i });
    !next.hasAttribute('disabled');
    next = screen.getByRole('button', { name: /next page/i })
  ) {
    fireEvent.click(next);
  }

  expect(await screen.findByText(`Workflow ${TOTAL - 1}`)).toBeInTheDocument();
});
