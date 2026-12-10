import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { PAGE_SEARCH_PARAMS, searchParamsValidator } from '@/lib/search-params';

// Search params schema for URL persistence — keeps search/pagination in the URL
// so they survive navigation into workflows/$workflowId and reloads.
const validateSearch = searchParamsValidator({
  q: z.string().optional(),
  ...PAGE_SEARCH_PARAMS,
});

export const Route = createFileRoute('/_authed/_dashboard/pipeline/workflows/')(
  {
    validateSearch,
  },
);
