import { createFileRoute, redirect } from '@tanstack/react-router';
import { sessionQueryOptions } from '@/api/session';
import { safeRedirectPath } from '@/lib/url';

export const Route = createFileRoute('/_public/login')({
  validateSearch: (search: Record<string, unknown>): { redirect?: string } => {
    return {
      redirect:
        typeof search.redirect === 'string' ? search.redirect : undefined,
    };
  },
  beforeLoad: async ({ context, search }) => {
    // Same cached check as the `/_authed` guard; a signed-out result is never
    // reused, so reaching this page after a sign-out always re-checks.
    const user = await context.queryClient.fetchQuery(sessionQueryOptions);
    if (user && !user.mustChangePassword) {
      const target = safeRedirectPath(search?.redirect);
      if (target) {
        throw redirect({ href: target, replace: true });
      }
      throw redirect({ to: '/dashboard', replace: true });
    }
  },
});
