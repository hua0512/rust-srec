import { useSearch } from '@tanstack/react-router';
import { StageSchema, type Stage } from '@/api/schemas';
import { searchParamsValidator } from '@/lib/search-params';

/**
 * `?stage=` on the config editors that hold pipelines: the editor opens on its post-processing
 * tab at that stage. **Review setups** links there with the stage an entry's warnings are about.
 */
export const pipelineStageSearch = searchParamsValidator({
  stage: StageSchema.optional(),
});

/** The stage the current URL asks the editor to open at, if any. */
export function useLinkedPipelineStage(): Stage | undefined {
  const search: { stage?: unknown } = useSearch({ strict: false });
  const parsed = StageSchema.safeParse(search.stage);
  return parsed.success ? parsed.data : undefined;
}
