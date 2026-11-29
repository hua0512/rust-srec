import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { searchParamsValidator } from '@/lib/search-params';

const validateSearch = searchParamsValidator({
  q: z.string().optional(),
  page: z.number().int().min(1).optional(),
  size: z.number().int().positive().optional(),
});

export const Route = createFileRoute('/_authed/_dashboard/pipeline/recipes/')({
  validateSearch,
});
