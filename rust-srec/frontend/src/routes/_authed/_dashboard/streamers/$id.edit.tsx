import { createFileRoute, redirect } from '@tanstack/react-router';
import { pipelineStageSearch } from '@/components/config/shared/pipeline-stage-search';

// Notifications already sent, and bookmarks, link to this address.
export const Route = createFileRoute('/_authed/_dashboard/streamers/$id/edit')({
  validateSearch: pipelineStageSearch,
  beforeLoad: ({ params, search }) => {
    throw redirect({
      to: '/streamers/$id',
      params,
      search: { tab: 'settings', ...search },
      replace: true,
    });
  },
});
