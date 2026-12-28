import {
  createEvent,
  fireEvent,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import { useForm, type UseFormReturn } from 'react-hook-form';
import type {
  DagPipelineDefinition,
  DagStepDefinition,
  JobPreset,
  PipelinePreviewResponse,
  PreviewPipelineRequest,
  ProcessorContract,
} from '@/api/schemas';
import { renderWithProviders } from '@/test/render';
import { makeSimulation } from '@/test/simulation';
import { PipelineTabsSection } from '../pipeline-tabs-section';
import type { PipelineInheritLayer } from '../use-effective-pipelines';

const PRESETS: JobPreset[] = [
  {
    id: 'preset-default-remux',
    name: 'remux',
    processor: 'remux',
    config: { format: 'mp4' },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
  {
    id: 'preset-default-thumbnail',
    name: 'thumbnail',
    processor: 'thumbnail',
    config: { width: 320 },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
  {
    id: 'preset-default-ass-burnin',
    name: 'ass_burnin',
    processor: 'ass_burnin',
    config: { output_extension: 'mp4' },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
];

const CONTRACTS: ProcessorContract[] = [
  {
    processor: 'remux',
    aliases: [],
    accepts: ['video'],
    tools: ['ffmpeg'],
    checked: true,
    stages: ['segment', 'paired', 'session'],
    skips_at_segment: ['chat'],
    writes_files: true,
    needs: 'any',
  },
  {
    processor: 'thumbnail',
    aliases: [],
    accepts: ['video'],
    tools: ['ffmpeg'],
    checked: true,
    stages: ['segment', 'paired', 'session'],
    skips_at_segment: ['chat'],
    writes_files: true,
    needs: 'any',
  },
  {
    processor: 'ass_burnin',
    aliases: [],
    accepts: ['video', 'subtitle'],
    tools: ['ffmpeg'],
    checked: true,
    stages: ['paired', 'session'],
    skips_at_segment: [],
    writes_files: true,
    needs: 'video_with_chat',
  },
];

/** Stands in for the backend: chat is only burnt in where its video is at hand. */
function simulate({ draft }: PreviewPipelineRequest): PipelinePreviewResponse {
  const burns = draft?.paired_pipeline?.steps.some(
    ({ step }) => step.type === 'preset' && step.name === 'ass_burnin',
  );
  return makeSimulation(
    [],
    {},
    {
      kept_local: [
        {
          kind: 'video',
          format: 'mp4',
          role: burns ? 'burned' : 'converted',
          count: 2,
        },
      ],
    },
  );
}

let templateData: {
  id: string;
  name: string;
  pipeline: DagPipelineDefinition | null;
  paired_segment_pipeline: DagPipelineDefinition | null;
  session_complete_pipeline: DagPipelineDefinition | null;
} | null = null;

vi.mock('@/server/functions/job', () => ({
  listJobPresets: vi.fn(async ({ data }: { data: { name?: string } }) => {
    const rows = data.name
      ? PRESETS.filter((p) => p.name === data.name)
      : PRESETS;
    return {
      presets: rows,
      categories: [],
      total: rows.length,
      limit: 100,
      offset: 0,
    };
  }),
  createJobPreset: vi.fn(),
}));

vi.mock('@/server/functions/pipeline', () => ({
  listPipelinePresets: vi.fn(async () => ({
    presets: [],
    total: 0,
    limit: 20,
    offset: 0,
  })),
  listPipelineRecipes: vi.fn(async () => ({
    recipes: [
      {
        id: 'recipe-just-mp4',
        name: 'Just MP4',
        description: 'Convert each recorded part to MP4',
        segment_workflow: 'Remux to MP4',
        paired_workflow: null,
        session_workflow: null,
        segment_dag: {
          name: 'Remux to MP4',
          steps: [
            {
              id: 'remux',
              step: { type: 'preset', name: 'remux' },
              depends_on: [],
            },
          ],
        },
        paired_dag: null,
        session_dag: null,
        stages: ['segment'],
        requires_danmu: false,
        required_tools: ['ffmpeg'],
        missing_tools: [],
        used_by: [],
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      },
    ],
    total: 1,
    limit: 100,
    offset: 0,
  })),
  createPipelinePreset: vi.fn(),
  createPipelineRecipe: vi.fn(),
  getProcessorContracts: vi.fn(async () => CONTRACTS),
  previewPipeline: vi.fn(async (request: { data: PreviewPipelineRequest }) =>
    simulate(request.data),
  ),
  validateDagDefinition: vi.fn(async () => ({
    valid: true,
    errors: [],
    warnings: [],
    issues: [],
    compatible_stages: ['segment', 'paired', 'session'],
    root_steps: [],
    leaf_steps: [],
    max_depth: 0,
  })),
}));

vi.mock('@/server/functions/config', () => ({
  getTemplate: vi.fn(async () => templateData),
  getGlobalConfig: vi.fn(async () => ({
    pipeline: null,
    paired_segment_pipeline: null,
    session_complete_pipeline: null,
    record_danmu: true,
  })),
}));

// Keep stage-editor view fast by stubbing the lazy flow adapter when verifying view switching.
vi.mock('../pipeline-config-adapter', () => ({
  PipelineConfigAdapter: ({
    stage,
    defaultViewMode,
  }: {
    stage?: string;
    defaultViewMode?: string;
  }) => (
    <div data-testid="stage-adapter">
      {stage}:{defaultViewMode}
    </div>
  ),
}));

interface FormValues {
  pipeline: DagPipelineDefinition | null;
  paired_segment_pipeline: DagPipelineDefinition | null;
  session_complete_pipeline: DagPipelineDefinition | null;
  record_danmu: boolean | null;
}

function renderTimeline(
  initial: Partial<FormValues> = {},
  pipelineInherits?: readonly PipelineInheritLayer[],
) {
  let formRef!: UseFormReturn<FormValues>;

  function Harness() {
    const form = useForm<FormValues>({
      defaultValues: {
        pipeline: null,
        paired_segment_pipeline: null,
        session_complete_pipeline: null,
        record_danmu: true,
        ...initial,
      },
    });
    // Subscribe RHF's lazy formState proxy so tests can assert `isDirty`.
    const { isDirty: _isDirty } = form.formState;
    formRef = form;
    return (
      <PipelineTabsSection
        form={form}
        names={{
          perSegment: 'pipeline',
          paired: 'paired_segment_pipeline',
          session: 'session_complete_pipeline',
        }}
        recordDanmu={{ field: 'record_danmu', inherits: [] }}
        pipelineInherits={pipelineInherits}
      />
    );
  }

  renderWithProviders(<Harness />);
  return { getForm: () => formRef };
}

beforeEach(() => {
  templateData = null;
});

describe('PipelineLifecycleCanvas', () => {
  it('shows inherited template steps, copies them on Override here, and clears back on Inherit', async () => {
    templateData = {
      id: 'tpl-1',
      name: 'Bilibili Default',
      pipeline: {
        name: 'pipeline',
        steps: [
          {
            id: 'remux-0',
            step: { type: 'preset', name: 'remux' },
            depends_on: [],
          },
        ],
      },
      paired_segment_pipeline: null,
      session_complete_pipeline: null,
    };

    const { getForm } = renderTimeline({}, [
      { kind: 'template', id: 'tpl-1' },
      { kind: 'global' },
    ]);

    const segmentColumn = await screen.findByRole('region', {
      name: /While recording · every part/i,
    });
    expect(
      await within(segmentColumn).findByText(
        /From template “Bilibili Default”/i,
      ),
    ).toBeInTheDocument();
    expect(within(segmentColumn).getByText(/^Remux$/i)).toBeInTheDocument();
    // Inherited cards are read-only text until overridden.
    expect(
      within(segmentColumn).queryByRole('button', { name: /^Remux$/i }),
    ).not.toBeInTheDocument();
    expect(getForm().getValues('pipeline')).toBeNull();

    // Override copies inherited steps into the streamer's own slot and marks the form dirty.
    fireEvent.click(
      within(segmentColumn).getByRole('button', { name: /Override here/i }),
    );
    expect(
      getForm()
        .getValues('pipeline')
        ?.steps.map((s) => s.id),
    ).toEqual(['remux-0']);
    await waitFor(() => expect(getForm().formState.isDirty).toBe(true));
    expect(
      await within(segmentColumn).findByText(/Custom here/i),
    ).toBeInTheDocument();
    expect(
      within(segmentColumn).getByRole('button', { name: /^Remux$/i }),
    ).toBeInTheDocument();

    // Resetting sends the field back to `null` (inheriting again).
    fireEvent.click(
      within(segmentColumn).getByRole('button', { name: /^Inherit$/i }),
    );
    expect(getForm().getValues('pipeline')).toBeNull();
  });

  it('reorders linear steps via keyboard and pointer drag, and moves steps across stages via drag-and-drop', async () => {
    const initialSteps: DagStepDefinition[] = [
      {
        id: 'remux-0',
        step: { type: 'preset', name: 'remux' },
        depends_on: [],
      },
      {
        id: 'burn-1',
        step: { type: 'preset', name: 'ass_burnin' },
        depends_on: ['remux-0'],
      },
    ];
    const { getForm } = renderTimeline({
      pipeline: { name: 'pipeline', steps: initialSteps },
    });

    const segmentColumn = screen.getByRole('region', {
      name: /While recording · every part/i,
    });
    const pairedColumn = screen.getByRole('region', {
      name: /When a part's chat is ready/i,
    });

    // Wait for preset names to resolve so grip accessible names reflect the localised labels.
    const remuxGrip = await within(segmentColumn).findByRole('button', {
      name: /Reorder Remux\./i,
    });
    // While burn-in sits in Every part (no chat pair), the outcome bar must not claim burned video.
    expect(
      screen.queryByText(/Video with chat \(MP4\)/i),
    ).not.toBeInTheDocument();

    fireEvent.keyDown(remuxGrip, { key: 'ArrowDown' });

    // Moving remux-0 down rewrites depends_on so burn-1 becomes root and remux-0 depends on it.
    expect(
      getForm()
        .getValues('pipeline')
        ?.steps.map((s) => ({ id: s.id, deps: s.depends_on })),
    ).toEqual([
      { id: 'burn-1', deps: [] },
      { id: 'remux-0', deps: ['burn-1'] },
    ]);

    // Drag burn-1 (index 0) onto the lower half of remux-0 (index 1) to exercise same-column drop index adjustment.
    const burnCardForReorder = within(segmentColumn)
      .getByRole('button', { name: /^ASS Subtitle Burn-in$/i })
      .closest('[draggable="true"]');
    const remuxCard = within(segmentColumn)
      .getByRole('button', { name: /^Remux$/i })
      .closest('[draggable="true"]');
    expect(burnCardForReorder).not.toBeNull();
    expect(remuxCard).not.toBeNull();
    const remuxSlotWrapper = remuxCard!.parentElement!.parentElement!;
    vi.spyOn(remuxSlotWrapper, 'getBoundingClientRect').mockReturnValue({
      top: 100,
      height: 80,
      bottom: 180,
      left: 0,
      right: 200,
      width: 200,
      x: 0,
      y: 100,
      toJSON: () => ({}),
    });

    fireEvent.dragStart(burnCardForReorder!);
    const dragOverEvent = createEvent.dragOver(remuxCard!);
    Object.defineProperty(dragOverEvent, 'clientY', { value: 160 });
    fireEvent(remuxCard!, dragOverEvent);
    const dropEvent = createEvent.drop(remuxCard!);
    Object.defineProperty(dropEvent, 'clientY', { value: 160 });
    fireEvent(remuxCard!, dropEvent);

    expect(
      getForm()
        .getValues('pipeline')
        ?.steps.map((s) => ({ id: s.id, deps: s.depends_on })),
    ).toEqual([
      { id: 'remux-0', deps: [] },
      { id: 'burn-1', deps: ['remux-0'] },
    ]);

    // Drag burn-1 from Every part onto Part + chat ready: shows fit drop zone and moves it.
    const burnCard = within(segmentColumn)
      .getByRole('button', { name: /^ASS Subtitle Burn-in$/i })
      .closest('[draggable="true"]');
    expect(burnCard).not.toBeNull();

    fireEvent.dragStart(burnCard!);
    expect(
      await within(pairedColumn).findByText(/Drop here to move to this stage/i),
    ).toBeInTheDocument();

    fireEvent.dragOver(pairedColumn);
    fireEvent.drop(pairedColumn);

    await waitFor(() =>
      expect(
        getForm()
          .getValues('paired_segment_pipeline')
          ?.steps.map((s) => s.id),
      ).toEqual(['burn-1']),
    );
    expect(getForm().getValues('pipeline')?.steps).toEqual([
      {
        id: 'remux-0',
        step: { type: 'preset', name: 'remux' },
        depends_on: [],
      },
    ]);

    // Outcome bar updates live once burn-in moves to a stage that has chat.
    expect(
      await screen.findByText(/Video with chat \(MP4\)/i),
    ).toBeInTheDocument();

    // Dragging burn-1 back onto Every part shows the amber mismatch hint and still allows the drop (warn, never block).
    const movedBurnCard = within(pairedColumn)
      .getByRole('button', { name: /^ASS Subtitle Burn-in$/i })
      .closest('[draggable="true"]');
    expect(movedBurnCard).not.toBeNull();
    fireEvent.dragStart(movedBurnCard!);
    expect(
      await within(segmentColumn).findByText(
        /Fits Part \+ chat ready better — drop to move anyway/i,
      ),
    ).toBeInTheDocument();
    fireEvent.dragOver(segmentColumn);
    fireEvent.drop(segmentColumn);

    await waitFor(() =>
      expect(
        getForm()
          .getValues('pipeline')
          ?.steps.map((s) => s.id),
      ).toContain('burn-1'),
    );
    expect(getForm().getValues('paired_segment_pipeline')).toBeNull();
  });

  it('marks branching flows without drag handles and jumps directly to that stage in Graph view', async () => {
    const branching: DagStepDefinition[] = [
      {
        id: 'remux-0',
        step: { type: 'preset', name: 'remux' },
        depends_on: [],
      },
      {
        id: 'thumb-1',
        step: { type: 'preset', name: 'thumbnail' },
        depends_on: ['remux-0'],
      },
      {
        id: 'thumb-2',
        step: { type: 'preset', name: 'thumbnail' },
        depends_on: ['remux-0'],
      },
    ];
    renderTimeline({
      session_complete_pipeline: { name: 'session', steps: branching },
    });

    const sessionColumn = screen.getByRole('region', {
      name: /When the stream ends/i,
    });
    expect(
      within(sessionColumn).getByText(/Branching flow/i),
    ).toBeInTheDocument();
    expect(
      within(sessionColumn).queryByRole('button', { name: /Reorder /i }),
    ).not.toBeInTheDocument();
    expect(sessionColumn.querySelectorAll('[draggable="true"]')).toHaveLength(
      0,
    );

    fireEvent.click(
      within(sessionColumn).getByRole('button', { name: /^Edit in Graph$/i }),
    );
    expect(await screen.findByTestId('stage-adapter')).toHaveTextContent(
      'session:graph',
    );
  });

  it('applies a quick-start recipe as a linked workflow and expands it into local steps on Detach', async () => {
    const { getForm } = renderTimeline({}, [{ kind: 'global' }]);

    // Empty canvas shows the quick-start recipe strip once parent layers resolve empty.
    expect(await screen.findByText(/Quick-start recipes/i)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /^Use this$/i }));

    // Applying a single recipe links its stage workflow rather than copying raw steps.
    await waitFor(() =>
      expect(getForm().getValues('pipeline')?.steps).toEqual([
        {
          id: 'recipe_remux_to_mp4',
          step: { type: 'workflow', name: 'Remux to MP4' },
          depends_on: [],
        },
      ]),
    );
    expect(await screen.findByText(/Recipe: Just MP4/i)).toBeInTheDocument();

    // Detaching expands the linked recipe workflow into an editable local step copy.
    fireEvent.click(screen.getByRole('button', { name: /^Detach$/i }));
    await waitFor(() =>
      expect(getForm().getValues('pipeline')?.steps).toEqual([
        {
          id: 'remux',
          step: { type: 'preset', name: 'remux' },
          depends_on: [],
        },
      ]),
    );
    expect(
      await screen.findByRole('button', { name: /Save as recipe/i }),
    ).toBeInTheDocument();
  });

  it('stops inherited parent stages with an explicit empty DAG when applying a single-stage recipe', async () => {
    templateData = {
      id: 'tpl-inherited-session',
      name: 'Cloud Archive Template',
      pipeline: null,
      paired_segment_pipeline: null,
      session_complete_pipeline: {
        name: 'session',
        steps: [
          {
            id: 'remux-0',
            step: { type: 'preset', name: 'remux' },
            depends_on: [],
          },
        ],
      },
    };

    const { getForm } = renderTimeline({}, [
      { kind: 'template', id: 'tpl-inherited-session' },
      { kind: 'global' },
    ]);

    const sessionColumn = await screen.findByRole('region', {
      name: /When the stream ends/i,
    });
    expect(
      await within(sessionColumn).findByText(
        /From template “Cloud Archive Template”/i,
      ),
    ).toBeInTheDocument();

    // Open Recipes gallery and apply single-stage "Just MP4".
    fireEvent.click(screen.getByRole('button', { name: /^Recipes$/i }));
    fireEvent.click(await screen.findByRole('button', { name: /^Use this$/i }));

    // Stage 3 writes an explicit empty DAG (not `null`) so the template's session stage stops running.
    await waitFor(() => {
      const value = getForm().getValues('session_complete_pipeline');
      expect(value).not.toBeNull();
      expect(value?.steps).toEqual([]);
    });
    expect(await screen.findByText(/Recipe: Just MP4/i)).toBeInTheDocument();

    // It stays that way through later changes that leave the stage empty.
    const stepIds = (field: 'pipeline' | 'session_complete_pipeline') =>
      getForm()
        .getValues(field)
        ?.steps.map((step) => step.id);
    fireEvent.click(screen.getByRole('button', { name: /^Detach$/i }));
    await waitFor(() => expect(stepIds('pipeline')).toEqual(['remux']));
    expect(stepIds('session_complete_pipeline')).toEqual([]);

    fireEvent.click(screen.getByRole('button', { name: /^Recipes$/i }));
    fireEvent.click(await screen.findByRole('button', { name: /^Use this$/i }));
    await waitFor(() =>
      expect(stepIds('pipeline')).toEqual(['recipe_remux_to_mp4']),
    );
    expect(stepIds('session_complete_pipeline')).toEqual([]);
  });
});
