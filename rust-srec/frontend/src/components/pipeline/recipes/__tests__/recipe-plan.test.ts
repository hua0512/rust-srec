import { describe, expect, it } from 'vitest';
import type {
  DagStepDefinition,
  JobPreset,
  PipelineRecipe,
} from '@/api/schemas';
import { simulatePipeline } from '../../pipeline-outcome';
import {
  buildWizardPlan,
  DEFAULT_WIZARD_ANSWERS,
  detectLinkedRecipe,
  detachWorkflowStep,
  linkedWorkflowStep,
  planRecipeApplication,
  workflowsFromRecipes,
  type WizardAnswers,
} from '../recipe-plan';

/** The built-in presets the plans use, with the settings that decide what happens to files. */
const PRESETS: JobPreset[] = Object.entries({
  remux: ['remux', { format: 'mp4' }],
  remux_clean: ['remux', { format: 'mp4', remove_input_on_success: true }],
  compress_hevc_max: ['remux', { format: 'mp4' }],
  thumbnail: ['thumbnail', {}],
  audio_mp3: ['audio_extract', { format: 'mp3' }],
  danmu_to_ass: ['danmaku_factory', { passthrough_inputs: true }],
  ass_burnin: [
    'ass_burnin',
    {
      output_extension: 'mp4',
      passthrough_inputs: true,
      exclude_ass_from_passthrough: true,
    },
  ],
  merge: ['merge', {}],
  upload: ['rclone', { operation: 'copy' }],
  upload_and_delete: ['rclone', { operation: 'move' }],
  copy: ['copy_move', { operation: 'copy' }],
  move: ['copy_move', { operation: 'move' }],
  baidupcs_upload: ['baidupcs', {}],
} satisfies Record<string, [string, Record<string, unknown>]>).map(
  ([name, [processor, config]]) => ({
    id: `preset-${name}`,
    name,
    processor,
    config,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  }),
);

const RECIPES: PipelineRecipe[] = [
  {
    id: 'recipe-just-mp4',
    name: 'Just MP4',
    description: 'Convert to MP4',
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
    id: 'recipe-burn-and-cloud',
    name: 'Burn Chat & Back Up to Cloud',
    description: 'Burn chat then upload',
    segment_workflow: null,
    paired_workflow: 'Burn Chat into Video',
    session_workflow: 'Upload and Clean Up',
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
    session_dag: {
      name: 'Upload and Clean Up',
      steps: [
        {
          id: 'upload',
          step: { type: 'preset', name: 'upload_and_delete' },
          depends_on: [],
        },
      ],
    },
    stages: ['paired', 'session'],
    requires_danmu: true,
    required_tools: ['ffmpeg', 'danmaku_factory', 'rclone'],
    missing_tools: ['rclone'],
    used_by: [],
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
];

describe('recipe-plan', () => {
  it('links a single recipe by stage workflow reference and detects it back', () => {
    const applied = planRecipeApplication([RECIPES[1]], PRESETS);
    expect(applied.linkedRecipe?.id).toBe('recipe-burn-and-cloud');
    expect(applied.requiresDanmu).toBe(true);
    expect(applied.stages.segment).toEqual([]);
    expect(applied.stages.paired[0]?.step).toEqual({
      type: 'workflow',
      name: 'Burn Chat into Video',
    });
    expect(applied.stages.session[0]?.step).toEqual({
      type: 'workflow',
      name: 'Upload and Clean Up',
    });

    expect(detectLinkedRecipe(applied.stages, RECIPES)?.id).toBe(
      'recipe-burn-and-cloud',
    );
    expect(
      detectLinkedRecipe({ segment: [], paired: [], session: [] }, RECIPES),
    ).toBeNull();

    // Adding an extra step or a second workflow in a stage turns the setup into Custom.
    const customized = {
      ...applied.stages,
      segment: [
        {
          id: 'thumb-0',
          step: { type: 'preset' as const, name: 'thumbnail' },
          depends_on: [],
        },
      ],
    };
    expect(detectLinkedRecipe(customized, RECIPES)).toBeNull();
    expect(
      detectLinkedRecipe(
        {
          ...applied.stages,
          paired: [
            ...applied.stages.paired,
            linkedWorkflowStep('Extra Workflow'),
          ],
        },
        RECIPES,
      ),
    ).toBeNull();
  });

  it('merges multiple selected recipes across stages, chains distinct workflows, and deduplicates repeats', () => {
    const duplicate = {
      ...RECIPES[0],
      id: 'recipe-other',
      session_workflow: 'Upload and Clean Up',
    };
    const extraSegment = {
      ...RECIPES[0],
      id: 'recipe-extra-seg',
      segment_workflow: 'Remux and Clean',
    };
    const combined = planRecipeApplication(
      [RECIPES[0], RECIPES[1], duplicate, extraSegment],
      PRESETS,
    );
    expect(combined.linkedRecipe).toBeNull();
    expect(combined.requiresDanmu).toBe(true);
    expect(combined.stages.segment.map((s) => s.step)).toEqual([
      { type: 'workflow', name: 'Remux to MP4' },
      { type: 'workflow', name: 'Remux and Clean' },
    ]);
    // Second workflow in the same stage chains after the first.
    expect(combined.stages.segment[1]?.depends_on).toEqual([
      combined.stages.segment[0]!.id,
    ]);
    expect(combined.stages.paired.map((s) => s.step)).toEqual([
      { type: 'workflow', name: 'Burn Chat into Video' },
    ]);
    expect(combined.stages.session.map((s) => s.step)).toEqual([
      { type: 'workflow', name: 'Upload and Clean Up' },
    ]);
  });

  it('merges before it uploads, whichever recipe was picked first', () => {
    const merge: PipelineRecipe = {
      ...RECIPES[0],
      id: 'recipe-merge',
      name: 'Merge into One MP4',
      segment_workflow: null,
      segment_dag: null,
      session_workflow: 'Merge Parts',
      session_dag: {
        name: 'Merge Parts',
        steps: [
          {
            id: 'merge',
            step: { type: 'preset', name: 'merge' },
            depends_on: [],
          },
        ],
      },
      stages: ['session'],
    };
    const { stages } = planRecipeApplication([RECIPES[1], merge], PRESETS);
    expect(stages.session.map((step) => step.step)).toEqual([
      { type: 'workflow', name: 'Merge Parts' },
      { type: 'workflow', name: 'Upload and Clean Up' },
    ]);
    expect(stages.session[1].depends_on).toEqual([stages.session[0].id]);
  });

  it('burns the chat in before it uploads, whichever recipe was picked first', () => {
    const upload: PipelineRecipe = {
      ...RECIPES[1],
      id: 'recipe-upload-parts',
      name: 'Upload Parts',
      paired_workflow: 'Upload Part',
      paired_dag: {
        name: 'Upload Part',
        steps: [
          {
            id: 'upload',
            step: { type: 'preset', name: 'upload' },
            depends_on: [],
          },
        ],
      },
      session_workflow: null,
      session_dag: null,
      stages: ['paired'],
    };
    const { stages } = planRecipeApplication([upload, RECIPES[1]], PRESETS);
    expect(stages.paired.map((step) => step.step)).toEqual([
      { type: 'workflow', name: 'Burn Chat into Video' },
      { type: 'workflow', name: 'Upload Part' },
    ]);
  });

  it('detaches a workflow step into local steps, rewiring upstream/downstream edges and deduplicating IDs', () => {
    const stageSteps: DagStepDefinition[] = [
      {
        id: 'danmu_to_ass',
        step: { type: 'preset', name: 'thumbnail' },
        depends_on: [],
      },
      {
        ...linkedWorkflowStep('Burn Chat into Video'),
        depends_on: ['danmu_to_ass'],
      },
      {
        id: 'after',
        step: { type: 'preset', name: 'upload' },
        depends_on: ['recipe_burn_chat_into_video'],
      },
    ];

    const detached = detachWorkflowStep(
      stageSteps,
      'recipe_burn_chat_into_video',
      workflowsFromRecipes(RECIPES),
    );
    expect(detached).not.toBeNull();
    // Colliding inner `danmu_to_ass` ID is renamed and internal + downstream edges stay intact.
    const ids = detached!.map((s) => s.id);
    expect(new Set(ids).size).toBe(4);
    expect(detached![1]?.depends_on).toEqual(['danmu_to_ass']);
    expect(detached![2]?.depends_on).toEqual([detached![1]!.id]);
    expect(detached![3]?.depends_on).toEqual([detached![2]!.id]);
  });

  it('keeps what a workflow step hands on, and that it may fail, when it is detached', () => {
    const detached = detachWorkflowStep(
      [
        {
          ...linkedWorkflowStep('Burn Chat into Video'),
          continue_on_failure: true,
          pass_to_next_stage: true,
        },
      ],
      'recipe_burn_chat_into_video',
      workflowsFromRecipes(RECIPES),
    );
    // Only the workflow's last step handed files on, so only that one still does.
    expect(
      detached!.map((s) => [
        s.id,
        s.continue_on_failure ?? false,
        s.pass_to_next_stage ?? false,
      ]),
    ).toEqual([
      ['danmu_to_ass', true, false],
      ['ass_burnin', true, true],
    ]);
  });

  it('generates safe multi-stage wizard plans with proper ordering and danmu side effects', () => {
    // 1. MP4 + burn-in avoids redundant Stage 1 remux and sets requiresDanmu.
    const burnMp4 = buildWizardPlan(
      {
        ...DEFAULT_WIZARD_ANSWERS,
        format: 'mp4',
        chat: 'burn_in',
        deleteOriginals: true,
      },
      PRESETS,
    );
    expect(burnMp4.requiresDanmu).toBe(true);
    expect(burnMp4.stages.segment).toEqual([]);
    expect(burnMp4.stages.paired.map((s) => s.id)).toEqual([
      'danmu_to_ass',
      'ass_burnin',
    ]);
    expect(burnMp4.stages.paired[1]?.depends_on).toEqual(['danmu_to_ass']);

    // 2. H.265 + thumbnail + deleteOriginals chains thumbnail after compress so it never races.
    const h265Thumb = buildWizardPlan(
      {
        ...DEFAULT_WIZARD_ANSWERS,
        format: 'h265',
        thumbnail: true,
        deleteOriginals: true,
      },
      PRESETS,
    );
    expect(h265Thumb.stages.segment.map((s) => s.id)).toEqual([
      'compress',
      'thumbnail',
    ]);
    expect(h265Thumb.stages.segment[1]?.depends_on).toEqual(['compress']);

    // 3. Merge + rclone move chains upload after merge in Stage 3.
    const mergeUpload = buildWizardPlan(
      {
        ...DEFAULT_WIZARD_ANSWERS,
        format: 'merge_mp4',
        storage: 'rclone',
        storageDestination: 'gdrive:/streams',
        deleteOriginals: true,
        deleteAfterUpload: true,
      },
      PRESETS,
    );
    expect(mergeUpload.stages.session.map((s) => s.id)).toEqual([
      'merge',
      'upload',
    ]);
    expect(mergeUpload.stages.session[1]?.depends_on).toEqual(['merge']);
    expect(mergeUpload.stages.session[1]?.step).toEqual({
      type: 'inline',
      processor: 'rclone',
      config: { operation: 'move', destination_root: 'gdrive:/streams' },
    });

    // 4. MP4 + ASS + deleteOriginals runs one after the other, so no step reads a file another
    // one is deleting.
    const mp4AssClean = buildWizardPlan(
      {
        ...DEFAULT_WIZARD_ANSWERS,
        format: 'mp4',
        chat: 'ass',
        thumbnail: true,
        deleteOriginals: true,
      },
      PRESETS,
    );
    expect(mp4AssClean.stages.segment.map((s) => s.id)).toEqual([
      'remux',
      'danmu_to_ass',
      'thumbnail',
    ]);
    expect(mp4AssClean.stages.segment[1]?.depends_on).toEqual(['remux']);
    expect(mp4AssClean.stages.segment[2]?.depends_on).toEqual(['danmu_to_ass']);

    // 5. H.265 + burn_in skips Stage 1 compress and encodes once with libx265 in Stage 2.
    const h265Burn = buildWizardPlan(
      {
        ...DEFAULT_WIZARD_ANSWERS,
        format: 'h265',
        chat: 'burn_in',
        deleteOriginals: true,
      },
      PRESETS,
    );
    expect(h265Burn.stages.segment).toEqual([]);
    expect(h265Burn.stages.paired[1]?.step).toEqual({
      type: 'inline',
      processor: 'ass_burnin',
      config: {
        output_extension: 'mp4',
        video_codec: 'libx265',
        audio_codec: 'aac',
        crf: 28,
        preset: 'slow',
        delete_source_videos_on_success: true,
        delete_source_ass_on_success: true,
      },
    });
  });

  it('stores the finished video together with its extras, whatever is chosen', () => {
    const options = <K extends keyof WizardAnswers>(
      key: K,
      values: readonly WizardAnswers[K][],
      base: readonly WizardAnswers[],
    ) =>
      base.flatMap((answers) => values.map((v) => ({ ...answers, [key]: v })));

    let all: readonly WizardAnswers[] = [
      { ...DEFAULT_WIZARD_ANSWERS, storageDestination: '/there' },
    ];
    all = options('format', ['keep', 'mp4', 'h265', 'merge_mp4'], all);
    all = options('chat', ['ignore', 'keep_xml', 'ass', 'burn_in'], all);
    all = options('thumbnail', [false, true], all);
    all = options('audioMp3', [false, true], all);
    all = options('storage', ['local', 'rclone', 'baidupcs', 'folder'], all);
    all = options('deleteOriginals', [false, true], all);
    all = options('deleteAfterUpload', [false, true], all);

    for (const answers of all) {
      const { stages, requiresDanmu } = buildWizardPlan(answers, PRESETS);
      const { files } = simulatePipeline({
        stages,
        recordDanmuOn: requiresDanmu,
        presets: PRESETS,
      });
      const stored = files
        .filter((file) => {
          if (answers.storage === 'folder') return file.folder && !file.removed;
          if (answers.storage === 'local') return !file.removed;
          return file.uploadedTo;
        })
        .map((file) => file.video ?? file.kind);

      const video =
        answers.format === 'merge_mp4'
          ? 'merged'
          : answers.chat === 'burn_in'
            ? 'burned'
            : answers.format === 'keep'
              ? 'original'
              : 'converted';
      expect(stored, JSON.stringify(answers)).toEqual(
        expect.arrayContaining([
          video,
          ...(answers.thumbnail ? ['image'] : []),
          ...(answers.audioMp3 ? ['audio'] : []),
          ...(answers.chat === 'ass' ? ['subtitle'] : []),
        ]),
      );

      // These clients leave a file alone that an earlier upload has sent.
      const sentTwice =
        answers.storage === 'baidupcs' &&
        answers.format === 'keep' &&
        (answers.chat === 'ignore' || answers.chat === 'keep_xml') &&
        (answers.thumbnail || answers.audioMp3);
      if (
        answers.storage !== 'local' &&
        answers.deleteOriginals &&
        answers.deleteAfterUpload &&
        !sentTwice
      ) {
        const left = files.filter((file) => !file.removed && !file.folder);
        expect(left, JSON.stringify(answers)).toEqual([]);
      }
    }
  });

  it('sends the files where the built-in preset does when no destination is given', () => {
    for (const storage of ['baidupcs', 'aliyunpan', 'rship'] as const) {
      for (const thumbnail of [false, true]) {
        const answers: WizardAnswers = {
          ...DEFAULT_WIZARD_ANSWERS,
          format: 'keep',
          thumbnail,
          storage,
          deleteAfterUpload: true,
        };
        const plan = buildWizardPlan(answers, [
          {
            ...PRESETS[0],
            name: `${storage}_upload`,
            processor: storage,
            config: {
              destination_root: '/preset/{streamer}',
              max_retries: 3,
              operation: 'copy',
              remove_source_after_upload: false,
            },
          },
        ]);
        expect(plan.destinationInvalid).toBe(false);
        expect(plan.stages.session.at(-1)?.step).toMatchObject({
          processor: storage,
          config: {
            destination_root: '/preset/{streamer}',
            max_retries: 3,
            ...(storage === 'rship'
              ? { operation: 'move' }
              : { remove_source_after_upload: true }),
          },
        });
        expect(buildWizardPlan(answers, []).destinationInvalid).toBe(true);
      }
    }
  });

  it('blocks a CloudDrive2 plan until the destination names a drive', () => {
    const clouddrive2 = (storageDestination: string) =>
      buildWizardPlan(
        {
          ...DEFAULT_WIZARD_ANSWERS,
          storage: 'clouddrive2',
          storageDestination,
        },
        PRESETS,
      );

    for (const destination of ['', '/', ' / ', '115/Recordings']) {
      expect(clouddrive2(destination).destinationInvalid, destination).toBe(
        true,
      );
    }
    const plan = clouddrive2(' /115/Recordings ');
    expect(plan.destinationInvalid).toBe(false);
    expect(plan.stages.session).toEqual([
      {
        id: 'upload',
        step: {
          type: 'inline',
          processor: 'clouddrive2',
          config: {
            remove_source_after_upload: false,
            destination_root: '/115/Recordings',
          },
        },
        depends_on: [],
      },
    ]);
  });
});
