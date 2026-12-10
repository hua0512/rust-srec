import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { PAGE_SEARCH_PARAMS, searchParamsValidator } from '@/lib/search-params';
import { DagStatusSchema } from '@/api/schemas/pipeline';

// Search params schema for URL persistence
const validateSearch = searchParamsValidator({
  q: z.string().optional(),
  status: DagStatusSchema.optional(),
  ...PAGE_SEARCH_PARAMS,
});

export const Route = createFileRoute('/_authed/_dashboard/pipeline/jobs/')({
  validateSearch,
});
