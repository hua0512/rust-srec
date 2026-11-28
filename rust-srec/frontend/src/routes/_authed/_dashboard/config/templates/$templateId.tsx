import { createFileRoute } from '@tanstack/react-router';
import { templateEditorSearch } from '@/components/config/shared/pipeline-stage-search';

export const Route = createFileRoute(
  '/_authed/_dashboard/config/templates/$templateId',
)({
  validateSearch: templateEditorSearch,
});
