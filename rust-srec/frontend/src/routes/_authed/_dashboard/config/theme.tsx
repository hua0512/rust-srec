import { createFileRoute } from '@tanstack/react-router';

import { ThemePageSkeleton } from '@/components/config/appearance/theme-page-skeleton';

export const Route = createFileRoute('/_authed/_dashboard/config/theme')({
  pendingComponent: ThemePageSkeleton,
});
