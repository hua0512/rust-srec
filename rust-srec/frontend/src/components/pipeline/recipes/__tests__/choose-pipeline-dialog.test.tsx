import { fireEvent, screen, within } from '@testing-library/react';
import type { JobPreset, PipelineRecipe } from '@/api/schemas';
import { renderWithProviders } from '@/test/render';
import { ChoosePipelineDialog } from '../choose-pipeline-dialog';

const PRESETS: JobPreset[] = [
  {
    id: 'preset-default-remux',
    name: 'remux',
    processor: 'remux',
    config: { format: 'mp4' },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
];

const RECIPES: PipelineRecipe[] = [
  {
    id: 'recipe-just-mp4',
    name: 'Just MP4',
    description: 'Convert each part to MP4',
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
  {
    id: 'recipe-burn-chat',
    name: 'Burn Chat into Video',
    description: 'Burn chat onto video',
    segment_workflow: null,
    paired_workflow: 'Burn Chat into Video',
    session_workflow: null,
    segment_dag: null,
    paired_dag: {
      name: 'Burn Chat into Video',
      steps: [
        {
          id: 'danmu_to_ass',
          step: { type: 'preset', name: 'danmu_to_ass' },
          depends_on: [],
        },
        {
          id: 'ass_burnin',
          step: { type: 'preset', name: 'ass_burnin' },
          depends_on: ['danmu_to_ass'],
        },
      ],
    },
    session_dag: null,
    stages: ['paired'],
    requires_danmu: true,
    required_tools: ['ffmpeg', 'danmaku_factory'],
    missing_tools: [],
    used_by: [],
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
];

vi.mock('@/server/functions/pipeline', () => ({
  listPipelineRecipes: vi.fn(async () => ({
    recipes: RECIPES,
    total: RECIPES.length,
    limit: 100,
    offset: 0,
  })),
  createPipelinePreset: vi.fn(),
  createPipelineRecipe: vi.fn(),
  deletePipelinePreset: vi.fn(),
}));

vi.mock('@/server/functions/job', () => ({
  listJobPresets: vi.fn(async () => ({
    presets: PRESETS,
    categories: [],
    total: PRESETS.length,
    limit: 100,
    offset: 0,
  })),
}));

describe('ChoosePipelineDialog', () => {
  it('blocks both single apply and multi-select for danmu recipes when the platform cannot record chat', async () => {
    const onApply = vi.fn();
    renderWithProviders(
      <ChoosePipelineDialog
        open={true}
        onOpenChange={() => {}}
        presets={PRESETS}
        recordDanmuOn={false}
        danmuUnsupported={true}
        canEnableDanmu={true}
        onApply={onApply}
      />,
    );

    const selectBurn = await screen.findByRole('checkbox', {
      name: /Select Burn Chat into Video/i,
    });
    expect(selectBurn).toBeDisabled();

    // Non-danmu recipes remain selectable and applicable.
    const selectMp4 = screen.getByRole('checkbox', {
      name: /Select Just MP4/i,
    });
    expect(selectMp4).not.toBeDisabled();
    const useButtons = screen.getAllByRole('button', { name: /^Use this$/i });
    expect(useButtons[0]).not.toBeDisabled();
    expect(useButtons[1]).toBeDisabled();

    fireEvent.click(useButtons[0]);
    expect(onApply).toHaveBeenCalledTimes(1);
    expect(onApply.mock.calls[0][0].enableDanmu).toBe(false);
  });

  it('enforces wizard UI invariants: empty plan disables Apply, danmuUnsupported locks chat, and returning to local clears deleteAfterUpload', async () => {
    const onApply = vi.fn();
    renderWithProviders(
      <ChoosePipelineDialog
        open={true}
        initialTab="wizard"
        onOpenChange={() => {}}
        presets={PRESETS}
        recordDanmuOn={false}
        danmuUnsupported={true}
        canEnableDanmu={false}
        onApply={onApply}
      />,
    );

    // Chat choices other than "No chat processing" are disabled on unsupported platforms.
    const chatGroup = await screen.findByRole('radiogroup', {
      name: /Chat \(Danmu\)/i,
    });
    expect(
      within(chatGroup).getByRole('radio', { name: /Burn chat into video/i }),
    ).toBeDisabled();
    expect(
      within(chatGroup).getByRole('radio', { name: /Subtitles \(\.ass\)/i }),
    ).toBeDisabled();

    // Switching format to "Keep original" leaves an empty plan and disables Apply.
    const formatGroup = screen.getByRole('radiogroup', {
      name: /Video format/i,
    });
    fireEvent.click(
      within(formatGroup).getByRole('radio', { name: /Keep original/i }),
    );
    const applyButton = screen.getByRole('button', {
      name: /Apply to this configuration/i,
    });
    expect(applyButton).toBeDisabled();

    // Selecting cloud storage + delete-after-upload, then switching back to local disk
    // resets deleteAfterUpload so re-selecting cloud starts safely with copy.
    const storageGroup = screen.getByRole('radiogroup', {
      name: /Where to keep it/i,
    });
    fireEvent.click(
      within(storageGroup).getByRole('radio', { name: /Cloud \(rclone\)/i }),
    );
    const deleteAfterUpload = screen.getByRole('checkbox', {
      name: /Delete local copy after upload/i,
    });
    fireEvent.click(deleteAfterUpload);
    expect(deleteAfterUpload).toHaveAttribute('aria-checked', 'true');

    fireEvent.click(
      within(storageGroup).getByRole('radio', { name: /Keep on this disk/i }),
    );
    expect(
      screen.queryByLabelText(/Remote destination root/i),
    ).not.toBeInTheDocument();

    fireEvent.click(
      within(storageGroup).getByRole('radio', { name: /Cloud \(rclone\)/i }),
    );
    expect(
      screen.getByRole('checkbox', {
        name: /Delete local copy after upload/i,
      }),
    ).toHaveAttribute('aria-checked', 'false');
  });
});
