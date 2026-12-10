import {
  STAGES,
  type DagPipelineDefinition,
  type DagStepDefinition,
  type PipelinePreset,
  type PipelineRecipe,
  type Stage,
} from '@/api/schemas';
import { isCloudDrive2Destination } from '@/components/pipeline/presets/processor-schemas';
import {
  appendStep,
  createStepId,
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
 * Builds the three-stage DAG steps for applying one or more recipes.
 *
 * Applying a single recipe links it directly (`workflow` step per defined stage)
 * so future edits to the recipe's workflows propagate. Combining multiple
 * recipes merges their stage workflows in order, skipping duplicate references.
 */
export function planRecipeApplication(
  selectedRecipes: readonly PipelineRecipe[],
): RecipeApplicationPlan {
  const stages: StageStepsMap = {
    segment: [],
    paired: [],
    session: [],
  };
  const seenPerStage: Record<Stage, Set<string>> = {
    segment: new Set(),
    paired: new Set(),
    session: new Set(),
  };

  for (const recipe of selectedRecipes) {
    for (const stage of STAGES) {
      const workflowName = recipeWorkflowForStage(recipe, stage);
      if (!workflowName || seenPerStage[stage].has(workflowName)) continue;
      seenPerStage[stage].add(workflowName);
      stages[stage] = appendStep(
        stages[stage],
        linkedWorkflowStep(workflowName),
      );
    }
  }

  return {
    stages,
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
    };
  });

  const dependedOnInside = new Set(
    expanded.flatMap((inner) => inner.depends_on ?? []),
  );
  const leaves = expanded
    .filter((inner) => !dependedOnInside.has(inner.id))
    .map((inner) => inner.id);

  const rewiredRemaining = remaining.map((step) => {
    if (!step.depends_on?.includes(stepId)) return step;
    const nextDeps = step.depends_on.flatMap((dep) =>
      dep === stepId ? leaves : [dep],
    );
    return { ...step, depends_on: [...new Set(nextDeps)] };
  });

  return [
    ...rewiredRemaining.slice(0, targetIndex),
    ...expanded,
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
 * Translates plain-language wizard choices into clean, valid three-stage DAG
 * steps with safe dependency ordering (e.g. thumbnails run after a destructive
 * transcode so they never race for the original file, and cloud uploads run at
 * stream end after merging).
 */
export function buildWizardPlan(answers: WizardAnswers): WizardPlanResult {
  const segment: DagStepDefinition[] = [];
  const paired: DagStepDefinition[] = [];
  const session: DagStepDefinition[] = [];

  const dest = answers.storageDestination.trim();

  // --- Stage 1: Every part ---
  // Skip Stage 1 container/codec conversion when burn-in is chosen: Stage 2
  // encodes the paired video in one pass using the requested codec (`libx264`
  // or `libx265`) instead of transcoding twice.
  let segmentVideoStepId: string | null = null;

  if (answers.format === 'mp4' && answers.chat !== 'burn_in') {
    segmentVideoStepId = 'remux';
    segment.push({
      id: segmentVideoStepId,
      step: {
        type: 'preset',
        name: answers.deleteOriginals ? 'remux_clean' : 'remux',
      },
      depends_on: [],
    });
  } else if (answers.format === 'h265' && answers.chat !== 'burn_in') {
    segmentVideoStepId = 'compress';
    segment.push({
      id: segmentVideoStepId,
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

  // Run extras after any destructive video transform to avoid concurrent-read races.
  const extraDeps = segmentVideoStepId ? [segmentVideoStepId] : [];
  if (answers.thumbnail) {
    segment.push({
      id: 'thumbnail',
      step: { type: 'preset', name: 'thumbnail' },
      depends_on: extraDeps,
    });
  }
  if (answers.audioMp3) {
    segment.push({
      id: 'audio',
      step: { type: 'preset', name: 'audio_mp3' },
      depends_on: extraDeps,
    });
  }

  if (answers.chat === 'ass') {
    // Chain after existing Stage 1 leaves (which all pass skipped chat files
    // through) so destructive cleanup never races a parallel sibling root.
    const dependedOn = new Set(
      segment.flatMap((step) => step.depends_on ?? []),
    );
    const segmentLeaves = segment
      .filter((step) => !dependedOn.has(step.id))
      .map((step) => step.id);
    segment.push({
      id: 'danmu_to_ass',
      step: answers.deleteOriginals
        ? {
            type: 'inline',
            processor: 'danmaku_factory',
            config: {
              delete_source_xml_on_success: true,
            },
          }
        : { type: 'preset', name: 'danmu_to_ass' },
      depends_on: segmentLeaves,
    });
  }

  // --- Stage 2: Part + chat ready ---
  if (answers.chat === 'burn_in') {
    paired.push({
      id: 'danmu_to_ass',
      step: answers.deleteOriginals
        ? {
            type: 'inline',
            processor: 'danmaku_factory',
            config: {
              delete_source_xml_on_success: true,
            },
          }
        : { type: 'preset', name: 'danmu_to_ass' },
      depends_on: [],
    });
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
      depends_on: ['danmu_to_ass'],
    });
  }

  // --- Stage 3: Stream ended ---
  let sessionUpstream: string[] = [];

  if (answers.format === 'merge_mp4') {
    session.push({
      id: 'merge',
      step: answers.deleteOriginals
        ? {
            type: 'inline',
            processor: 'merge',
            config: {
              format: 'mp4',
              faststart: true,
              overwrite: true,
              remove_input_on_success: true,
              passthrough_non_video: true,
            },
          }
        : { type: 'preset', name: 'merge' },
      depends_on: [],
    });
    sessionUpstream = ['merge'];
  }

  if (answers.storage === 'rclone') {
    session.push({
      id: 'upload',
      step: dest
        ? {
            type: 'inline',
            processor: 'rclone',
            config: {
              operation: answers.deleteAfterUpload ? 'move' : 'copy',
              destination_root: dest,
            },
          }
        : {
            type: 'preset',
            name: answers.deleteAfterUpload ? 'upload_and_delete' : 'upload',
          },
      depends_on: sessionUpstream,
    });
  } else if (answers.storage === 'rship') {
    session.push({
      id: 'upload',
      step:
        dest || answers.deleteAfterUpload
          ? {
              type: 'inline',
              processor: 'rship',
              config: {
                operation: answers.deleteAfterUpload ? 'move' : 'copy',
                ...(dest ? { destination_root: dest } : {}),
              },
            }
          : { type: 'preset', name: 'rship_upload' },
      depends_on: sessionUpstream,
    });
  } else if (answers.storage === 'baidupcs') {
    session.push({
      id: 'upload',
      step:
        dest || answers.deleteAfterUpload
          ? {
              type: 'inline',
              processor: 'baidupcs',
              config: {
                remove_source_after_upload: answers.deleteAfterUpload,
                ...(dest ? { destination_root: dest } : {}),
              },
            }
          : { type: 'preset', name: 'baidupcs_upload' },
      depends_on: sessionUpstream,
    });
  } else if (answers.storage === 'aliyunpan') {
    session.push({
      id: 'upload',
      step:
        dest || answers.deleteAfterUpload
          ? {
              type: 'inline',
              processor: 'aliyunpan',
              config: {
                remove_source_after_upload: answers.deleteAfterUpload,
                ...(dest ? { destination_root: dest } : {}),
              },
            }
          : { type: 'preset', name: 'aliyunpan_upload' },
      depends_on: sessionUpstream,
    });
  } else if (answers.storage === 'clouddrive2') {
    // CloudDrive2 has no destination that works for everyone: the built-in
    // preset's folder exists only on a drive named "115".
    session.push({
      id: 'upload',
      step: {
        type: 'inline',
        processor: 'clouddrive2',
        config: {
          remove_source_after_upload: answers.deleteAfterUpload,
          destination_root: dest,
        },
      },
      depends_on: sessionUpstream,
    });
  } else if (answers.storage === 'folder') {
    session.push({
      id: 'copy_move',
      step: dest
        ? {
            type: 'inline',
            processor: 'copy_move',
            config: {
              operation: answers.deleteAfterUpload ? 'move' : 'copy',
              destination: dest,
            },
          }
        : {
            type: 'preset',
            name: answers.deleteAfterUpload ? 'move' : 'copy',
          },
      depends_on: sessionUpstream,
    });
  }

  const requiresDanmu = answers.chat !== 'ignore';
  const isEmpty =
    segment.length === 0 && paired.length === 0 && session.length === 0;

  return {
    stages: { segment, paired, session },
    requiresDanmu,
    isEmpty,
    destinationInvalid:
      answers.storage === 'clouddrive2' && !isCloudDrive2Destination(dest),
  };
}
