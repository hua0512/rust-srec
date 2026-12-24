import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';

import { StageSchema } from '@/api/schemas';
import { streamerQueryOptions } from '@/api/streamers';
import { awaitOnServer } from '@/lib/route-prefetch';
import { PAGE_SEARCH_PARAMS, searchParamsValidator } from '@/lib/search-params';

const validateSearch = searchParamsValidator({
  /** The open tab; the overview when absent. */
  tab: z.enum(['recordings', 'settings']).optional(),
  /** Opens the settings at this post-processing stage. */
  stage: StageSchema.optional(),
  // Of the recordings.
  ...PAGE_SEARCH_PARAMS,
});

export const Route = createFileRoute('/_authed/_dashboard/streamers/$id/')({
  validateSearch,
  loader: ({ context: { queryClient }, params }) =>
    awaitOnServer(queryClient.prefetchQuery(streamerQueryOptions(params.id))),
});
