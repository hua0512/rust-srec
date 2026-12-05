import { createLazyFileRoute } from '@tanstack/react-router';
import { motion } from 'motion/react';
import { CloudBackupPanel } from '@/components/config/backup/cloud-backup-panel';
import { BackupRestoreCard } from '@/components/config/global/backup-restore-card';
import { useHasBackendCapability } from '@/hooks/use-backend-capabilities';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/backup')({
  component: BackupPage,
});

function BackupPage() {
  const hasCloudBackup = useHasBackendCapability('config_sync');

  return (
    <div className="space-y-6">
      <motion.div
        className="grid gap-6"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        transition={{ duration: 0.3 }}
      >
        <motion.div
          className="empty:hidden"
          initial={{ opacity: 0, y: 20 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.3, delay: 0 }}
        >
          <CloudBackupPanel />
        </motion.div>
        <motion.div
          initial={{ opacity: 0, y: 20 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.3, delay: 0.05 }}
        >
          <BackupRestoreCard compact={hasCloudBackup} />
        </motion.div>
      </motion.div>
    </div>
  );
}
