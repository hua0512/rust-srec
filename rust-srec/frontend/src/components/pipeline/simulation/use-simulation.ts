import { createContext, useContext, useMemo } from 'react';
import {
  keepPreviousData,
  useQuery,
  type UseQueryResult,
} from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import {
  STAGES,
  type DagStepDefinition,
  type PipelinePreviewResponse,
  type PreviewPipelineDraft,
  type PreviewPipelineRequest,
  type Stage,
} from '@/api/schemas';
import { useDebouncedValue } from '@/hooks/use-debounced-value';
import { previewPipeline } from '@/server/functions/pipeline';

const DEBOUNCE_MS = 400;

/** The parts of the sample stream behind an editor, enough for a merge to have something to join. */
const EDITOR_SAMPLE_PARTS = 2;

export type SimulatedStages = Record<Stage, readonly DagStepDefinition[]>;

const NO_STAGES: SimulatedStages = { segment: [], paired: [], session: [] };

/**
 * The steps that run at every stage of the form an editor belongs to, so that one of them can be
 * simulated with the files the others leave it. Absent for a workflow, which has no other stages.
 */
export const SimulatedStagesContext = createContext<SimulatedStages | null>(
  null,
);

function dagOf(stage: Stage, steps: readonly DagStepDefinition[]) {
  return steps.length > 0 ? { name: stage, steps: [...steps] } : null;
}

export function draftOf(
  stages: SimulatedStages,
  recordDanmu: boolean | undefined,
): PreviewPipelineDraft {
  return {
    segment_pipeline: dagOf('segment', stages.segment),
    paired_pipeline: dagOf('paired', stages.paired),
    session_pipeline: dagOf('session', stages.session),
    record_danmu: recordDanmu ?? null,
  };
}

/**
 * What the backend makes of `request`. It alone knows what each action does with files, so
 * everything the editors say about files comes from here.
 */
export function useSimulation(
  request: PreviewPipelineRequest,
  enabled = true,
): UseQueryResult<PipelinePreviewResponse> {
  return useQuery({
    queryKey: queryKeys.pipeline.simulation(request),
    queryFn: () => previewPipeline({ data: request }),
    enabled,
    retry: false,
    staleTime: 60_000,
    placeholderData: keepPreviousData,
  });
}

/** Simulates unsaved `stages` over a sample stream, again 400 ms after the last edit. */
export function useEditorSimulation(
  stages: SimulatedStages,
  {
    recordDanmu,
    danmuUnsupported = false,
    enabled = true,
  }: {
    recordDanmu?: boolean;
    danmuUnsupported?: boolean;
    enabled?: boolean;
  } = {},
): UseQueryResult<PipelinePreviewResponse> {
  const serialized = JSON.stringify({
    sample: {
      parts: EDITOR_SAMPLE_PARTS,
      chat: !danmuUnsupported && recordDanmu !== false,
    },
    draft: draftOf(stages, recordDanmu ?? true),
  } satisfies PreviewPipelineRequest);
  const settled = useDebouncedValue(serialized, DEBOUNCE_MS);
  const request = useMemo(
    () => JSON.parse(settled) as PreviewPipelineRequest,
    [settled],
  );
  return useSimulation(
    request,
    enabled && STAGES.some((stage) => stages[stage].length > 0),
  );
}

/**
 * Simulates the steps an editor shows for `stage`, or those of a workflow, which runs as the last
 * stage does because that one receives every kind of file. The stream always has chat: a step that
 * waits for it should still say what it would do.
 */
export function useStepsSimulation(
  steps: readonly DagStepDefinition[],
  stage: Stage = 'session',
  enabled = true,
): PipelinePreviewResponse | undefined {
  const others = useContext(SimulatedStagesContext) ?? NO_STAGES;
  const { data } = useEditorSimulation(
    { ...others, [stage]: steps },
    { recordDanmu: true, enabled: enabled && steps.length > 0 },
  );
  return data;
}

/** The steps of `stage` that delete or move local files, by the ID they have in the editor. */
export function destructiveStepIds(
  simulation: PipelinePreviewResponse | undefined,
  stage: Stage,
): Set<string> {
  const steps =
    simulation?.stages.find((simulated) => simulated.stage === stage)?.steps ??
    [];
  return new Set(
    steps.filter((step) => step.removes_local).map((step) => step.submitted_id),
  );
}
