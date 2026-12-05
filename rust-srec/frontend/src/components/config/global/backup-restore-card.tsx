import { useEffect, useRef, useState, type DragEvent } from 'react';
import { formatBytes } from '@/lib/format';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import {
  AlertTriangle,
  Archive,
  ArrowRight,
  CheckCircle2,
  Download,
  FileJson,
  FileUp,
  Loader2,
  Upload,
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
import { cn } from '@/lib/utils';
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
  triggerFileDownload,
} from '../backup/restore-shared';
import { motion, AnimatePresence } from 'motion/react';

export function BackupRestoreCard({ compact = false }: { compact?: boolean }) {
  const { i18n } = useLingui();
  const [showImportDialog, setShowImportDialog] = useState(false);
  const [importResult, setImportResult] = useState<ImportResult | null>(null);
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);
  const [importMode, setImportMode] = useState<ImportMode>('merge');
  const [preserveOutputFolder, setPreserveOutputFolder] = useState(true);
  const [includeUsers, setIncludeUsers] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const closeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const queryClient = useQueryClient();

  useEffect(
    () => () => {
      if (closeTimerRef.current !== null) {
        clearTimeout(closeTimerRef.current);
      }
    },
    [],
  );

  const exportMutation = useMutation({
    mutationFn: () => exportConfig(),
    onSuccess: (data) => {
      const blob = new Blob([JSON.stringify(data, null, 2)], {
        type: 'application/json',
      });
      const date = new Date().toISOString().slice(0, 10);
      triggerFileDownload(blob, `rust-srec-backup-${date}.json`);
      toast.success(i18n._(msg`Configuration exported successfully`));
    },
    onError: (error: Error) => {
      toast.error(error.message || i18n._(msg`Failed to export configuration`));
    },
  });

  const importMutation = useMutation({
    mutationFn: async (vars: {
      file: File;
      mode: ImportMode;
      includeUsers: boolean;
      preserveOutputFolder: boolean;
    }) => {
      const fileContent = await vars.file.text();
      let configData: unknown;
      try {
        configData = JSON.parse(fileContent);
      } catch {
        throw new Error(i18n._(msg`Selected file is not valid JSON`));
      }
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

  const acceptImportFile = (file: File | undefined) => {
    if (!file || importMutation.isPending) return;
    if (!file.name.toLowerCase().endsWith('.json')) {
      toast.error(i18n._(msg`Please select a JSON file`));
      return;
    }
    if (closeTimerRef.current !== null) {
      clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
    importMutation.reset();
    setSelectedFile(file);
    setImportMode('merge'); // Reset to safe cross-device defaults
    setPreserveOutputFolder(true);
    setIncludeUsers(false);
    setShowImportDialog(true);
    setImportResult(null);
  };

  const handleFileSelect = (event: React.ChangeEvent<HTMLInputElement>) => {
    acceptImportFile(event.target.files?.[0]);
    if (fileInputRef.current) {
      fileInputRef.current.value = '';
    }
  };

  const handleDragOver = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    if (!importMutation.isPending && !isDragOver) setIsDragOver(true);
  };

  const handleDragLeave = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
      setIsDragOver(false);
    }
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setIsDragOver(false);
    acceptImportFile(event.dataTransfer.files?.[0]);
  };

  const handleImport = () => {
    if (!selectedFile || importMutation.isPending) return;
    importMutation.mutate({
      file: selectedFile,
      mode: importMode,
      includeUsers,
      preserveOutputFolder,
    });
  };

  const closeDialog = () => {
    if (importMutation.isPending) return;
    setShowImportDialog(false);
    if (closeTimerRef.current !== null) {
      clearTimeout(closeTimerRef.current);
    }
    closeTimerRef.current = setTimeout(() => {
      closeTimerRef.current = null;
      setSelectedFile(null);
      setImportResult(null);
      importMutation.reset();
    }, 300); // Wait for dialog animation
  };

  return (
    <>
      <Card className="@container border-white/10 bg-background/30 backdrop-blur-xl shadow-xl overflow-hidden py-0 gap-0">
        {/* Unified Header Band */}
        <div className="px-5 py-4 sm:px-6 border-b border-border/50 flex flex-col @md:flex-row @md:items-center justify-between gap-3">
          <div className="flex items-start @sm:items-center gap-3.5 min-w-0">
            <div className="h-10 w-10 rounded-xl border border-border/70 bg-muted/50 text-foreground flex items-center justify-center shrink-0">
              <Archive className="h-5 w-5" aria-hidden="true" />
            </div>
            <div className="min-w-0 space-y-1">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-base sm:text-lg font-semibold tracking-tight leading-none">
                  <Trans>Local File Backup</Trans>
                </h2>
                <Badge
                  variant="secondary"
                  className="font-mono text-[10px] h-5"
                >
                  JSON
                </Badge>
              </div>
              <p className="text-xs text-muted-foreground leading-snug">
                <Trans>
                  Export a snapshot to your device or restore configuration from
                  a local JSON file.
                </Trans>
              </p>
            </div>
          </div>
        </div>

        {/* Scope summary tags when rendered standalone (OSS / no cloud backup) */}
        {!compact && (
          <div className="px-5 pt-4 sm:px-6 flex flex-wrap items-center gap-1.5">
            <span className="text-[11px] font-medium text-muted-foreground mr-1">
              <Trans>Includes:</Trans>
            </span>
            <Badge
              variant="outline"
              className="text-[11px] font-normal text-muted-foreground bg-muted/30"
            >
              <Trans>Global settings</Trans>
            </Badge>
            <Badge
              variant="outline"
              className="text-[11px] font-normal text-muted-foreground bg-muted/30"
            >
              <Trans>Platforms & templates</Trans>
            </Badge>
            <Badge
              variant="outline"
              className="text-[11px] font-normal text-muted-foreground bg-muted/30"
            >
              <Trans>Streamers</Trans>
            </Badge>
            <Badge
              variant="outline"
              className="text-[11px] font-normal text-muted-foreground bg-muted/30"
            >
              <Trans>Engines & proxies</Trans>
            </Badge>
            <Badge
              variant="outline"
              className="text-[11px] font-normal text-muted-foreground bg-muted/30"
            >
              <Trans>Workflows & notifications</Trans>
            </Badge>
          </div>
        )}

        {/* Compact 2-Pane Export & Dropzone Import */}
        <div className="p-4 sm:px-6 sm:py-5 grid grid-cols-1 @lg:grid-cols-2 gap-3">
          {/* Export Pane */}
          <div className="rounded-xl border border-border/60 bg-muted/20 px-4 py-3.5 flex items-center justify-between gap-3">
            <div className="flex items-center gap-3 min-w-0">
              <div className="h-9 w-9 rounded-lg bg-emerald-500/10 border border-emerald-500/20 text-emerald-600 dark:text-emerald-400 flex items-center justify-center shrink-0">
                <Download className="h-4 w-4" aria-hidden="true" />
              </div>
              <div className="min-w-0">
                <h3 className="text-sm font-semibold leading-tight">
                  <Trans>Export Configuration</Trans>
                </h3>
                <p className="text-xs text-muted-foreground mt-0.5 truncate">
                  <Trans>Save settings to a JSON file</Trans>
                </p>
              </div>
            </div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => exportMutation.mutate()}
              disabled={exportMutation.isPending}
              className="shrink-0 gap-1.5"
            >
              {exportMutation.isPending ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <FileJson className="h-3.5 w-3.5" aria-hidden="true" />
              )}
              <Trans>Export JSON</Trans>
            </Button>
          </div>

          {/* Import Dropzone Pane */}
          <div
            onDragOver={handleDragOver}
            onDragLeave={handleDragLeave}
            onDrop={handleDrop}
            className={cn(
              'rounded-xl border border-dashed px-4 py-3.5 flex items-center justify-between gap-3 transition-colors',
              isDragOver
                ? 'border-primary bg-primary/10 ring-2 ring-primary/20'
                : 'border-primary/35 bg-primary/[0.03] hover:border-primary/55',
            )}
          >
            <div className="flex items-center gap-3 min-w-0">
              <div className="h-9 w-9 rounded-lg bg-primary/10 border border-primary/20 text-primary flex items-center justify-center shrink-0">
                <Upload className="h-4 w-4" aria-hidden="true" />
              </div>
              <div className="min-w-0">
                <h3 className="text-sm font-semibold leading-tight">
                  <Trans>Import Configuration</Trans>
                </h3>
                <p className="text-xs text-muted-foreground mt-0.5 truncate">
                  {isDragOver ? (
                    <Trans>Drop JSON backup file to restore</Trans>
                  ) : (
                    <Trans>Drop a .json file here or browse</Trans>
                  )}
                </p>
              </div>
            </div>
            <input
              ref={fileInputRef}
              type="file"
              accept=".json,application/json"
              onChange={handleFileSelect}
              className="hidden"
            />
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => fileInputRef.current?.click()}
              disabled={importMutation.isPending}
              className="shrink-0 gap-1.5"
            >
              <FileUp className="h-3.5 w-3.5" aria-hidden="true" />
              <Trans>Select File</Trans>
            </Button>
          </div>
        </div>

        {/* Accurate Security Notice Footer */}
        <div className="px-5 py-2.5 sm:px-6 border-t border-amber-500/20 bg-amber-500/[0.06] text-xs text-amber-800 dark:text-amber-200 flex items-center gap-2 leading-relaxed">
          <AlertTriangle
            className="h-3.5 w-3.5 text-amber-600 dark:text-amber-400 shrink-0"
            aria-hidden="true"
          />
          <span>
            <Trans>
              Exported JSON files contain platform cookies and saved credentials
              in plain text — store them safely offline.
            </Trans>
          </span>
        </div>
      </Card>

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
