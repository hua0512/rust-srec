import { createLazyFileRoute } from '@tanstack/react-router';
import { motion } from 'motion/react';
import { LogFileBrowser } from '@/components/logging/log-file-browser';
import { LogViewer } from '@/components/logging/log-viewer';
import { ModuleLogLevelsCard } from '@/components/logging/module-log-levels-card';
import { containerVariants, itemVariants } from '@/lib/animation';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/logging')({
  component: LoggingConfigPage,
});

function LoggingConfigPage() {
  return (
    <motion.div
      className="flex flex-col gap-6 pb-20"
      variants={containerVariants}
      initial="hidden"
      animate="visible"
    >
      <motion.div variants={itemVariants}>
        <ModuleLogLevelsCard />
      </motion.div>

      <motion.div variants={itemVariants}>
        <LogFileBrowser />
      </motion.div>

      <motion.div variants={itemVariants}>
        <LogViewer />
      </motion.div>
    </motion.div>
  );
}
