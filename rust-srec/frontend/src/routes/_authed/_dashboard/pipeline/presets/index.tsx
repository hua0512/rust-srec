import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { PAGE_SEARCH_PARAMS, searchParamsValidator } from '@/lib/search-params';

// Search params schema for URL persistence — keeps category/search/pagination in
// the URL so they survive back-navigation from presets/$presetId and reloads.
const validateSearch = searchParamsValidator({
  category: z.string().optional(),
  q: z.string().optional(),
  ...PAGE_SEARCH_PARAMS,
});

export const Route = createFileRoute('/_authed/_dashboard/pipeline/presets/')({
  validateSearch,
});
