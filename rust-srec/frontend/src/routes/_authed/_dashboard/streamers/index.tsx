import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { PAGE_SEARCH_PARAMS, searchParamsValidator } from '@/lib/search-params';
import { PrioritySchema } from '@/api/schemas/common';
import { StreamerGroupSchema } from '@/api/schemas/streamer';
import { streamersListQueryOptions } from '@/api/streamers';
import { awaitOnServer } from '@/lib/route-prefetch';

// Search params schema for URL persistence — keeps filters/search/pagination in
// the URL so they survive navigation into a streamer detail/edit page and reloads.
const validateSearch = searchParamsValidator({
  ...PAGE_SEARCH_PARAMS,
  q: z.string().optional(),
  platform: z.string().optional(),
  template: z.string().optional(),
  group: StreamerGroupSchema.optional(),
  priority: PrioritySchema.removeDefault().optional(),
  sort: z
    .enum([
      'name-asc',
      'name-desc',
      'priority-desc',
      'priority-asc',
      'updated-desc',
    ])
    .optional(),
});

export const Route = createFileRoute('/_authed/_dashboard/streamers/')({
  validateSearch,
  loaderDeps: ({ search }) => search,
  loader: ({ context: { queryClient }, deps }) =>
    awaitOnServer(queryClient.prefetchQuery(streamersListQueryOptions(deps))),
});
