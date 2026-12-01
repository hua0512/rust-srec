import { createFileRoute } from '@tanstack/react-router';
import { z } from 'zod';
import { searchParamsValidator } from '@/lib/search-params';

const validateSearch = searchParamsValidator({
  page: z.number().int().min(1).optional(),
  limit: z.number().int().positive().optional(),
  status: z
    .enum(['all', 'PENDING', 'DOWNLOADING', 'COMPLETED', 'FAILED', 'CANCELLED'])
    .optional(),
  search: z.string().optional(),
});

export const Route = createFileRoute('/_authed/_dashboard/downloads/')({
  validateSearch,
});
