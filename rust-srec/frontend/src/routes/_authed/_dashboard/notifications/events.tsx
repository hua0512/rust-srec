import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { PAGE_SEARCH_PARAMS, searchParamsValidator } from '@/lib/search-params';

// Search params schema for URL persistence — keeps the event-type/priority
// filters, the streamer search, and pagination in the URL so they survive
// navigating away from the events feed and reloads.
const validateSearch = searchParamsValidator({
  type: z.string().optional(),
  priority: z.string().optional(),
  q: z.string().optional(),
  ...PAGE_SEARCH_PARAMS,
});

export const Route = createFileRoute(
  '/_authed/_dashboard/notifications/events',
)({
  validateSearch,
});
