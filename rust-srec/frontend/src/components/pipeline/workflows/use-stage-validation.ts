import { useEffect, useMemo, useState } from 'react';
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import type { DagStepDefinition, Stage, ValidationIssue } from '@/api/schemas';
import { validateDagDefinition } from '@/server/functions/pipeline';

const DEBOUNCE_MS = 400;
const NO_ISSUES: ValidationIssue[] = [];

/**
 * Coded issues for unsaved steps, re-checked 400 ms after the last edit. When `stage` is omitted
 * (the standalone workflow editor), only stage-independent checks run. `feedsLaterStage` says
 * whether a later stage has steps, which decides if a video that stays behind matters. Errors are left to the
 * save flow; an unreachable or older backend yields no issues, so the editor looks as it did
 * without these warnings.
 */
export function useStageValidation(
  steps: DagStepDefinition[],
  stage?: Stage,
  feedsLaterStage?: boolean,
): ValidationIssue[] {
  const serialized = JSON.stringify(steps);
  const [debounced, setDebounced] = useState(serialized);
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(serialized), DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [serialized]);

  const enabled = steps.length > 0;
  const { data } = useQuery({
    queryKey: queryKeys.pipeline.validation(
      stage ?? 'workflow',
      feedsLaterStage,
      debounced,
    ),
    queryFn: () =>
      validateDagDefinition({
        data: {
          dag: {
            name: stage ?? 'workflow',
            steps: JSON.parse(debounced) as DagStepDefinition[],
          },
          stage,
          feedsLaterStage,
        },
      }),
    enabled,
    retry: false,
    staleTime: 60_000,
    placeholderData: keepPreviousData,
  });

  const issues = enabled ? data?.issues : undefined;
  // Until the re-check lands, the previous result may name a step that was just removed.
  return useMemo(() => {
    if (!issues?.length) return NO_ISSUES;
    const ids = new Set(steps.map((step) => step.id));
    return issues.filter((issue) => !issue.step_id || ids.has(issue.step_id));
  }, [issues, steps]);
}
