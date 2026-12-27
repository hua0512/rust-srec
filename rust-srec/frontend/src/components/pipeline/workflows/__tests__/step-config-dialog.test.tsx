import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { queryKeys } from '@/api/query-keys';
import { DagStepDefinition } from '@/api/schemas';
import { StepConfigDialog } from '../step-config-dialog';
import { StepsList } from '../steps-list';
import { renderWithProviders } from '@/test/render';

// Stands in for `/api/job/presets`: `search` is a substring of name AND description ordered by
// name, `name` is an exact match. `delete_source` mentions "thumbnail" in its description and
// sorts first, so a search-based lookup that keeps the first row resolves to the delete preset.
const PRESETS = [
  ...Array.from({ length: 120 }, (_, index) => ({
    id: `custom-${index}`,
    name: `a-custom-${index}`,
    description: 'Unrelated thumbnail configuration',
    category: 'thumbnail',
    processor: 'thumbnail',
    config: {},
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  })),
  {
    id: 'preset-default-delete',
    name: 'delete_source',
    description: 'Deletes the files produced by the previous thumbnail step.',
    category: 'cleanup',
    processor: 'delete',
    config: { max_retries: 3 },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
  {
    id: 'preset-default-thumbnail',
    name: 'thumbnail',
    description: 'Generate a thumbnail',
    category: 'thumbnail',
    processor: 'thumbnail',
    config: { timestamp_secs: 42, width: 640, quality: 3 },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
];

let available = PRESETS;

const listJobPresets = vi.fn(
  async ({
    data,
  }: {
    data: { name?: string; search?: string; limit?: number };
  }) => {
    let rows = available;
    if (data.name) {
      rows = rows.filter((p) => p.name === data.name);
    } else if (data.search) {
      const needle = data.search.toLowerCase();
      rows = rows.filter(
        (p) =>
          p.name.toLowerCase().includes(needle) ||
          p.description.toLowerCase().includes(needle),
      );
    }
    rows = [...rows]
      .sort((a, b) => a.name.localeCompare(b.name))
      .slice(0, Math.min(data.limit ?? 20, 100));
    return {
      presets: rows,
      categories: [],
      total: rows.length,
      limit: data.limit ?? 20,
      offset: 0,
    };
  },
);

const createJobPreset = vi.fn(
  async ({
    data,
  }: {
    data: {
      id: string;
      name: string;
      description?: string;
      category?: string;
      processor: string;
      config: Record<string, unknown>;
    };
  }) => ({
    ...data,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  }),
);

vi.mock('@/server/functions/job', () => ({
  listJobPresets: (args: Parameters<typeof listJobPresets>[0]) =>
    listJobPresets(args),
  createJobPreset: (args: Parameters<typeof createJobPreset>[0]) =>
    createJobPreset(args),
}));

vi.mock('@/server/functions/pipeline', () => ({
  getProcessorContracts: async () => [
    {
      processor: 'thumbnail',
      aliases: [],
      accepts: ['video'],
      tools: ['ffmpeg'],
      checked: true,
      stages: ['segment'],
      skips_at_segment: [],
      writes_files: true,
    },
  ],
}));

function renderDialog(
  step: DagStepDefinition,
  onSave = vi.fn(),
  allSteps = [step],
) {
  const { client } = renderWithProviders(
    <StepConfigDialog
      open
      onOpenChange={() => {}}
      dagStep={step}
      onSave={onSave}
      allSteps={allSteps}
      currentStepIndex={allSteps.indexOf(step)}
    />,
  );
  return { onSave, client };
}

beforeEach(() => {
  listJobPresets.mockClear();
  createJobPreset.mockClear();
  available = PRESETS;
});

const transform: DagStepDefinition = {
  id: 'thumb',
  depends_on: [],
  step: { type: 'preset', name: 'thumbnail' },
};
const deletion: DagStepDefinition = {
  id: 'cleanup',
  depends_on: ['thumb'],
  step: { type: 'preset', name: 'delete_source' },
};

describe('workflow preset warnings', () => {
  it('resolves labels and delete warnings beyond the first 100 presets without borrowing inline labels', async () => {
    const inline: DagStepDefinition = {
      id: 'custom',
      depends_on: [],
      step: { type: 'inline', processor: 'thumbnail', config: {} },
    };
    renderWithProviders(
      <StepsList steps={[transform, deletion, inline]} onReorder={() => {}} />,
    );
    await screen.findByTitle(/This Delete step deletes the converted result/i);
    expect(screen.getByText('Inline: thumbnail')).toBeInTheDocument();
    expect(screen.queryByText('a-custom-0')).not.toBeInTheDocument();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
    expect(listJobPresets).toHaveBeenCalledTimes(2);
    expect(listJobPresets).toHaveBeenCalledWith({
      data: { name: 'thumbnail', limit: 1 },
    });
  });

  it('requires confirmation for a delete preset found beyond the first page', async () => {
    const { onSave } = renderDialog(deletion, vi.fn(), [transform, deletion]);
    await waitFor(() =>
      expect(screen.queryByRole('status')).not.toBeInTheDocument(),
    );
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await screen.findByRole('heading', {
      name: 'Delete the converted result?',
    });
    expect(onSave).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: /Add anyway/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalledWith(deletion));
  });

  it.each(['missing', 'failed', 'loading'])(
    'does not silently approve a delete with a %s dependency preset',
    async (state) => {
      const inlineDelete: DagStepDefinition = {
        ...deletion,
        step: { type: 'inline', processor: 'delete', config: {} },
      };
      if (state === 'missing')
        available = PRESETS.filter((p) => p.name !== 'thumbnail');
      if (state === 'failed')
        listJobPresets.mockRejectedValueOnce(new Error('Unavailable'));
      if (state === 'loading')
        listJobPresets.mockImplementationOnce(() => new Promise(() => {}));
      const { onSave } = renderDialog(inlineDelete, vi.fn(), [
        transform,
        inlineDelete,
      ]);
      const statusText =
        state === 'missing'
          ? /Missing presets:/
          : state === 'failed'
            ? /Could not load presets:/
            : /Loading presets:/;
      await screen.findByText(statusText);
      fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
      await screen.findByRole('heading', {
        name: 'Save with incomplete delete checks?',
      });
      expect(onSave).not.toHaveBeenCalled();
    },
  );

  it.each(['', '   ', 'thumb'])(
    'prevents saving invalid step ID %j',
    async (id) => {
      const { onSave } = renderDialog(deletion, vi.fn(), [transform, deletion]);
      fireEvent.mouseDown(screen.getByRole('tab', { name: /Flow/i }), {
        button: 0,
        ctrlKey: false,
      });
      fireEvent.change(await screen.findByLabelText(/Step Identifier/i), {
        target: { value: id },
      });
      expect(
        screen.getByRole('button', { name: /Save Changes/i }),
      ).toBeDisabled();
      expect(
        await screen.findByText(
          id.trim() ? 'Step ID must be unique.' : 'Step ID is required.',
        ),
      ).toBeInTheDocument();
      expect(onSave).not.toHaveBeenCalled();
    },
  );
});

describe('StepConfigDialog step policy', () => {
  const inline: DagStepDefinition = {
    id: 'run',
    depends_on: [],
    step: { type: 'inline', processor: 'execute', config: { command: 'echo' } },
  };

  it('saves the retry budget and timeout with the step', async () => {
    const { onSave } = renderDialog(inline);
    // Radix tabs activate on mouse down, not on click.
    fireEvent.mouseDown(
      await screen.findByRole('tab', { name: /Flow & Dependencies/i }),
      { button: 0 },
    );
    fireEvent.change(await screen.findByLabelText(/Attempts/i), {
      target: { value: '3' },
    });
    fireEvent.change(screen.getByLabelText(/Retry backoff/i), {
      target: { value: '30' },
    });
    fireEvent.change(screen.getByLabelText(/^Timeout \(seconds\)/i), {
      target: { value: '600' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalled());
    expect(onSave.mock.calls[0][0]).toMatchObject({
      retry: { max_attempts: 3, backoff_secs: 30 },
      timeout_secs: 600,
    });
  });

  it('drops the policy when attempts fall back to one and the timeout is cleared', async () => {
    const { onSave } = renderDialog({
      ...inline,
      retry: { max_attempts: 2, backoff_secs: 5 },
      timeout_secs: 30,
    });
    // Radix tabs activate on mouse down, not on click.
    fireEvent.mouseDown(
      await screen.findByRole('tab', { name: /Flow & Dependencies/i }),
      { button: 0 },
    );
    const attempts = await screen.findByLabelText(/Attempts/i);
    expect(attempts).toHaveValue(2);
    fireEvent.change(attempts, { target: { value: '1' } });
    fireEvent.change(screen.getByLabelText(/^Timeout \(seconds\)/i), {
      target: { value: '' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalled());
    const saved = onSave.mock.calls[0][0];
    expect(saved).not.toHaveProperty('retry');
    expect(saved).not.toHaveProperty('timeout_secs');
  });
});

describe('StepConfigDialog file routing', () => {
  const openFlowTab = async () =>
    // Radix tabs activate on mouse down, not on click.
    fireEvent.mouseDown(
      await screen.findByRole('tab', { name: /Flow & Dependencies/i }),
      { button: 0 },
    );
  const convert: DagStepDefinition = {
    id: 'convert',
    depends_on: [],
    step: { type: 'inline', processor: 'remux', config: { format: 'mp4' } },
  };
  const picture: DagStepDefinition = {
    id: 'picture',
    depends_on: ['convert'],
    step: { type: 'inline', processor: 'thumbnail', config: {} },
  };

  it('turns both options on and off again', async () => {
    const { onSave } = renderDialog(convert, vi.fn(), [convert, picture]);
    await openFlowTab();
    const options = [
      await screen.findByRole('switch', { name: /next stage/i }),
      screen.getByRole('switch', { name: /Continue if this step fails/i }),
    ];
    options.forEach((option) => fireEvent.click(option));
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    expect(onSave.mock.calls[0][0]).toMatchObject({
      pass_to_next_stage: true,
      continue_on_failure: true,
    });

    options.forEach((option) => fireEvent.click(option));
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(2));
    const saved = onSave.mock.calls[1][0];
    expect(saved).not.toHaveProperty('pass_to_next_stage');
    expect(saved).not.toHaveProperty('continue_on_failure');
  });

  it('does not set the option on a last step, whose files the next stage gets anyway', async () => {
    const { onSave } = renderDialog(picture, vi.fn(), [convert, picture]);
    await openFlowTab();
    const option = await screen.findByRole('switch', { name: /next stage/i });
    expect(option).toBeChecked();
    expect(option).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalled());
    expect(onSave.mock.calls[0][0]).not.toHaveProperty('pass_to_next_stage');
  });
});

describe('StepConfigDialog preset steps', () => {
  it('detaches the stored preset config, not changes made in the preview', async () => {
    const step: DagStepDefinition = {
      id: 'thumb',
      depends_on: [],
      step: { type: 'preset', name: 'thumbnail' },
    };
    const { onSave } = renderDialog(step);

    const detach = await screen.findByRole('button', {
      name: /Detach & Edit/i,
    });
    await waitFor(() => expect(detach).toBeEnabled());
    expect(screen.getByRole('spinbutton', { name: 'Width' })).toBeDisabled();
    fireEvent.click(screen.getByRole('switch'));

    fireEvent.click(detach);
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => expect(onSave).toHaveBeenCalled());
    expect(onSave.mock.calls[0][0].step.config).toMatchObject({
      preserve_resolution: false,
      width: 640,
    });
  });

  it('saves the detached edits after the preset stops resolving', async () => {
    const step: DagStepDefinition = {
      id: 'thumb',
      depends_on: [],
      step: { type: 'preset', name: 'thumbnail' },
    };
    const { onSave, client } = renderDialog(step);

    const detach = await screen.findByRole('button', {
      name: /Detach & Edit/i,
    });
    await waitFor(() => expect(detach).toBeEnabled());
    fireEvent.click(detach);

    // The preset is deleted elsewhere and the query refetches without it. handleDetach latched
    // the processor, so the edit form stays up and performSave still writes an inline step.
    available = PRESETS.filter((p) => p.name !== 'thumbnail');
    await act(async () => {
      await client.refetchQueries({
        queryKey: queryKeys.jobPresets.byName('thumbnail'),
      });
      // react-query notifies its observers on a zero-delay timer; wait it out
      // so the re-render lands inside this act() rather than after the click
      // below.
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(screen.queryByText(/No configuration form available/i)).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalled());
    expect(onSave.mock.calls[0][0].step).toMatchObject({
      type: 'inline',
      processor: 'thumbnail',
    });
  });

  it('keeps a step whose preset does not exist and offers no detach', async () => {
    const step: DagStepDefinition = {
      id: 'gone',
      depends_on: [],
      step: { type: 'preset', name: 'renamed_away' },
    };
    const { onSave } = renderDialog(step);

    await screen.findByText(/No preset named/i);
    expect(
      screen.getByRole('button', { name: /Detach & Edit/i }),
    ).toBeDisabled();

    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalled());
    expect(onSave.mock.calls[0][0].step).toEqual({
      type: 'preset',
      name: 'renamed_away',
    });
  });

  it('saves an inline step as an action preset and links the step when checked', async () => {
    const inlineStep: DagStepDefinition = {
      id: 'thumb-custom',
      depends_on: [],
      step: {
        type: 'inline',
        processor: 'thumbnail',
        config: { timestamp_secs: 25, width: 640 },
      },
    };
    const { onSave } = renderDialog(inlineStep);

    // Edit a processor field before opening the dialog to confirm live form values are saved.
    const widthInput = await screen.findByRole('spinbutton', { name: 'Width' });
    fireEvent.change(widthInput, { target: { value: '720' } });

    fireEvent.click(screen.getByRole('button', { name: /Save as preset/i }));
    const nameInput = await screen.findByLabelText(/Preset Name/i);
    const descriptionInput = screen.getByLabelText(/Description/i);
    expect(descriptionInput).not.toHaveValue('');
    fireEvent.change(nameInput, { target: { value: 'Wide preview' } });
    fireEvent.change(descriptionInput, { target: { value: '720p cover' } });
    fireEvent.click(screen.getByRole('button', { name: /^Save preset$/i }));

    await waitFor(() => expect(createJobPreset).toHaveBeenCalledTimes(1));
    expect(createJobPreset.mock.calls[0][0].data).toMatchObject({
      name: 'Wide preview',
      description: '720p cover',
      category: 'thumbnail',
      processor: 'thumbnail',
      config: expect.objectContaining({ timestamp_secs: 25, width: 720 }),
    });
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    expect(onSave.mock.calls[0][0]).toMatchObject({
      id: 'thumb-custom',
      step: { type: 'preset', name: 'Wide preview' },
    });
  });

  it('saves an inline step as a preset without linking when the checkbox is cleared', async () => {
    const inlineStep: DagStepDefinition = {
      id: 'thumb-custom',
      depends_on: [],
      step: {
        type: 'inline',
        processor: 'thumbnail',
        config: { timestamp_secs: 15, width: 480 },
      },
    };
    const { onSave } = renderDialog(inlineStep);

    fireEvent.click(
      await screen.findByRole('button', { name: /Save as preset/i }),
    );
    fireEvent.change(await screen.findByLabelText(/Preset Name/i), {
      target: { value: 'Reusable thumb' },
    });
    fireEvent.click(
      screen.getByRole('checkbox', {
        name: /Link this step to the new preset/i,
      }),
    );
    fireEvent.click(screen.getByRole('button', { name: /^Save preset$/i }));

    // Wait for the mutation's onSuccess handler to close the nested dialog before checking onSave.
    await waitFor(() =>
      expect(
        screen.queryByRole('button', { name: /^Save preset$/i }),
      ).not.toBeInTheDocument(),
    );
    expect(createJobPreset).toHaveBeenCalledTimes(1);
    expect(onSave).not.toHaveBeenCalled();
  });

  it('requires delete-after-transform confirmation when linking a new preset and clears pending state on cancel', async () => {
    const inlineDelete: DagStepDefinition = {
      id: 'cleanup',
      depends_on: ['thumb'],
      step: { type: 'inline', processor: 'delete', config: { max_retries: 2 } },
    };
    const { onSave } = renderDialog(inlineDelete, vi.fn(), [
      transform,
      inlineDelete,
    ]);
    await waitFor(() =>
      expect(screen.queryByRole('status')).not.toBeInTheDocument(),
    );

    // Save as preset with linking enabled, then cancel the delete-after-transform confirmation.
    fireEvent.click(screen.getByRole('button', { name: /Save as preset/i }));
    fireEvent.change(await screen.findByLabelText(/Preset Name/i), {
      target: { value: 'Safe cleanup' },
    });
    fireEvent.click(screen.getByRole('button', { name: /^Save preset$/i }));

    await screen.findByRole('heading', {
      name: 'Delete the converted result?',
    });
    expect(onSave).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: /^Cancel$/i }));
    await waitFor(() =>
      expect(
        screen.queryByRole('heading', { name: 'Delete the converted result?' }),
      ).not.toBeInTheDocument(),
    );

    // Saving the inline step afterward must save the inline step, not the cancelled preset link.
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    await screen.findByRole('heading', {
      name: 'Delete the converted result?',
    });
    fireEvent.click(screen.getByRole('button', { name: /Add anyway/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    expect(onSave.mock.calls[0][0].step).toMatchObject({
      type: 'inline',
      processor: 'delete',
    });

    // Confirming after a second Save-as-preset links the step to the newly created preset.
    onSave.mockClear();
    fireEvent.click(screen.getByRole('button', { name: /Save as preset/i }));
    fireEvent.change(await screen.findByLabelText(/Preset Name/i), {
      target: { value: 'Confirmed cleanup' },
    });
    fireEvent.click(screen.getByRole('button', { name: /^Save preset$/i }));
    await screen.findByRole('heading', {
      name: 'Delete the converted result?',
    });
    fireEvent.click(screen.getByRole('button', { name: /Add anyway/i }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    expect(onSave.mock.calls[0][0].step).toEqual({
      type: 'preset',
      name: 'Confirmed cleanup',
    });
  });
});
