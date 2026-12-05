import { createLazyFileRoute, Outlet } from '@tanstack/react-router';
import { motion } from 'motion/react';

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
        <Outlet />
      </motion.div>
    </div>
  );
}
