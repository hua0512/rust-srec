import { useId, useState, type FormEvent } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowRight,
  Check,
  CheckCircle2,
  Cloud,
  Copy,
  Download,
  KeyRound,
  Loader2,
  ShieldCheck,
} from 'lucide-react';

import {
  MAX_CLOUD_BACKUP_PASSPHRASE_BYTES,
  MIN_CLOUD_BACKUP_PASSPHRASE_CHARS,
  unicodeCharCount,
  utf8ByteLength,
  type CloudBackupItem,
  type ImportResult,
} from '@/api/schemas/cloud-backup';
import {
  ImportModeRadioGroup,
  type ImportMode,
} from '@/components/config/global/import-mode-radio-group';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Label } from '@/components/ui/label';
import { errorMessage } from '@/lib/api-error';
import { formatDate, NUMERIC_DATE_TIME } from '@/lib/datetime';
import { formatBytes } from '@/lib/format';
import { saveBlob } from '@/lib/save-file';
import { cn } from '@/lib/utils';
import {
  restoreCloudBackup,
  rotateCloudBackupPassphrase,
} from '@/server/functions/cloudBackups';
import { PassphraseInput } from './passphrase-input';
import {
  ImportResultSummary,
  RestoreSafetyOptions,
  invalidateAfterConfigImport,
} from './restore-shared';

export const MAX_RECOVERY_KEY_FILE_BYTES = 64 * 1024;

export function formatRecoveryKeyFile(
  recoveryKey: string,
  createdAt = new Date(),
): string {
  return [
    'rust-srec Cloud Backup Recovery Key',
    `Generated: ${createdAt.toISOString()}`,
    '',
    recoveryKey,
    '',
    'Store this file in a password manager or offline backup.',
    'If you forget your sync passphrase, this recovery key is the only way to decrypt your cloud backups.',
    '',
  ].join('\n');
}

/**
 * Extracts a `SRK1-...` recovery key from a downloaded `.txt` recovery file
 * or a plain-text file containing only the key (tolerant of spaces/case).
 */
export function extractRecoveryKeyFromText(text: string): string | null {
  for (const rawLine of text.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (/^SRK1(?:[\s-]+[0-9A-Fa-f]{4,})+$/i.test(trimmed)) {
      return trimmed;
    }
  }
  const inlineMatch = /\bSRK1(?:-[A-Za-z0-9]{2,}){2,}\b/i.exec(text);
  return inlineMatch ? inlineMatch[0] : null;
}

function saveRecoveryKeyFile(recoveryKey: string): Promise<string | null> {
  const now = new Date();
  const date = now.toISOString().slice(0, 10);
  const blob = new Blob([formatRecoveryKeyFile(recoveryKey, now)], {
    type: 'text/plain;charset=utf-8',
  });
  return saveBlob(blob, `rust-srec-recovery-key-${date}.txt`);
}

/** One-time modal presenting the generated `SRK1-...` recovery key after initial setup. */
export function RecoveryKeyDialog({
  recoveryKey,
  onClose,
}: {
  recoveryKey: string | null;
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const [acknowledged, setAcknowledged] = useState(false);
  const [copied, setCopied] = useState(false);
  // The key known to be on disk. A browser never confirms that.
  const [savedKey, setSavedKey] = useState<string | null>(null);
  const saved = recoveryKey !== null && savedKey === recoveryKey;
  const ackId = useId();

  const handleCopy = async () => {
    if (!recoveryKey) return;
    try {
      await navigator.clipboard.writeText(recoveryKey);
      setCopied(true);
      toast.success(i18n._(msg`Recovery key copied`));
    } catch {
      toast.error(i18n._(msg`Failed to copy recovery key`));
    }
  };

  const handleDownload = async () => {
    if (!recoveryKey) return;
    try {
      const path = await saveRecoveryKeyFile(recoveryKey);
      if (path) {
        setSavedKey(recoveryKey);
        toast.success(i18n._(msg`Saved to ${path}`));
      } else {
        toast.info(i18n._(msg`Download started`));
      }
    } catch {
      toast.error(i18n._(msg`Failed to download recovery key`));
    }
  };

  const handleClose = () => {
    if (!acknowledged) return;
    setAcknowledged(false);
    setCopied(false);
    onClose();
  };

  return (
    <Dialog
      open={Boolean(recoveryKey)}
      onOpenChange={(next) => {
        if (!next && acknowledged) handleClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        onInteractOutside={(event) => event.preventDefault()}
        onEscapeKeyDown={(event) => {
          if (!acknowledged) event.preventDefault();
        }}
        className="sm:max-w-lg"
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2.5">
            <span className="h-8 w-8 rounded-lg bg-emerald-500/10 border border-emerald-500/25 text-emerald-600 dark:text-emerald-400 flex items-center justify-center shrink-0">
              <ShieldCheck className="h-4 w-4" aria-hidden="true" />
            </span>
            <Trans>Save your one-time recovery key</Trans>
          </DialogTitle>
          <DialogDescription>
            <Trans>
              This recovery key is shown only once. You will not be able to view
              it again after closing this dialog.
            </Trans>
          </DialogDescription>
        </DialogHeader>

        <Alert className="border-amber-500/40 bg-amber-500/5 text-amber-800 dark:text-amber-200">
          <AlertTriangle className="h-4 w-4 text-amber-600 dark:text-amber-400" />
          <AlertDescription className="text-xs leading-relaxed text-amber-800/90 dark:text-amber-200/90">
            <Trans>
              Store it in a password manager or offline backup. If you forget
              your sync passphrase, this recovery key is the only way to decrypt
              your cloud backups.
            </Trans>
          </AlertDescription>
        </Alert>

        <div className="rounded-xl border border-dashed border-primary/40 bg-muted/40 p-3.5 space-y-3">
          <code
            data-testid="cloud-backup-recovery-key"
            className="block font-mono text-xs break-all select-all leading-relaxed"
          >
            {recoveryKey}
          </code>
          <div className="flex flex-wrap items-center gap-2 pt-2 border-t border-border/50">
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void handleCopy()}
              className="gap-1.5"
            >
              {copied ? (
                <>
                  <Check className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400" />
                  <Trans context="cloud-backup">Copied</Trans>
                </>
              ) : (
                <>
                  <Copy className="h-3.5 w-3.5" />
                  <Trans context="cloud-backup">Copy</Trans>
                </>
              )}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void handleDownload()}
              className="gap-1.5"
            >
              {saved ? (
                <>
                  <Check className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400" />
                  <Trans context="cloud-backup">Downloaded</Trans>
                </>
              ) : (
                <>
                  <Download className="h-3.5 w-3.5" />
                  <Trans context="cloud-backup">Download .txt</Trans>
                </>
              )}
            </Button>
          </div>
        </div>

        <div className="flex items-start gap-2.5 rounded-lg border border-border/60 bg-muted/20 p-3">
          <Checkbox
            id={ackId}
            checked={acknowledged}
            onCheckedChange={(checked) => setAcknowledged(checked === true)}
            className="mt-0.5"
          />
          <Label
            htmlFor={ackId}
            className="text-xs font-medium leading-relaxed cursor-pointer"
          >
            <Trans>
              I have saved this recovery key in a safe place and understand it
              will not be shown again.
            </Trans>
          </Label>
        </div>

        <DialogFooter>
          <Button type="button" disabled={!acknowledged} onClick={handleClose}>
            <Trans context="cloud-backup">Done</Trans>
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** Modal to rotate the sync passphrase wrapping the existing encryption key. */
export function RotatePassphraseDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { i18n } = useLingui();
  const [newPassphrase, setNewPassphrase] = useState('');
  const [confirmPassphrase, setConfirmPassphrase] = useState('');
  const newPassId = useId();
  const confirmPassId = useId();

  const charCount = unicodeCharCount(newPassphrase);
  const tooLarge =
    utf8ByteLength(newPassphrase) > MAX_CLOUD_BACKUP_PASSPHRASE_BYTES;
  const passValid =
    newPassphrase.trim().length > 0 &&
    charCount >= MIN_CLOUD_BACKUP_PASSPHRASE_CHARS &&
    !tooLarge;
  const matches =
    confirmPassphrase.length > 0 && newPassphrase === confirmPassphrase;

  const closeAndReset = () => {
    setNewPassphrase('');
    setConfirmPassphrase('');
    onOpenChange(false);
  };

  const rotateMutation = useMutation({
    mutationFn: (passphrase: string) =>
      rotateCloudBackupPassphrase({ data: { new_passphrase: passphrase } }),
    onSuccess: () => {
      toast.success(i18n._(msg`Sync passphrase updated`));
      closeAndReset();
    },
    onError: (error) => {
      toast.error(
        errorMessage(error, i18n._(msg`Failed to update sync passphrase`)),
      );
    },
  });

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!passValid || !matches || rotateMutation.isPending) return;
    rotateMutation.mutate(newPassphrase);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next && !rotateMutation.isPending) closeAndReset();
      }}
    >
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <KeyRound className="h-4 w-4 text-primary" aria-hidden="true" />
            <Trans>Change sync passphrase</Trans>
          </DialogTitle>
          <DialogDescription>
            <Trans>
              Updating your sync passphrase re-wraps your encryption key.
              Existing cloud backups remain decryptable and your recovery key
              does not change.
            </Trans>
          </DialogDescription>
        </DialogHeader>

        <form onSubmit={handleSubmit} className="space-y-4">
          <div className="space-y-1.5">
            <div className="flex items-center justify-between gap-2">
              <Label htmlFor={newPassId} className="text-xs font-semibold">
                <Trans>New sync passphrase</Trans>
              </Label>
              <Badge
                variant="outline"
                className={cn(
                  'text-[10px] font-mono',
                  passValid
                    ? 'border-emerald-500/40 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400'
                    : tooLarge
                      ? 'border-destructive/40 text-destructive'
                      : 'text-muted-foreground',
                )}
              >
                <Trans>
                  {charCount} / {MIN_CLOUD_BACKUP_PASSPHRASE_CHARS}+ chars
                </Trans>
              </Badge>
            </div>
            <PassphraseInput
              id={newPassId}
              value={newPassphrase}
              onChange={(e) => setNewPassphrase(e.target.value)}
              autoComplete="new-password"
              disabled={rotateMutation.isPending}
              placeholder={i18n._(msg`At least 12 characters`)}
            />
            {tooLarge && (
              <p className="text-xs text-destructive">
                <Trans>Passphrase exceeds the 1024-byte maximum length.</Trans>
              </p>
            )}
          </div>

          <div className="space-y-1.5">
            <div className="flex items-center justify-between gap-2">
              <Label htmlFor={confirmPassId} className="text-xs font-semibold">
                <Trans>Confirm new sync passphrase</Trans>
              </Label>
              {confirmPassphrase.length > 0 && !matches && (
                <span className="text-[11px] text-destructive">
                  <Trans>Does not match</Trans>
                </span>
              )}
            </div>
            <PassphraseInput
              id={confirmPassId}
              value={confirmPassphrase}
              onChange={(e) => setConfirmPassphrase(e.target.value)}
              autoComplete="new-password"
              disabled={rotateMutation.isPending}
              placeholder={i18n._(msg`Re-enter new passphrase`)}
            />
          </div>

          <DialogFooter className="gap-2 sm:gap-0">
            <Button
              type="button"
              variant="ghost"
              disabled={rotateMutation.isPending}
              onClick={closeAndReset}
            >
              <Trans>Cancel</Trans>
            </Button>
            <Button
              type="submit"
              disabled={!passValid || !matches || rotateMutation.isPending}
            >
              {rotateMutation.isPending ? (
                <>
                  <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                  <Trans>Updating…</Trans>
                </>
              ) : (
                <Trans>Update passphrase</Trans>
              )}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Modal to restore a chosen encrypted cloud backup with safe cross-device defaults. */
export function RestoreCloudBackupDialog({
  backup,
  onClose,
}: {
  backup: CloudBackupItem | null;
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const [importMode, setImportMode] = useState<ImportMode>('merge');
  const [preserveOutputFolder, setPreserveOutputFolder] = useState(true);
  const [includeUsers, setIncludeUsers] = useState(false);
  const [restoreResult, setRestoreResult] = useState<ImportResult | null>(null);

  const restoreMutation = useMutation({
    mutationFn: (vars: {
      id: string;
      mode: ImportMode;
      includeUsers: boolean;
      preserveOutputFolder: boolean;
    }) =>
      restoreCloudBackup({
        data: {
          id: vars.id,
          mode: vars.mode,
          include_users: vars.includeUsers,
          preserve_output_folder: vars.preserveOutputFolder,
        },
      }),
    onSuccess: (result) => {
      setRestoreResult(result);
      invalidateAfterConfigImport(queryClient);
      toast.success(i18n._(msg`Cloud backup restored successfully`));
    },
    onError: (error) => {
      toast.error(
        errorMessage(error, i18n._(msg`Failed to restore cloud backup`)),
      );
    },
  });

  const handleClose = () => {
    if (restoreMutation.isPending) return;
    setImportMode('merge');
    setPreserveOutputFolder(true);
    setIncludeUsers(false);
    setRestoreResult(null);
    restoreMutation.reset();
    onClose();
  };

  const handleConfirm = () => {
    if (!backup || restoreMutation.isPending) return;
    restoreMutation.mutate({
      id: backup.id,
      mode: importMode,
      includeUsers,
      preserveOutputFolder,
    });
  };

  return (
    <Dialog
      open={Boolean(backup)}
      onOpenChange={(next) => {
        if (!next) handleClose();
      }}
    >
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>
            {restoreResult ? (
              <div className="flex items-center gap-2 text-emerald-600 dark:text-emerald-500">
                <CheckCircle2 className="h-5 w-5" />
                <Trans>Restore Successful</Trans>
              </div>
            ) : (
              <Trans>Restore Cloud Backup</Trans>
            )}
          </DialogTitle>
          <DialogDescription>
            {restoreResult ? (
              <Trans>
                The cloud snapshot has been decrypted and applied. Here is a
                summary of the changes:
              </Trans>
            ) : (
              <Trans>
                Choose how to apply this encrypted cloud snapshot to the current
                server.
              </Trans>
            )}
          </DialogDescription>
        </DialogHeader>

        {restoreResult ? (
          <ImportResultSummary result={restoreResult} />
        ) : (
          <div className="space-y-5 py-1">
            {backup && (
              <div className="flex items-center gap-3.5 rounded-xl border border-border/60 bg-muted/30 p-3.5">
                <div className="flex h-10 w-10 items-center justify-center rounded-lg bg-primary/10 text-primary border border-primary/20 shrink-0">
                  <Cloud className="h-5 w-5" aria-hidden="true" />
                </div>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center flex-wrap gap-1.5">
                    <span className="text-sm font-semibold truncate">
                      {backup.install_label || (
                        <Trans context="cloud-backup">Unnamed device</Trans>
                      )}
                    </span>
                    <Badge
                      variant="outline"
                      className="font-mono text-[10px] h-5 bg-background"
                    >
                      v{backup.app_version}
                    </Badge>
                    <Badge
                      variant="outline"
                      className="font-mono text-[10px] h-5 bg-background"
                    >
                      {formatBytes(backup.size_bytes)}
                    </Badge>
                  </div>
                  <div className="text-xs text-muted-foreground mt-0.5 truncate">
                    {formatDate(
                      i18n.locale,
                      backup.created_at * 1000,
                      NUMERIC_DATE_TIME,
                    )}{' '}
                    · <span className="font-mono">{backup.id}</span>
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
          </div>
        )}

        <DialogFooter className="gap-2 sm:gap-0 mt-2">
          {restoreResult ? (
            <Button
              type="button"
              onClick={handleClose}
              className="w-full sm:w-auto min-w-[100px]"
            >
              <Trans>Close</Trans>
            </Button>
          ) : (
            <>
              <Button
                type="button"
                variant="ghost"
                onClick={handleClose}
                disabled={restoreMutation.isPending}
              >
                <Trans>Cancel</Trans>
              </Button>
              <Button
                type="button"
                onClick={handleConfirm}
                disabled={restoreMutation.isPending}
                variant={importMode === 'replace' ? 'destructive' : 'default'}
                className="min-w-[140px]"
              >
                {restoreMutation.isPending ? (
                  <>
                    <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                    <Trans>Restoring…</Trans>
                  </>
                ) : (
                  <>
                    <Trans>Confirm Restore</Trans>
                    <ArrowRight className="ml-2 h-4 w-4" />
                  </>
                )}
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
