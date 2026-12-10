import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { PAGE_SEARCH_PARAMS, searchParamsValidator } from '@/lib/search-params';

const validateSearch = searchParamsValidator({
  q: z.string().optional(),
  ...PAGE_SEARCH_PARAMS,
});

export const Route = createFileRoute('/_authed/_dashboard/pipeline/recipes/')({
  validateSearch,
});
