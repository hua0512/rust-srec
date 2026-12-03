import { createLazyFileRoute } from '@tanstack/react-router';
import { motion } from 'motion/react';
import { LicensePanel } from '@/components/config/license/license-panel';
import { containerVariants, itemVariants } from '@/lib/animation';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/license')({
  component: LicensePage,
});

function LicensePage() {
  return (
    <motion.div
      className="flex flex-col gap-6 pb-20"
      variants={containerVariants}
      initial="hidden"
      animate="visible"
    >
      <motion.div variants={itemVariants}>
        <LicensePanel />
      </motion.div>
    </motion.div>
  );
}
