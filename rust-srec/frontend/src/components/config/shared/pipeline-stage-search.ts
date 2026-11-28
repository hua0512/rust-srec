import { z } from 'zod';
import { StageSchema } from '@/api/schemas';
import { searchParamsValidator } from '@/lib/search-params';

/**
 * `?stage=` on the config editors that hold pipelines: the editor opens on its post-processing
 * tab at that stage. **Review setups** links there with the stage an entry's warnings are about.
 * Each route passes the value down to its own top-level editor, so nested editors (a template's
 * per-platform overrides) ignore it.
 */
export const pipelineStageSearch = searchParamsValidator({
  stage: StageSchema.optional(),
});

/**
 * The template editor's search: `?platform=` opens its per-platform overrides, where a
 * platform's own pipelines live.
 */
export const templateEditorSearch = searchParamsValidator({
  stage: StageSchema.optional(),
  platform: z.string().optional(),
});
