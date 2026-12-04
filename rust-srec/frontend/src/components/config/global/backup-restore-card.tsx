import { useRef, useState } from 'react';
import { SettingsCard } from '../settings-card';
import { formatBytes } from '@/lib/format';
import { Button } from '@/components/ui/button';
import {
  Download,
  Upload,
  Archive,
  Loader2,
  CheckCircle2,
  FileJson,
  Info,
  ArrowRight,
  FileUp,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Badge } from '@/components/ui/badge';
import { exportConfig, importConfig } from '@/server/functions';
import type { ImportResult } from '@/api/schemas/cloud-backup';
import {
  ImportModeRadioGroup,
  type ImportMode,
} from './import-mode-radio-group';
import {
  ImportResultSummary,
  RestoreSafetyOptions,
  invalidateAfterConfigImport,
} from '../backup/restore-shared';
import { motion, AnimatePresence } from 'motion/react';

export function BackupRestoreCard() {
  const { i18n } = useLingui();
  const [showImportDialog, setShowImportDialog] = useState(false);
  const [importResult, setImportResult] = useState<ImportResult | null>(null);
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [importMode, setImportMode] = useState<ImportMode>('merge');
  const [preserveOutputFolder, setPreserveOutputFolder] = useState(true);
  const [includeUsers, setIncludeUsers] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const queryClient = useQueryClient();

  const exportMutation = useMutation({
    mutationFn: async () => {
      const configData = await exportConfig();
      return configData;
    },
    onSuccess: (data) => {
      const blob = new Blob([JSON.stringify(data, null, 2)], {
        type: 'application/json',
      });

      const date = new Date().toISOString().slice(0, 10);
      const filename = `rust-srec-backup-${date}.json`;

      const url = window.URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      window.URL.revokeObjectURL(url);
      document.body.removeChild(a);

      toast.success(i18n._(msg`Configuration exported successfully`));
    },
    onError: (error: Error) => {
      toast.error(error.message || i18n._(msg`Failed to export configuration`));
    },
  });

  const importMutation = useMutation({
    mutationFn: async (vars: {
      fileContent: string;
      mode: ImportMode;
      includeUsers: boolean;
      preserveOutputFolder: boolean;
    }) => {
      const configData = JSON.parse(vars.fileContent);
      return await importConfig({
        data: {
          config: configData,
          mode: vars.mode,
          include_users: vars.includeUsers,
          preserve_output_folder: vars.preserveOutputFolder,
        },
      });
    },
    onSuccess: (result: ImportResult) => {
      setImportResult(result);
      invalidateAfterConfigImport(queryClient);
      toast.success(i18n._(msg`Configuration imported successfully`));
    },
    onError: (error: Error) => {
      toast.error(error.message || i18n._(msg`Failed to import configuration`));
      // Don't close dialog on error so user can try again
    },
  });

  const handleFileSelect = (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (file) {
      if (!file.name.endsWith('.json')) {
        toast.error(i18n._(msg`Please select a JSON file`));
        return;
      }
      setSelectedFile(file);
      setImportMode('merge'); // Reset to safe cross-device defaults
      setPreserveOutputFolder(true);
      setIncludeUsers(false);
      setShowImportDialog(true);
      setImportResult(null); // Reset result
    }
    // Reset file input
    if (fileInputRef.current) {
      fileInputRef.current.value = '';
    }
  };

  const handleImport = async () => {
    if (!selectedFile) return;
    const fileContent = await selectedFile.text();
    importMutation.mutate({
      fileContent,
      mode: importMode,
      includeUsers,
      preserveOutputFolder,
    });
  };

  const closeDialog = () => {
    setShowImportDialog(false);
    setTimeout(() => {
      setSelectedFile(null);
      setImportResult(null);
      importMutation.reset();
    }, 300); // Wait for dialog animation
  };

  return (
    <>
      <SettingsCard
        title={<Trans>Backup & Restore</Trans>}
        description={<Trans>Manage your application configuration.</Trans>}
        icon={Archive}
        iconColor="text-emerald-500"
        iconBgColor="bg-emerald-500/10"
      >
        <div className="space-y-6">
          <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
            {/* Export Section */}
            <div className="rounded-xl border bg-card p-4 space-y-4 hover:shadow-sm transition-all duration-300 group">
              <div className="flex items-center gap-3">
                <div className="h-10 w-10 rounded-full bg-emerald-500/10 flex items-center justify-center text-emerald-600 group-hover:scale-110 transition-transform">
                  <Download className="h-5 w-5" />
                </div>
                <div>
                  <h3 className="font-medium text-sm">
                    <Trans>Export Configuration</Trans>
                  </h3>
                  <p className="text-xs text-muted-foreground">
                    <Trans>Save settings to a JSON file</Trans>
                  </p>
                </div>
              </div>

              <Button
                variant="outline"
                onClick={() => exportMutation.mutate()}
                disabled={exportMutation.isPending}
                className="w-full gap-2 hover:bg-emerald-500/5 hover:text-emerald-600 hover:border-emerald-200 dark:hover:border-emerald-800 transition-colors"
              >
                {exportMutation.isPending ? (
                  <Loader2 className="h-4 w-4 animate-spin" />
                ) : (
                  <FileJson className="h-4 w-4" />
                )}
                <Trans>Download Backup</Trans>
              </Button>
            </div>

            {/* Import Section */}
            <div className="rounded-xl border bg-card p-4 space-y-4 hover:shadow-sm transition-all duration-300 group">
              <div className="flex items-center gap-3">
                <div className="h-10 w-10 rounded-full bg-blue-500/10 flex items-center justify-center text-blue-600 group-hover:scale-110 transition-transform">
                  <Upload className="h-5 w-5" />
                </div>
                <div>
                  <h3 className="font-medium text-sm">
                    <Trans>Import Configuration</Trans>
                  </h3>
                  <p className="text-xs text-muted-foreground">
                    <Trans>Restore from a backup file</Trans>
                  </p>
                </div>
              </div>

              <input
                ref={fileInputRef}
                type="file"
                accept=".json"
                onChange={handleFileSelect}
                className="hidden"
              />
              <Button
                variant="outline"
                onClick={() => fileInputRef.current?.click()}
                disabled={importMutation.isPending}
                className="w-full gap-2 hover:bg-blue-500/5 hover:text-blue-600 hover:border-blue-200 dark:hover:border-blue-800 transition-colors"
              >
                <FileUp className="h-4 w-4" />
                <Trans>Select File</Trans>
              </Button>
            </div>
          </div>

          <div className="rounded-lg bg-muted/40 p-4 text-xs text-muted-foreground flex gap-3 border border-dashed">
            <Info className="h-4 w-4 mt-0.5 shrink-0 text-primary" />
            <p className="leading-relaxed">
              <Trans>
                Exports include all global settings, platforms, templates,
                streamers, engines, and notification channels. Sensitive data
                like passwords might be redacted or encrypted depending on
                platform settings.
              </Trans>
            </p>
          </div>
        </div>
      </SettingsCard>

      <Dialog open={showImportDialog} onOpenChange={closeDialog}>
        <DialogContent className="sm:max-w-lg">
          <DialogHeader>
            <DialogTitle>
              {importResult ? (
                <div className="flex items-center gap-2 text-emerald-600 dark:text-emerald-500">
                  <CheckCircle2 className="h-5 w-5" />
                  <Trans>Import Successful</Trans>
                </div>
              ) : (
                <Trans>Import Configuration</Trans>
              )}
            </DialogTitle>
            <DialogDescription>
              {importResult ? (
                <Trans>
                  The configuration has been successfully processed. Here is a
                  summary of the changes:
                </Trans>
              ) : (
                <Trans>
                  Configure how you want to import data from the selected backup
                  file.
                </Trans>
              )}
            </DialogDescription>
          </DialogHeader>

          <AnimatePresence mode="wait">
            {importResult ? (
              <motion.div
                initial={{ opacity: 0, y: 10 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -10 }}
              >
                <ImportResultSummary result={importResult} />
              </motion.div>
            ) : (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="space-y-6 py-2"
              >
                {selectedFile && (
                  <div className="flex items-center gap-4 rounded-xl border bg-muted/30 p-4">
                    <div className="flex h-12 w-12 items-center justify-center rounded-lg bg-primary/10 text-primary shadow-sm border border-primary/20">
                      <FileJson className="h-6 w-6" />
                    </div>
                    <div className="flex-1 overflow-hidden">
                      <p className="text-sm font-semibold truncate">
                        {selectedFile.name}
                      </p>
                      <div className="flex items-center gap-2 mt-1">
                        <Badge
                          variant="outline"
                          className="text-[10px] h-5 bg-background"
                        >
                          JSON
                        </Badge>
                        <span className="text-xs text-muted-foreground">
                          {formatBytes(selectedFile.size)}
                        </span>
                      </div>
                    </div>
                  </div>
                )}

                <ImportModeRadioGroup
                  value={importMode}
                  onValueChange={setImportMode}
                />

                <RestoreSafetyOptions
                  preserveOutputFolder={preserveOutputFolder}
                  onPreserveOutputFolderChange={setPreserveOutputFolder}
                  includeUsers={includeUsers}
                  onIncludeUsersChange={setIncludeUsers}
                />
              </motion.div>
            )}
          </AnimatePresence>

          <DialogFooter className="gap-2 sm:gap-0 mt-2">
            {importResult ? (
              <Button
                onClick={closeDialog}
                className="w-full sm:w-auto min-w-[100px]"
              >
                <Trans>Close</Trans>
              </Button>
            ) : (
              <>
                <Button
                  variant="ghost"
                  onClick={closeDialog}
                  disabled={importMutation.isPending}
                >
                  <Trans>Cancel</Trans>
                </Button>
                <Button
                  onClick={handleImport}
                  disabled={importMutation.isPending}
                  variant={importMode === 'replace' ? 'destructive' : 'default'}
                  className="min-w-[140px]"
                >
                  {importMutation.isPending ? (
                    <>
                      <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                      <Trans>Importing...</Trans>
                    </>
                  ) : (
                    <>
                      <Trans>Confirm Import</Trans>
                      <ArrowRight className="ml-2 h-4 w-4" />
                    </>
                  )}
                </Button>
              </>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
