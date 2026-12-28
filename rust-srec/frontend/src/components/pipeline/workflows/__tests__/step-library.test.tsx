import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import type { JobPreset, ProcessorContract } from '@/api/schemas';
import { renderWithProviders } from '@/test/render';
import { StepLibrary } from '../step-library';

function makePreset(
  overrides: Partial<JobPreset> & Pick<JobPreset, 'id' | 'name' | 'processor'>,
): JobPreset {
  return {
    description: null,
    category: null,
    config: {},
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    ...overrides,
  };
}

const CONTRACTS: ProcessorContract[] = [
  {
    processor: 'remux',
    aliases: ['transcode'],
    accepts: ['video'],
    tools: ['ffmpeg'],
    checked: true,
    stages: ['segment', 'paired', 'session'],
    skips_at_segment: ['chat'],
    writes_files: true,
    needs: 'any',
  },
  {
    processor: 'merge',
    aliases: [],
    accepts: ['video'],
    tools: ['ffmpeg'],
    checked: true,
    stages: ['session'],
    skips_at_segment: [],
    writes_files: true,
    needs: 'all_parts',
  },
  {
    processor: 'rclone',
    aliases: [],
    accepts: [
      'video',
      'audio',
      'chat',
      'subtitle',
      'image',
      'archive',
      'other',
    ],
    tools: ['rclone'],
    checked: true,
    stages: ['segment', 'paired', 'session'],
    skips_at_segment: [],
    writes_files: false,
    needs: 'any',
  },
];

let presetStore: JobPreset[] = [];

const listJobPresets = vi.fn(
  async ({ data }: { data: { limit?: number; offset?: number } }) => {
    const offset = data.offset ?? 0;
    const limit = data.limit ?? 100;
    return {
      presets: presetStore.slice(offset, offset + limit),
      categories: [],
      total: presetStore.length,
      limit,
      offset,
    };
  },
);

const listPipelinePresets = vi.fn(async () => ({
  presets: [],
  total: 0,
  limit: 20,
  offset: 0,
}));

const getProcessorContracts = vi.fn(async () => CONTRACTS);

vi.mock('@/server/functions/job', () => ({
  listJobPresets: (args: Parameters<typeof listJobPresets>[0]) =>
    listJobPresets(args),
}));

vi.mock('@/server/functions/pipeline', () => ({
  listPipelinePresets: () => listPipelinePresets(),
  getProcessorContracts: () => getProcessorContracts(),
}));

beforeAll(() => {
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterAll(() => {
  vi.unstubAllGlobals();
});

beforeEach(() => {
  listJobPresets.mockClear();
  listPipelinePresets.mockClear();
  getProcessorContracts.mockClear();
  presetStore = [];
});

describe('StepLibrary', () => {
  it('groups presets by intent under their action, sorts custom presets first, collapses >4 variants, and searches collapsed summaries', async () => {
    // 5 real built-in remux IDs plus a custom preset whose name sorts last alphabetically:
    // custom-first sorting pins the custom preset into slot #1 (visible), pushing the
    // alphabetically last built-in ("Remux to MKV") into the collapsed overflow.
    presetStore = [
      makePreset({
        id: 'preset-default-remux',
        name: 'remux',
        processor: 'remux',
        config: { format: 'mp4' },
      }),
      makePreset({
        id: 'preset-default-remux-mkv',
        name: 'remux_mkv',
        processor: 'remux',
        config: { format: 'mkv' },
      }),
      makePreset({
        id: 'preset-default-compress-fast',
        name: 'compress_fast',
        processor: 'remux',
        config: { format: 'mp4', video_codec: 'h264', crf: 23 },
      }),
      makePreset({
        id: 'preset-default-compress-hq',
        name: 'compress_hq',
        processor: 'remux',
        config: { format: 'mp4', video_codec: 'h265', crf: 20 },
      }),
      makePreset({
        id: 'preset-nvenc-hevc-fast',
        name: 'nvenc_hevc',
        processor: 'remux',
        config: { format: 'mp4', video_codec: 'hevcnvenc', crf: 24 },
      }),
      makePreset({
        id: 'custom-remux-1',
        name: 'Zzz 1080p MP4',
        processor: 'remux',
        config: { format: 'mp4', video_codec: 'h264', crf: 21 },
      }),
      makePreset({
        id: 'preset-default-upload',
        name: 'upload',
        processor: 'rclone',
        config: { operation: 'copy', destination_root: 'gdrive:/streams' },
      }),
    ];

    const onAddStep = vi.fn();
    renderWithProviders(
      <StepLibrary
        open
        onOpenChange={() => {}}
        onAddStep={onAddStep}
        currentSteps={[]}
      />,
    );

    const customButton = await screen.findByRole('button', {
      name: /Zzz 1080p MP4/i,
    });
    expect(customButton).toHaveTextContent('Custom');

    // Alphabetically last built-ins sit in slots #5–#6, so "Remux to MKV" is hidden until expanded.
    expect(screen.queryByText(/Remux to MKV/i)).not.toBeInTheDocument();
    expect(
      screen.getByRole('button', { name: /Show 2 more/i }),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Show 2 more/i }));
    expect(screen.getByText(/Remux to MKV/i)).toBeInTheDocument();

    // Collapse back before testing search so search must reveal a genuinely collapsed preset.
    fireEvent.click(screen.getByRole('button', { name: /Show fewer/i }));
    expect(screen.queryByText(/Remux to MKV/i)).not.toBeInTheDocument();

    // Filtering by intent pill hides Convert presets and lets Upload presets be added.
    fireEvent.click(screen.getByRole('button', { name: /^Upload$/i }));
    expect(screen.queryByText('Zzz 1080p MP4')).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /gdrive:\/streams/i }));
    expect(onAddStep).toHaveBeenCalledWith({ type: 'preset', name: 'upload' });

    // Searching by summary text ("MKV") reveals the collapsed preset while filtering out others.
    fireEvent.click(screen.getByRole('button', { name: /^All$/i }));
    const searchBox = screen.getByRole('searchbox');
    fireEvent.change(searchBox, { target: { value: 'MKV' } });
    fireEvent.keyDown(searchBox, { key: 'Enter' });

    await waitFor(() =>
      expect(screen.queryByText('Zzz 1080p MP4')).not.toBeInTheDocument(),
    );
    expect(screen.getByText(/Remux to MKV/i)).toBeInTheDocument();
  });

  it('partitions misplaced presets by stage and loads additional pages when searching beyond 100 presets', async () => {
    presetStore = [
      ...Array.from({ length: 100 }, (_, index) =>
        makePreset({
          id: `custom-remux-${index}`,
          name: `remux-item-${index}`,
          processor: 'remux',
          config: { format: 'mp4' },
        }),
      ),
      makePreset({
        id: 'preset-default-merge',
        name: 'merge_parts',
        processor: 'merge',
        config: {},
      }),
      makePreset({
        id: 'custom-late-upload',
        name: 'Archive to S3',
        processor: 'rclone',
        config: { operation: 'copy', destination_root: 's3:/vods' },
      }),
    ];

    renderWithProviders(
      <StepLibrary
        open
        onOpenChange={() => {}}
        onAddStep={() => {}}
        currentSteps={[]}
        stage="segment"
      />,
    );

    // First page loads 100 presets; searching triggers auto-fetching page 2 so both the late
    // fitting preset and the misplaced merge preset are discovered.
    await screen.findByText('remux-item-0');
    expect(listJobPresets).toHaveBeenCalledTimes(1);

    const searchBox = screen.getByRole('searchbox');
    fireEvent.change(searchBox, { target: { value: 'Archive to S3' } });
    fireEvent.keyDown(searchBox, { key: 'Enter' });

    expect(
      await screen.findByRole('button', { name: /Archive to S3/i }),
    ).toBeInTheDocument();
    expect(listJobPresets).toHaveBeenCalledTimes(2);

    // Clear search to verify `merge_parts` is inside the "Fits another stage better" section.
    fireEvent.change(searchBox, { target: { value: '' } });
    fireEvent.keyDown(searchBox, { key: 'Enter' });

    const misplacedHeading = await screen.findByText(
      /Fits another stage better/i,
    );
    const misplacedSection = misplacedHeading.closest('section');
    expect(misplacedSection).not.toBeNull();
    expect(
      within(misplacedSection!).getByText(/Merge Parts/i),
    ).toBeInTheDocument();
  });

  it('omits the default trigger card and defers preset fetching while closed when trigger is null', async () => {
    presetStore = [
      makePreset({
        id: 'preset-default-remux',
        name: 'remux',
        processor: 'remux',
        config: { format: 'mp4' },
      }),
    ];

    const { rerender } = renderWithProviders(
      <StepLibrary
        trigger={null}
        open={false}
        onOpenChange={() => {}}
        onAddStep={() => {}}
        currentSteps={[]}
        stage="segment"
      />,
    );

    expect(screen.queryByText(/Step Library/i)).not.toBeInTheDocument();
    expect(listJobPresets).not.toHaveBeenCalled();

    rerender(
      <StepLibrary
        trigger={null}
        open
        onOpenChange={() => {}}
        onAddStep={() => {}}
        currentSteps={[]}
        stage="segment"
      />,
    );

    expect(
      await screen.findByRole('button', { name: /Remux/i }),
    ).toBeInTheDocument();
    expect(listJobPresets).toHaveBeenCalledTimes(1);
  });
});
