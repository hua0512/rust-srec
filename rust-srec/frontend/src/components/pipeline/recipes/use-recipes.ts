import { useQuery } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import {
  STAGES,
  type JobPreset,
  type PipelineRecipe,
  type Stage,
} from '@/api/schemas';
import { fetchAllPages } from '@/server/all-pages';
import {
  createPipelinePreset,
  createPipelineRecipe,
  deletePipelinePreset,
  listPipelineRecipes,
} from '@/server/functions/pipeline';
import { listJobPresets } from '@/server/functions/job';
import type { StageStepsMap } from './recipe-plan';

/** Loads all pipeline recipes for the gallery, canvas matcher, and management page. */
export function usePipelineRecipes(
  options: {
    search?: string;
    limit?: number;
    offset?: number;
    enabled?: boolean;
  } = {},
) {
  const { search, limit = 100, offset = 0, enabled = true } = options;
  return useQuery({
    queryKey: queryKeys.pipeline.recipes.list({
      search: search ?? '',
      limit,
      offset,
    }),
    queryFn: () =>
      listPipelineRecipes({
        data: {
          search: search || undefined,
          limit,
          offset,
        },
      }),
    staleTime: 30_000,
    enabled,
  });
}

/** Loads all job presets once so recipe cards and the wizard can compute accurate outcome summaries. */
export function useRecipeJobPresets(enabled = true) {
  const { data } = useQuery({
    queryKey: queryKeys.jobPresets.list({ all: true }),
    queryFn: () =>
      fetchAllPages(async (page) => {
        const { presets, total } = await listJobPresets({ data: page });
        return { items: presets, total };
      }),
    staleTime: 60_000,
    enabled,
  });
  return data ?? NO_PRESETS;
}

const NO_PRESETS: readonly JobPreset[] = [];

const STAGE_SUFFIX: Record<Stage, string> = {
  segment: 'Every part',
  paired: 'Part + chat',
  session: 'Stream ended',
};

/**
 * Persists a three-stage post-processing setup as a reusable recipe.
 *
 * Stages that already hold a single `workflow` step reuse that workflow by
 * name; any other non-empty stage creates a dedicated workflow in
 * `pipeline_presets` first, then saves the recipe linking them together. If
 * any subsequent call fails, newly created stage workflows are rolled back
 * best-effort so retries do not collide with orphans.
 */
export async function saveStagesAsRecipe({
  name,
  description,
  stages,
  requiresDanmu,
}: {
  name: string;
  description?: string;
  stages: StageStepsMap;
  requiresDanmu?: boolean;
}): Promise<PipelineRecipe> {
  const trimmedName = name.trim();
  const nonEmptyStages = STAGES.filter((stage) => stages[stage].length > 0);
  const multipleStages = nonEmptyStages.length > 1;

  const workflowNames: Partial<Record<Stage, string>> = {};
  const createdWorkflowIds: string[] = [];

  try {
    for (const stage of nonEmptyStages) {
      const steps = stages[stage];
      if (steps.length === 1 && steps[0].step.type === 'workflow') {
        workflowNames[stage] = steps[0].step.name;
        continue;
      }
      const wfName = multipleStages
        ? `${trimmedName} (${STAGE_SUFFIX[stage]})`
        : trimmedName;
      const createdWorkflow = await createPipelinePreset({
        data: {
          name: wfName,
          description: description?.trim() || null,
          dag: {
            name: wfName,
            steps,
          },
        },
      });
      createdWorkflowIds.push(createdWorkflow.id);
      workflowNames[stage] = createdWorkflow.name;
    }

    return await createPipelineRecipe({
      data: {
        name: trimmedName,
        description: description?.trim() || null,
        segment_workflow: workflowNames.segment ?? null,
        paired_workflow: workflowNames.paired ?? null,
        session_workflow: workflowNames.session ?? null,
        requires_danmu: requiresDanmu ?? Boolean(workflowNames.paired),
      },
    });
  } catch (error) {
    await Promise.allSettled(
      createdWorkflowIds.map((id) => deletePipelinePreset({ data: id })),
    );
    throw error;
  }
}
