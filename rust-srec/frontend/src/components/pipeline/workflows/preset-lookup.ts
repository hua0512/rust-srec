import { useMemo } from 'react';
import { queryOptions, useQueries, useQuery } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import type { DagStepDefinition, PipelinePreset } from '@/api/schemas';
import { useProcessorContracts } from '@/components/pipeline/stage-fit';
import { listJobPresets } from '@/server/functions/job';
import { listPipelinePresets } from '@/server/functions/pipeline';
import {
  buildPresetProcessorMap,
  getDeleteAfterTransformStepIds,
} from './delete-warning';

// Pick the preset whose name equals `name`. Preset names are unique, and the backend resolves a
// `preset` step by exact name, so anything else is a different preset with a different processor.
// `listJobPresets({ name })` already filters server-side; this equality check keeps a row that
// arrived through any other filter (e.g. `search`, which also matches descriptions) from being
// mistaken for the named preset.
export function findPresetByName<T extends { name: string }>(
  presets: readonly T[] | undefined,
  name: string | null | undefined,
): T | null {
  if (!presets || !name) return null;
  return presets.find((p) => p.name === name) ?? null;
}

function presetByNameOptions(name: string | null, enabled: boolean) {
  return queryOptions({
    queryKey: queryKeys.jobPresets.byName(name),
    queryFn: () =>
      listJobPresets({ data: { name: name || undefined, limit: 1 } }),
    enabled: enabled && !!name,
  });
}

// Check isLoading/isError before treating a null preset as missing.
export function usePresetByName(name: string | null, enabled: boolean) {
  const { data, isLoading, isError } = useQuery(
    presetByNameOptions(name, enabled),
  );

  return { preset: findPresetByName(data?.presets, name), isLoading, isError };
}

// Resolve only referenced names. All editor surfaces share the dialog's exact-name cache,
// independent of the list endpoint's page limit.
export function useReferencedPresets(
  steps: DagStepDefinition[],
  enabled = true,
) {
  const names = [
    ...new Set(
      steps.flatMap(({ step }) => (step.type === 'preset' ? [step.name] : [])),
    ),
  ];
  return useQueries({
    queries: names.map((name) => presetByNameOptions(name, enabled)),
    combine: (results) => ({
      presets: results.flatMap((result, index) => {
        const preset = findPresetByName(result.data?.presets, names[index]);
        return !result.isError && preset ? [preset] : [];
      }),
      loading: names.filter((_, index) => results[index].isPending),
      failed: names.filter((_, index) => results[index].isError),
      missing: names.filter(
        (name, index) =>
          results[index].isSuccess &&
          !findPresetByName(results[index].data?.presets, name),
      ),
    }),
  });
}

// The workflow list has no exact-name filter, and other workflows whose name or description contains
// `name` can fill a page, so read on until the exact one turns up.
async function findWorkflowByName(
  name: string,
): Promise<PipelinePreset | null> {
  let offset = 0;
  while (true) {
    const page = await listPipelinePresets({
      data: { search: name, limit: 100, offset },
    });
    const workflow = findPresetByName(page.presets, name);
    offset += page.presets.length;
    if (workflow || page.presets.length === 0 || offset >= page.total) {
      return workflow;
    }
  }
}

// Resolves any `workflow` steps referenced in `steps` so the lifecycle canvas and outcome summary
// can inspect their inner steps and compatible stages.
export function useReferencedWorkflows(
  steps: DagStepDefinition[],
  enabled = true,
): PipelinePreset[] {
  const names = [
    ...new Set(
      steps.flatMap(({ step }) =>
        step.type === 'workflow' ? [step.name] : [],
      ),
    ),
  ];
  return useQueries({
    queries: names.map((name) => ({
      queryKey: queryKeys.pipeline.workflows.byName(name),
      queryFn: () => findWorkflowByName(name),
      enabled: enabled && !!name,
      staleTime: 60_000,
    })),
    combine: (results) =>
      results.flatMap((result) =>
        !result.isError && result.data ? [result.data] : [],
      ),
  });
}

// Resolves the referenced presets and flags delete steps wired after a transform step: they
// would delete the converted artifact produced by that step, not the original recording.
export function useDeleteAfterTransformWarnings(steps: DagStepDefinition[]) {
  const lookup = useReferencedPresets(steps);
  const contracts = useProcessorContracts();
  const warnedStepIds = useMemo(
    () =>
      getDeleteAfterTransformStepIds(
        steps,
        buildPresetProcessorMap(lookup.presets),
        contracts,
      ),
    [steps, lookup.presets, contracts],
  );
  return { lookup, warnedStepIds };
}
