import { screen } from '@testing-library/react';
import { listPipelinePresets } from '@/server/functions/pipeline';
import { renderWithProviders } from '@/test/render';
import { useReferencedWorkflows } from '../preset-lookup';

vi.mock('@/server/functions/pipeline', () => ({
  listPipelinePresets: vi.fn(),
}));

function Referenced({ name }: { name: string }) {
  const workflows = useReferencedWorkflows([
    { id: 'step', step: { type: 'workflow', name }, depends_on: [] },
  ]);
  return <p>{workflows.map((workflow) => workflow.id).join()}</p>;
}

describe('useReferencedWorkflows', () => {
  it('finds a workflow behind a full page of names that contain its own', async () => {
    const stored = [
      ...Array.from({ length: 100 }, (_, index) => `Archive ${index}`),
      'archive',
    ].map((name, index) => ({ id: `workflow-${index}`, name }));
    vi.mocked(
      listPipelinePresets as unknown as (options: {
        data: { limit: number; offset?: number };
      }) => Promise<unknown>,
    ).mockImplementation(async ({ data: { limit, offset = 0 } }) => ({
      presets: stored.slice(offset, offset + limit),
      total: stored.length,
      limit,
      offset,
    }));

    renderWithProviders(<Referenced name="archive" />);

    expect(await screen.findByText('workflow-100')).toBeInTheDocument();
  });
});
