import { createFileRoute, redirect } from '@tanstack/react-router';

export const Route = createFileRoute('/_authed/_dashboard/config/language')({
  beforeLoad: () => {
    throw redirect({
      to: '/config/theme',
      replace: true,
    });
  },
});
