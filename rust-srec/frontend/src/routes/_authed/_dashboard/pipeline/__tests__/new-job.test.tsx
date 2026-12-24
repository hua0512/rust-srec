import { fireEvent, screen, waitFor } from '@testing-library/react';
import type { ComponentType } from 'react';
import type { DagStepDefinition } from '@/api/schemas';
import { createPipelineJob } from '@/server/functions';
import { chooseOption, renderWithProviders } from '@/test/render';
import { Route } from '../jobs/new.lazy';

vi.mock('@tanstack/react-router', () => ({
  createLazyFileRoute: () => (options: object) => ({
    options,
    useNavigate: () => vi.fn(),
  }),
}));

vi.mock('@/server/functions', () => ({
  createPipelineJob: vi.fn(async () => ({})),
  listSessions: vi.fn(async () => ({
    items: [{ id: 'session-1', title: 'Friday stream' }],
  })),
  listStreamers: vi.fn(async () => ({
    items: [{ id: 'streamer-1', name: 'Alice' }],
    total: 1,
  })),
}));

vi.mock('@/components/pipeline/workflows/pipeline-workflow-editor', () => ({
  PipelineWorkflowEditor: ({
    onChange,
  }: {
    onChange: (steps: DagStepDefinition[]) => void;
  }) => (
    <button
      type="button"
      onClick={() =>
        onChange([
          {
            id: 'remux',
            step: { type: 'preset', name: 'remux' },
            depends_on: [],
          },
        ])
      }
    >
      Add remux
    </button>
  ),
}));

describe('new pipeline job', () => {
  it('sends one input path per line, with its commas and spaces', async () => {
    const Page = Route.options.component as ComponentType;
    renderWithProviders(<Page />);

    fireEvent.change(screen.getByLabelText('Pipeline Name'), {
      target: { value: 'Convert' },
    });
    await chooseOption(screen.getByLabelText('Streamer'), 'Alice');
    await chooseOption(screen.getByLabelText('Session'), 'Friday stream');
    fireEvent.click(screen.getByText('Add remux'));

    const paths = screen.getByLabelText(/^Input Paths/);
    for (const typed of [
      '/rec/Hello, ',
      '/rec/Hello, world.flv\n\n/rec/b.flv ',
    ]) {
      fireEvent.change(paths, { target: { value: typed } });
      expect(paths).toHaveValue(typed);
    }
    fireEvent.click(screen.getByRole('button', { name: 'Launch Pipeline' }));

    await waitFor(() => expect(createPipelineJob).toHaveBeenCalled());
    expect(createPipelineJob).toHaveBeenCalledWith({
      data: expect.objectContaining({
        input_paths: ['/rec/Hello, world.flv', '/rec/b.flv'],
      }),
    });
  });
});
