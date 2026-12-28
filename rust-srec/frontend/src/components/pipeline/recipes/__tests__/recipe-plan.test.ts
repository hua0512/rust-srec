import { describe, expect, it } from 'vitest';
import type { DagStepDefinition, PipelineRecipe } from '@/api/schemas';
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

/** What the backend says each stage of a recipe hands on of the video. */
const outcome = (
  videos: NonNullable<PipelineRecipe['outcome']>['videos'],
): PipelineRecipe['outcome'] => ({
  kept_local: [],
  uploaded: [],
  removed_local: [],
  has_uncertain_steps: false,
  videos,
});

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
    outcome: outcome([
      { stage: 'paired', hands_on: 'new' },
      { stage: 'session', hands_on: 'none' },
    ]),
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
];

describe('recipe-plan', () => {
  it('links a single recipe by stage workflow reference and detects it back', () => {
    const applied = planRecipeApplication([RECIPES[1]]);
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
    const combined = planRecipeApplication([
      RECIPES[0],
      RECIPES[1],
      duplicate,
      extraSegment,
    ]);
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
      stages: ['session'],
      outcome: outcome([{ stage: 'session', hands_on: 'new' }]),
    };
    const { stages } = planRecipeApplication([RECIPES[1], merge]);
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
      paired_dag: null,
      session_workflow: null,
      session_dag: null,
      stages: ['paired'],
      outcome: outcome([{ stage: 'paired', hands_on: 'unchanged' }]),
    };
    const { stages } = planRecipeApplication([upload, RECIPES[1]]);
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
      [],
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
      [],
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
      [],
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
      [],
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
      [],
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

  // The backend knows what a plan does with files, so its test
  // `setup_wizard_plans_store_the_finished_video_with_its_extras` simulates the plans written here.
  it('hands the plans of its choices to the backend test that simulates them', async () => {
    const plans: string[] = [];
    for (const format of ['keep', 'mp4', 'h265', 'merge_mp4'] as const) {
      for (const chat of ['ignore', 'keep_xml', 'ass', 'burn_in'] as const) {
        // Only a merge does something with chat files that are kept as they are.
        if (chat === 'keep_xml' && format !== 'merge_mp4') continue;
        for (const extras of [false, true]) {
          for (const storage of ['local', 'rclone', 'folder'] as const) {
            const { stages, requiresDanmu, isEmpty } = buildWizardPlan(
              {
                format,
                chat,
                thumbnail: extras,
                audioMp3: extras,
                storage,
                storageDestination: storage === 'local' ? '' : '/there',
                deleteOriginals: true,
                deleteAfterUpload: storage !== 'local',
              },
              [],
            );
            // Not offered.
            if (isEmpty) continue;
            const video =
              format === 'merge_mp4'
                ? 'merged'
                : chat === 'burn_in'
                  ? 'burned'
                  : format === 'keep'
                    ? 'original'
                    : 'converted';
            plans.push(
              JSON.stringify({
                choices: [format, chat, extras ? 'extras' : null, storage]
                  .filter(Boolean)
                  .join(', '),
                storage,
                chat: requiresDanmu,
                stored: [
                  video,
                  ...(extras ? ['image', 'audio'] : []),
                  ...(chat === 'ass' ? ['subtitle'] : []),
                  ...(chat === 'keep_xml' ? ['chat'] : []),
                ],
                stages,
              }),
            );
          }
        }
      }
    }
    await expect(`[\n${plans.join(',\n')}\n]\n`).toMatchFileSnapshot(
      '../../../../../../tests/fixtures/setup_wizard_plans.json',
    );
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
            id: `preset-${storage}`,
            name: `${storage}_upload`,
            processor: storage,
            config: {
              destination_root: '/preset/{streamer}',
              max_retries: 3,
              operation: 'copy',
              remove_source_after_upload: false,
            },
            created_at: '2026-01-01T00:00:00Z',
            updated_at: '2026-01-01T00:00:00Z',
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
        [],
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
