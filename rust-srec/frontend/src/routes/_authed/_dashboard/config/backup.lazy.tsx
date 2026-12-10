import { createLazyFileRoute } from '@tanstack/react-router';
import { motion } from 'motion/react';
import {
  CloudBackupPanel,
  useIsCloudBackupVisible,
} from '@/components/config/backup/cloud-backup-panel';
import { BackupRestoreCard } from '@/components/config/global/backup-restore-card';
import { containerVariants, itemVariants } from '@/lib/animation';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/backup')({
  component: BackupPage,
});

function BackupPage() {
  const showCloudBackup = useIsCloudBackupVisible();

  return (
    <motion.div
      className="flex flex-col gap-6"
      variants={containerVariants}
      initial="hidden"
      animate="visible"
    >
      <motion.div className="empty:hidden" variants={itemVariants}>
        <CloudBackupPanel />
      </motion.div>
      <motion.div variants={itemVariants}>
        <BackupRestoreCard compact={showCloudBackup} />
      </motion.div>
    </motion.div>
  );
}
