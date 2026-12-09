import * as React from 'react';
import { createLazyFileRoute, Outlet } from '@tanstack/react-router';
import { motion } from 'motion/react';

import { SettingsCardSkeleton } from '@/components/config/settings-card-skeleton';

export const Route = createLazyFileRoute('/_authed/_dashboard/config')({
  component: ConfigLayout,
});

export function ConfigLayout() {
  return (
    <div className="@container w-full min-w-0 pb-16">
      <motion.div
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        transition={{ duration: 0.2 }}
      >
        <React.Suspense
          fallback={
            <div className="space-y-6">
              <SettingsCardSkeleton sections={[3, 2]} />
            </div>
          }
        >
          <Outlet />
        </React.Suspense>
      </motion.div>
    </div>
  );
}
