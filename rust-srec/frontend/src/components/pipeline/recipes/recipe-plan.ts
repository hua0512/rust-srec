import {
  STAGES,
  type DagPipelineDefinition,
  type DagStepDefinition,
  type JobPreset,
  type PipelinePreset,
  type PipelineRecipe,
  type PipelineStep,
  type Stage,
} from '@/api/schemas';
import { simulateSteps } from '@/components/pipeline/file-simulation';
import { isCloudDrive2Destination } from '@/components/pipeline/presets/processor-schemas';
import type { PipelineFile } from '@/components/pipeline/processor-file-effects';
import {
  appendStep,
  createStepId,
  passToNextStage,
} from '@/components/pipeline/workflows/step-operations';

export type StageStepsMap = Record<Stage, DagStepDefinition[]>;

export interface RecipeApplicationPlan {
  stages: StageStepsMap;
  requiresDanmu: boolean;
  /** True when a single recipe was applied as linked `workflow` references. */
  linkedRecipe: PipelineRecipe | null;
}

function workflowStepId(name: string): string {
  const slug = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '_')
    .replace(/^_+|_+$/g, '');
  return slug ? `recipe_${slug}` : 'recipe_workflow';
}

/** Builds a single root `workflow` step referencing `workflowName`. */
export function linkedWorkflowStep(workflowName: string): DagStepDefinition {
  return {
    id: workflowStepId(workflowName),
    step: { type: 'workflow', name: workflowName },
    depends_on: [],
  };
}

function recipeWorkflowForStage(
  recipe: PipelineRecipe,
  stage: Stage,
): string | null {
  switch (stage) {
    case 'segment':
      return recipe.segment_workflow ?? null;
    case 'paired':
      return recipe.paired_workflow ?? null;
    case 'session':
      return recipe.session_workflow ?? null;
  }
}

/**
 * Returns the recipe that currently matches `stages` (each stage holds a single
 * `workflow` step pointing at the recipe's workflow for that stage, and stages
 * outside the recipe are empty), or `null` for custom setups.
 */
export function detectLinkedRecipe(
  stages: StageStepsMap,
  recipes: readonly PipelineRecipe[],
): PipelineRecipe | null {
  for (const recipe of recipes) {
    let matchedAny = false;
    let matchesAll = true;
    for (const stage of STAGES) {
      const expected = recipeWorkflowForStage(recipe, stage);
      const actual = stages[stage];
      if (!expected) {
        if (actual.length > 0) {
          matchesAll = false;
          break;
        }
        continue;
      }
      if (
        actual.length !== 1 ||
        actual[0].step.type !== 'workflow' ||
        actual[0].step.name !== expected
      ) {
        matchesAll = false;
        break;
      }
      matchedAny = true;
    }
    if (matchedAny && matchesAll) return recipe;
  }
  return null;
}

/**
 * Where a workflow belongs when several run one after the other in a stage:
 * those that make a video first, so that the others work with it, and those
 * that do not hand a video on last.
 */
function chainRank(
  step: DagStepDefinition,
  stage: Stage,
  recipes: readonly PipelineRecipe[],
  presets: readonly JobPreset[],
): number {
  const video: PipelineFile = { kind: 'video' };
  // "Every part" runs once per file; the later stages get the chat file along
  // with the video, without which burning it in does nothing.
  const files: PipelineFile[] =
    stage === 'segment' ? [video] : [video, { kind: 'chat' }];
  const { outputs } = simulateSteps([step], files, {
    presets,
    workflows: workflowsFromRecipes(recipes),
    parts: 'all',
    files,
    runs: [],
  });
  const videos = outputs.filter((file) => file.kind === 'video');
  if (videos.length === 0) return 2;
  return videos.some((file) => file !== video && !file.copyOf) ? 0 : 1;
}

/**
 * Builds the three-stage DAG steps for applying one or more recipes.
 *
 * Applying a single recipe links it directly (`workflow` step per defined stage)
 * so future edits to the recipe's workflows propagate. Combining multiple
 * recipes chains their stage workflows, skipping duplicate references, in the
 * order that lets each one receive the video it works on.
 */
export function planRecipeApplication(
  selectedRecipes: readonly PipelineRecipe[],
  presets: readonly JobPreset[],
): RecipeApplicationPlan {
  const stageSteps = (stage: Stage): DagStepDefinition[] => {
    const names = selectedRecipes.flatMap(
      (recipe) => recipeWorkflowForStage(recipe, stage) ?? [],
    );
    return [...new Set(names)]
      .map((name) => {
        const step = linkedWorkflowStep(name);
        return { step, rank: chainRank(step, stage, selectedRecipes, presets) };
      })
      .sort((a, b) => a.rank - b.rank)
      .reduce<DagStepDefinition[]>(
        (steps, { step }) => appendStep(steps, step),
        [],
      );
  };

  return {
    stages: {
      segment: stageSteps('segment'),
      paired: stageSteps('paired'),
      session: stageSteps('session'),
    },
    requiresDanmu: selectedRecipes.some(
      (recipe) => recipe.requires_danmu || Boolean(recipe.paired_workflow),
    ),
    linkedRecipe: selectedRecipes.length === 1 ? selectedRecipes[0] : null,
  };
}

/**
 * Replaces a single `workflow` step inside `steps` with local copies of the
 * workflow's concrete steps, preserving upstream/downstream dependencies and
 * avoiding ID collisions with sibling steps. Returns `null` if the step is not
 * a workflow or the referenced workflow definition cannot be found.
 */
export function detachWorkflowStep(
  steps: readonly DagStepDefinition[],
  stepId: string,
  workflows: readonly Pick<PipelinePreset, 'name' | 'dag'>[],
): DagStepDefinition[] | null {
  const targetIndex = steps.findIndex((step) => step.id === stepId);
  if (targetIndex < 0) return null;
  const target = steps[targetIndex];
  if (target.step.type !== 'workflow') return null;

  const workflowName = target.step.name;
  const workflow = workflows.find((wf) => wf.name === workflowName);
  if (!workflow || workflow.dag.steps.length === 0) return null;

  const remaining = steps.filter((step) => step.id !== stepId);
  const occupied = [...remaining];
  const idMap = new Map<string, string>();
  for (const inner of workflow.dag.steps) {
    const uniqueId = occupied.some((existing) => existing.id === inner.id)
      ? createStepId(inner.step, occupied)
      : inner.id;
    idMap.set(inner.id, uniqueId);
    occupied.push({ ...inner, id: uniqueId });
  }

  const upstream = target.depends_on ?? [];
  const expanded: DagStepDefinition[] = workflow.dag.steps.map((inner) => {
    const innerDeps = (inner.depends_on ?? []).map(
      (dep) => idMap.get(dep) ?? dep,
    );
    return {
      ...inner,
      id: idMap.get(inner.id) ?? inner.id,
      depends_on: innerDeps.length > 0 ? innerDeps : [...upstream],
      ...(target.continue_on_failure ? { continue_on_failure: true } : {}),
    };
  });

  const dependedOnInside = new Set(
    expanded.flatMap((inner) => inner.depends_on ?? []),
  );
  const leaves = expanded
    .filter((inner) => !dependedOnInside.has(inner.id))
    .map((inner) => inner.id);
  const detached = target.pass_to_next_stage
    ? leaves.reduce(passToNextStage, expanded)
    : expanded;

  const rewiredRemaining = remaining.map((step) => {
    if (!step.depends_on?.includes(stepId)) return step;
    const nextDeps = step.depends_on.flatMap((dep) =>
      dep === stepId ? leaves : [dep],
    );
    return { ...step, depends_on: [...new Set(nextDeps)] };
  });

  return [
    ...rewiredRemaining.slice(0, targetIndex),
    ...detached,
    ...rewiredRemaining.slice(targetIndex),
  ];
}

/** Collects resolved workflow definitions embedded inside a list of recipes. */
export function workflowsFromRecipes(
  recipes: readonly PipelineRecipe[],
): Pick<PipelinePreset, 'name' | 'dag'>[] {
  const byName = new Map<string, DagPipelineDefinition>();
  for (const recipe of recipes) {
    if (recipe.segment_workflow && recipe.segment_dag) {
      byName.set(recipe.segment_workflow, recipe.segment_dag);
    }
    if (recipe.paired_workflow && recipe.paired_dag) {
      byName.set(recipe.paired_workflow, recipe.paired_dag);
    }
    if (recipe.session_workflow && recipe.session_dag) {
      byName.set(recipe.session_workflow, recipe.session_dag);
    }
  }
  return [...byName.entries()].map(([name, dag]) => ({ name, dag }));
}

// ============================================================================
// Setup Wizard ("Choose what happens") Generator
// ============================================================================

export type WizardFormatChoice = 'keep' | 'mp4' | 'h265' | 'merge_mp4';
export type WizardChatChoice = 'ignore' | 'keep_xml' | 'ass' | 'burn_in';
export type WizardStorageChoice =
  | 'local'
  | 'rclone'
  | 'rship'
  | 'baidupcs'
  | 'aliyunpan'
  | 'clouddrive2'
  | 'folder';

export interface WizardAnswers {
  format: WizardFormatChoice;
  chat: WizardChatChoice;
  thumbnail: boolean;
  audioMp3: boolean;
  storage: WizardStorageChoice;
  /**
   * Cloud remote root or destination folder path. Optional, except for
   * CloudDrive2, which needs `/` and a drive name.
   */
  storageDestination: string;
  /** Remove original source files after converting, burning, or merging. */
  deleteOriginals: boolean;
  /** Remove local copies after uploading to cloud or moving to a folder. */
  deleteAfterUpload: boolean;
}

export const DEFAULT_WIZARD_ANSWERS: WizardAnswers = {
  format: 'mp4',
  chat: 'ignore',
  thumbnail: false,
  audioMp3: false,
  storage: 'local',
  storageDestination: '',
  deleteOriginals: false,
  deleteAfterUpload: false,
};

export interface WizardPlanResult {
  stages: StageStepsMap;
  requiresDanmu: boolean;
  isEmpty: boolean;
  /**
   * The storage choice needs a destination the answers lack; the plan must
   * not be applied or saved until it is filled in.
   */
  destinationInvalid: boolean;
}

/**
 * The step that sends the finished files to the chosen storage. Without a
 * destination it follows the built-in preset of that storage in `presets`.
 */
function storageStep(
  { storage, storageDestination }: WizardAnswers,
  removesLocal: boolean,
  presets: readonly JobPreset[],
): PipelineStep | null {
  const dest = storageDestination.trim();
  const destinationConfig = (preset: string): Record<string, unknown> =>
    dest
      ? { destination_root: dest }
      : presets.find((candidate) => candidate.name === preset)?.config;
  switch (storage) {
    case 'local':
      return null;
    case 'rclone':
      return dest
        ? {
            type: 'inline',
            processor: 'rclone',
            config: {
              operation: removesLocal ? 'move' : 'copy',
              destination_root: dest,
            },
          }
        : {
            type: 'preset',
            name: removesLocal ? 'upload_and_delete' : 'upload',
          };
    case 'rship':
      return dest || removesLocal
        ? {
            type: 'inline',
            processor: 'rship',
            config: {
              ...destinationConfig('rship_upload'),
              operation: removesLocal ? 'move' : 'copy',
            },
          }
        : { type: 'preset', name: 'rship_upload' };
    case 'baidupcs':
    case 'aliyunpan':
      return dest || removesLocal
        ? {
            type: 'inline',
            processor: storage,
            config: {
              ...destinationConfig(`${storage}_upload`),
              remove_source_after_upload: removesLocal,
            },
          }
        : { type: 'preset', name: `${storage}_upload` };
    case 'clouddrive2':
      // CloudDrive2 has no destination that works for everyone: the built-in
      // preset's folder exists only on a drive named "115".
      return {
        type: 'inline',
        processor: 'clouddrive2',
        config: {
          remove_source_after_upload: removesLocal,
          destination_root: dest,
        },
      };
    case 'folder':
      return dest
        ? {
            type: 'inline',
            processor: 'copy_move',
            config: {
              operation: removesLocal ? 'move' : 'copy',
              destination: dest,
            },
          }
        : { type: 'preset', name: removesLocal ? 'move' : 'copy' };
  }
}

/** These clients would fail, or upload to the top folder of the drive. */
function lacksDestination(step: PipelineStep): boolean {
  if (step.type !== 'inline') return false;
  if (!['rship', 'baidupcs', 'aliyunpan'].includes(step.processor)) {
    return false;
  }
  const config = step.config as { destination_root?: string };
  return !config.destination_root?.trim();
}

/**
 * Translates plain-language wizard choices into three-stage DAG steps.
 *
 * Two rules decide the order. A step that reads a file never runs next to one
 * that may delete it. And the thumbnail and audio steps do not hand on the
 * video they read, so whatever needs the video after them also depends on the
 * step that made it.
 */
export function buildWizardPlan(
  answers: WizardAnswers,
  presets: readonly JobPreset[],
): WizardPlanResult {
  const segment: DagStepDefinition[] = [];
  const paired: DagStepDefinition[] = [];
  const session: DagStepDefinition[] = [];

  /** Appends the chosen extras to `steps` and returns their ids. */
  const addExtras = (steps: DagStepDefinition[], dependsOn: string[]) => {
    const extras: DagStepDefinition[] = [];
    if (answers.thumbnail) {
      extras.push({
        id: 'thumbnail',
        step: { type: 'preset', name: 'thumbnail' },
        depends_on: dependsOn,
      });
    }
    if (answers.audioMp3) {
      extras.push({
        id: 'audio',
        step: { type: 'preset', name: 'audio_mp3' },
        depends_on: dependsOn,
      });
    }
    steps.push(...extras);
    return extras.map((step) => step.id);
  };
  /** Appends the step that stores the files, unless they stay on this disk. */
  const addStorage = (
    steps: DagStepDefinition[],
    dependsOn: string[],
    id = answers.storage === 'folder' ? 'copy_move' : 'upload',
    removesLocal = answers.deleteAfterUpload,
  ) => {
    const step = storageStep(answers, removesLocal, presets);
    if (step) steps.push({ id, step, depends_on: dependsOn });
  };

  const hasExtras = answers.thumbnail || answers.audioMp3;
  const merges = answers.format === 'merge_mp4';
  const burnsIn = answers.chat === 'burn_in';

  // --- Convert every part ---
  // Burn-in encodes the video itself, with the requested codec, so converting
  // it before would only encode it twice.
  if (answers.format === 'mp4' && !burnsIn) {
    segment.push({
      id: 'remux',
      step: {
        type: 'preset',
        name: answers.deleteOriginals ? 'remux_clean' : 'remux',
      },
      depends_on: [],
    });
  } else if (answers.format === 'h265' && !burnsIn) {
    segment.push({
      id: 'compress',
      step: answers.deleteOriginals
        ? {
            type: 'inline',
            processor: 'remux',
            config: {
              video_codec: 'h265',
              audio_codec: 'aac',
              audio_bitrate: '96k',
              preset: 'slow',
              crf: 28,
              format: 'mp4',
              faststart: true,
              overwrite: true,
              remove_input_on_success: true,
            },
          }
        : { type: 'preset', name: 'compress_hevc_max' },
      depends_on: [],
    });
  }

  const danmuToAss: PipelineStep = answers.deleteOriginals
    ? {
        type: 'inline',
        processor: 'danmaku_factory',
        config: {
          delete_source_xml_on_success: true,
        },
      }
    : { type: 'preset', name: 'danmu_to_ass' };

  if (answers.chat === 'ass') {
    segment.push({
      id: 'danmu_to_ass',
      step: danmuToAss,
      depends_on: segment.map((step) => step.id),
    });
  }

  if (burnsIn) {
    paired.push({ id: 'danmu_to_ass', step: danmuToAss, depends_on: [] });
    // Burn-in hands on everything it receives, so the extras go before it. A
    // merged video gets them once, at the end.
    const extras = merges ? [] : addExtras(paired, ['danmu_to_ass']);
    const burnH265 = answers.format === 'h265';
    paired.push({
      id: 'ass_burnin',
      step:
        burnH265 || answers.deleteOriginals
          ? {
              type: 'inline',
              processor: 'ass_burnin',
              config: {
                output_extension: 'mp4',
                ...(burnH265
                  ? {
                      video_codec: 'libx265',
                      audio_codec: 'aac',
                      crf: 28,
                      preset: 'slow',
                    }
                  : {}),
                ...(answers.deleteOriginals
                  ? {
                      delete_source_videos_on_success: true,
                      delete_source_ass_on_success: true,
                    }
                  : {}),
              },
            }
          : { type: 'preset', name: 'ass_burnin' },
      depends_on: ['danmu_to_ass', ...extras],
    });
  }

  if (merges) {
    session.push({
      id: 'merge',
      step: {
        type: 'inline',
        processor: 'merge',
        config: {
          format: 'mp4',
          faststart: true,
          overwrite: true,
          remove_input_on_success: answers.deleteOriginals,
          passthrough_non_video: true,
        },
      },
      depends_on: [],
    });
    addStorage(session, ['merge', ...addExtras(session, ['merge'])]);
  } else if (burnsIn || !hasExtras) {
    addStorage(session, []);
  } else if (answers.storage === 'local' || segment.length > 0) {
    // The last step so far hands on the video. Storing the files in the same
    // stage is the only way to send the video together with its extras.
    const video = segment.slice(-1).map((step) => step.id);
    addStorage(segment, [...video, ...addExtras(segment, video)]);
  } else if (answers.storage === 'folder') {
    // Made from the copies, the extras end up next to them.
    addStorage(session, []);
    addExtras(session, ['copy_move']);
  } else {
    // Nothing before the upload hands on the video, so the upload does. A
    // second one then sends the extras, and only it removes local files.
    addStorage(session, [], 'upload', false);
    addStorage(
      session,
      ['upload', ...addExtras(session, ['upload'])],
      'upload_extras',
    );
  }

  return {
    stages: { segment, paired, session },
    requiresDanmu: answers.chat !== 'ignore',
    isEmpty:
      segment.length === 0 && paired.length === 0 && session.length === 0,
    destinationInvalid:
      answers.storage === 'clouddrive2'
        ? !isCloudDrive2Destination(answers.storageDestination.trim())
        : [...segment, ...session].some(({ step }) => lacksDestination(step)),
  };
}
