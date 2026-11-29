import { createFileRoute } from '@tanstack/react-router';
import { pipelineStageSearch } from '@/components/config/shared/pipeline-stage-search';

export const Route = createFileRoute(
  '/_authed/_dashboard/config/platforms/$platformId',
)({
  validateSearch: pipelineStageSearch,
});
