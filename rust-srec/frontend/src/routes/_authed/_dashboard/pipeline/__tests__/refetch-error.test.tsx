import { act, screen, waitFor } from '@testing-library/react';
import type { ComponentType } from 'react';
import { getJobPreset } from '@/server/functions/job';
import { getPipelinePreset } from '@/server/functions/pipeline';
import { newQueryClient, renderWithProviders } from '@/test/render';
import { Route as PresetRoute } from '../presets/$presetId.lazy';
import { Route as WorkflowRoute } from '../workflows/$workflowId.lazy';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
  useNavigate: () => vi.fn(),
  createLazyFileRoute: () => (options: object) => ({
    options,
    useParams: () => ({ presetId: 'one', workflowId: 'one' }),
    useNavigate: () => vi.fn(),
  }),
}));

vi.mock('@/server/functions/job', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getJobPreset: vi.fn(),
}));
vi.mock('@/server/functions/pipeline', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getPipelinePreset: vi.fn(),
}));

vi.mock('@/components/pipeline/presets/preset-editor', () => ({
  PresetEditor: () => <p>Editor</p>,
}));
vi.mock('@/components/pipeline/workflows/workflow-editor', () => ({
  WorkflowEditor: () => <p>Editor</p>,
}));

describe('pipeline editors', () => {
  it.each([
    ['preset', PresetRoute, getJobPreset],
    ['workflow', WorkflowRoute, getPipelinePreset],
  ])('keep the %s open when reading it again fails', async (_, route, load) => {
    vi.mocked(load as unknown as () => Promise<unknown>)
      .mockResolvedValueOnce({ id: 'one', name: 'One' })
      .mockRejectedValue(new Error('Backend unreachable'));
    const Page = (route as unknown as { options: { component: ComponentType } })
      .options.component;
    const client = newQueryClient();
    renderWithProviders(<Page />, { client });
    expect(await screen.findByText('Editor')).toBeInTheDocument();

    await act(() => client.refetchQueries());

    await waitFor(() =>
      expect(client.getQueryCache().getAll()[0].state.status).toBe('error'),
    );
    expect(screen.getByText('Editor')).toBeInTheDocument();
  });
});
