import {
  useId,
  useRef,
  useState,
  type ChangeEvent,
  type FormEvent,
} from 'react';
import { useMutation } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  AlertCircle,
  FileUp,
  KeyRound,
  Loader2,
  Lock,
  Plus,
  ShieldCheck,
  Unlock,
} from 'lucide-react';

import {
  isValidCloudBackupInstallLabel,
  MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS,
  MAX_CLOUD_BACKUP_PASSPHRASE_BYTES,
  MIN_CLOUD_BACKUP_PASSPHRASE_CHARS,
  unicodeCharCount,
  utf8ByteLength,
  type SetupCloudBackupRequest,
  type SetupCloudBackupResponse,
} from '@/api/schemas/cloud-backup';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Switch } from '@/components/ui/switch';
import {
  errorBody,
  errorMessage,
  hasErrorCode,
  isConflictError,
} from '@/lib/api-error';
import { cn } from '@/lib/utils';
import { setupCloudBackup } from '@/server/functions/cloudBackups';
import {
  extractRecoveryKeyFromText,
  MAX_RECOVERY_KEY_FILE_BYTES,
} from './cloud-backup-dialogs';
import { PassphraseInput } from './passphrase-input';

type SetupPath = 'create' | 'unlock';
type UnlockMethod = 'passphrase' | 'recovery_key';

const KEY_ALREADY_EXISTS_CODE = 'KEY_ALREADY_EXISTS';

function isValidNewPassphrase(value: string): boolean {
  return (
    value.trim().length > 0 &&
    unicodeCharCount(value) >= MIN_CLOUD_BACKUP_PASSPHRASE_CHARS &&
    utf8ByteLength(value) <= MAX_CLOUD_BACKUP_PASSPHRASE_BYTES
  );
}

export function CloudBackupSetup({
  readOnly,
  offline,
  existingBackupCount,
  initialInstallLabel,
  onConfigured,
}: {
  readOnly: boolean;
  offline: boolean;
  existingBackupCount: number | null;
  initialInstallLabel: string;
  onConfigured: (response: SetupCloudBackupResponse) => void;
}) {
  const { i18n } = useLingui();
  const [userPickedPath, setUserPickedPath] = useState<SetupPath | null>(null);
  const [unlockMethod, setUnlockMethod] = useState<UnlockMethod>('passphrase');

  // Create form state
  const [createPassphrase, setCreatePassphrase] = useState('');
  const [createConfirm, setCreateConfirm] = useState('');
  const [createAutoBackup, setCreateAutoBackup] = useState(true);
  const [createLabel, setCreateLabel] = useState(initialInstallLabel);
  const [keyConflict, setKeyConflict] = useState(false);
  const [overwriteDialogOpen, setOverwriteDialogOpen] = useState(false);

  // Unlock form state
  const [unlockPassphrase, setUnlockPassphrase] = useState('');
  const [recoveryKey, setRecoveryKey] = useState('');
  const [resetPassphrase, setResetPassphrase] = useState(false);
  const [recoveryNewPassphrase, setRecoveryNewPassphrase] = useState('');
  const [recoveryNewConfirm, setRecoveryNewConfirm] = useState('');
  const [unlockAutoBackup, setUnlockAutoBackup] = useState(true);
  const [unlockLabel, setUnlockLabel] = useState(initialInstallLabel);
  const recoveryFileInputRef = useRef<HTMLInputElement>(null);

  const createPassId = useId();
  const createConfirmId = useId();
  const createLabelId = useId();
  const createAutoId = useId();
  const unlockPassId = useId();
  const recoveryKeyId = useId();
  const resetPassCheckId = useId();
  const recoveryNewPassId = useId();
  const recoveryNewConfirmId = useId();
  const unlockLabelId = useId();
  const unlockAutoId = useId();

  // Default to unlocking when read-only or when existing backups were detected on the account,
  // unless the user already selected a path manually.
  const hasExistingBackups = (existingBackupCount ?? 0) > 0;
  const activePath: SetupPath = readOnly
    ? 'unlock'
    : (userPickedPath ?? (hasExistingBackups ? 'unlock' : 'create'));

  const setupMutation = useMutation({
    mutationFn: (payload: SetupCloudBackupRequest) =>
      setupCloudBackup({ data: payload }),
    onSuccess: (response) => {
      setKeyConflict(false);
      setCreatePassphrase('');
      setCreateConfirm('');
      setUnlockPassphrase('');
      setRecoveryKey('');
      setResetPassphrase(false);
      setRecoveryNewPassphrase('');
      setRecoveryNewConfirm('');
      onConfigured(response);
    },
    onError: (error, variables) => {
      const detail = errorMessage(
        error,
        i18n._(msg`Failed to configure encrypted cloud backups`),
      );
      if (
        variables.mode === 'create' &&
        !variables.force_overwrite &&
        isConflictError(error) &&
        hasErrorCode(errorBody(error), KEY_ALREADY_EXISTS_CODE)
      ) {
        setKeyConflict(true);
        return;
      }
      toast.error(detail);
    },
  });

  const charCount = unicodeCharCount(createPassphrase);
  const createPassTooLarge =
    utf8ByteLength(createPassphrase) > MAX_CLOUD_BACKUP_PASSPHRASE_BYTES;
  const createPassValid = isValidNewPassphrase(createPassphrase);
  const createMatches =
    createConfirm.length > 0 && createPassphrase === createConfirm;
  const createLabelValid = isValidCloudBackupInstallLabel(createLabel);
  const canSubmitCreate =
    !readOnly &&
    !offline &&
    !setupMutation.isPending &&
    createPassValid &&
    createMatches &&
    createLabelValid;

  const recoveryNewValid =
    !resetPassphrase || isValidNewPassphrase(recoveryNewPassphrase);
  const recoveryNewMatches =
    !resetPassphrase ||
    (recoveryNewConfirm.length > 0 &&
      recoveryNewPassphrase === recoveryNewConfirm);
  const unlockLabelValid =
    readOnly || isValidCloudBackupInstallLabel(unlockLabel);
  const canSubmitUnlock =
    !offline &&
    !setupMutation.isPending &&
    unlockLabelValid &&
    (unlockMethod === 'passphrase'
      ? unlockPassphrase.length > 0 &&
        utf8ByteLength(unlockPassphrase) <= MAX_CLOUD_BACKUP_PASSPHRASE_BYTES
      : recoveryKey.trim().length > 0 &&
        recoveryNewValid &&
        recoveryNewMatches);

  const submitCreate = (forceOverwrite: boolean) => {
    if (!canSubmitCreate) return;
    setKeyConflict(false);
    const trimmedLabel = createLabel.trim();
    const shouldSendLabel =
      trimmedLabel.length > 0 || initialInstallLabel.length > 0;
    setupMutation.mutate({
      mode: 'create',
      passphrase: createPassphrase,
      force_overwrite: forceOverwrite,
      auto_backup_enabled: createAutoBackup,
      ...(shouldSendLabel ? { install_label: trimmedLabel } : {}),
    });
  };

  const handleCreateSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    submitCreate(false);
  };

  const handleRecoveryFileSelect = async (
    event: ChangeEvent<HTMLInputElement>,
  ) => {
    const file = event.target.files?.[0];
    if (recoveryFileInputRef.current) {
      recoveryFileInputRef.current.value = '';
    }
    if (!file) return;
    if (file.size > MAX_RECOVERY_KEY_FILE_BYTES) {
      toast.error(i18n._(msg`Selected file is too large for a recovery key`));
      return;
    }
    try {
      const content = await file.text();
      const extracted = extractRecoveryKeyFromText(content);
      if (!extracted) {
        toast.error(i18n._(msg`No recovery key found in the selected file`));
        return;
      }
      setRecoveryKey(extracted);
      toast.success(i18n._(msg`Recovery key loaded from file`));
    } catch {
      toast.error(i18n._(msg`Failed to read recovery key file`));
    }
  };

  const handleUnlockSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!canSubmitUnlock) return;
    const trimmedLabel = unlockLabel.trim();
    const shouldSendLabel =
      trimmedLabel.length > 0 || initialInstallLabel.length > 0;
    const optionalSettings = readOnly
      ? {}
      : {
          auto_backup_enabled: unlockAutoBackup,
          ...(shouldSendLabel ? { install_label: trimmedLabel } : {}),
        };

    if (unlockMethod === 'passphrase') {
      setupMutation.mutate({
        mode: 'unlock_passphrase',
        passphrase: unlockPassphrase,
        ...optionalSettings,
      });
      return;
    }

    const includeNewPassphrase = !readOnly && resetPassphrase;
    setupMutation.mutate({
      mode: 'unlock_recovery_key',
      recovery_key: recoveryKey.trim(),
      ...(includeNewPassphrase
        ? { new_passphrase: recoveryNewPassphrase }
        : {}),
      ...optionalSettings,
    });
  };

  return (
    <div className="p-5 sm:p-6 space-y-5">
      {!readOnly && (
        <div className="grid grid-cols-1 @md:grid-cols-2 gap-3">
          <button
            type="button"
            aria-pressed={activePath === 'create'}
            onClick={() => {
              setUserPickedPath('create');
              setKeyConflict(false);
            }}
            className={cn(
              'text-left rounded-xl border p-4 transition-all flex flex-col gap-2 cursor-pointer',
              'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
              activePath === 'create'
                ? 'border-primary bg-primary/5 ring-2 ring-primary/15 shadow-xs'
                : 'border-border/60 bg-muted/20 hover:border-primary/40 hover:bg-muted/35',
            )}
          >
            <div className="flex items-center justify-between gap-2">
              <div className="h-9 w-9 rounded-lg border border-border/60 bg-background flex items-center justify-center text-primary">
                <Plus className="h-4 w-4" aria-hidden="true" />
              </div>
              {activePath === 'create' && (
                <Badge
                  variant="outline"
                  className="border-primary/40 bg-primary/10 text-primary text-[11px]"
                >
                  <Trans context="cloud-backup">Selected</Trans>
                </Badge>
              )}
            </div>
            <div className="font-semibold text-sm">
              <Trans>First device · Create encryption key</Trans>
            </div>
            <p className="text-xs text-muted-foreground leading-relaxed">
              <Trans>
                Choose a sync passphrase and generate a one-time recovery key to
                start end-to-end encrypted cloud backups.
              </Trans>
            </p>
          </button>

          <button
            type="button"
            aria-pressed={activePath === 'unlock'}
            onClick={() => {
              setUserPickedPath('unlock');
              setKeyConflict(false);
            }}
            className={cn(
              'text-left rounded-xl border p-4 transition-all flex flex-col gap-2 cursor-pointer',
              'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
              activePath === 'unlock'
                ? 'border-primary bg-primary/5 ring-2 ring-primary/15 shadow-xs'
                : 'border-border/60 bg-muted/20 hover:border-primary/40 hover:bg-muted/35',
            )}
          >
            <div className="flex items-center justify-between gap-2">
              <div className="h-9 w-9 rounded-lg border border-border/60 bg-background flex items-center justify-center text-primary">
                <Unlock className="h-4 w-4" aria-hidden="true" />
              </div>
              {hasExistingBackups ? (
                <Badge
                  variant="outline"
                  className="border-primary/40 bg-primary/10 text-primary text-[11px]"
                >
                  <Trans>{existingBackupCount} snapshots found</Trans>
                </Badge>
              ) : activePath === 'unlock' ? (
                <Badge
                  variant="outline"
                  className="border-primary/40 bg-primary/10 text-primary text-[11px]"
                >
                  <Trans context="cloud-backup">Selected</Trans>
                </Badge>
              ) : null}
            </div>
            <div className="font-semibold text-sm">
              <Trans>Connect to existing backups</Trans>
            </div>
            <p className="text-xs text-muted-foreground leading-relaxed">
              <Trans>
                Setting up another device or restoring? Unlock your existing
                cloud backups with your sync passphrase or recovery key.
              </Trans>
            </p>
          </button>
        </div>
      )}

      {activePath === 'create' ? (
        <form
          onSubmit={handleCreateSubmit}
          className="rounded-xl border border-border/60 bg-muted/20 p-4 sm:p-5 space-y-4"
        >
          <Alert className="border-emerald-500/30 bg-emerald-500/5">
            <ShieldCheck className="h-4 w-4 text-emerald-600 dark:text-emerald-400" />
            <AlertTitle className="text-sm">
              <Trans>Zero-knowledge end-to-end encryption</Trans>
            </AlertTitle>
            <AlertDescription className="text-xs leading-relaxed">
              <Trans>
                Your configuration is encrypted on this server before upload.
                Save the one-time recovery key shown next — if you lose both
                your sync passphrase and recovery key, cloud backups cannot be
                decrypted.
              </Trans>
            </AlertDescription>
          </Alert>

          <div className="grid grid-cols-1 @md:grid-cols-2 gap-4">
            <div className="space-y-1.5">
              <div className="flex items-center justify-between gap-2">
                <Label htmlFor={createPassId} className="text-xs font-semibold">
                  <Trans>Sync passphrase</Trans>
                </Label>
                <Badge
                  variant="outline"
                  className={cn(
                    'text-[10px] font-mono',
                    createPassValid
                      ? 'border-emerald-500/40 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400'
                      : createPassTooLarge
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
                id={createPassId}
                value={createPassphrase}
                onChange={(e) => {
                  setCreatePassphrase(e.target.value);
                  if (keyConflict) setKeyConflict(false);
                }}
                autoComplete="new-password"
                disabled={offline || setupMutation.isPending}
                placeholder={i18n._(msg`At least 12 characters`)}
              />
              {createPassTooLarge && (
                <p className="text-xs text-destructive">
                  <Trans>
                    Passphrase exceeds the 1024-byte maximum length.
                  </Trans>
                </p>
              )}
            </div>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between gap-2">
                <Label
                  htmlFor={createConfirmId}
                  className="text-xs font-semibold"
                >
                  <Trans>Confirm sync passphrase</Trans>
                </Label>
                {createConfirm.length > 0 && (
                  <span
                    className={cn(
                      'text-[11px] font-medium',
                      createMatches
                        ? 'text-emerald-600 dark:text-emerald-400'
                        : 'text-destructive',
                    )}
                  >
                    {createMatches ? (
                      <Trans>Matches</Trans>
                    ) : (
                      <Trans>Does not match</Trans>
                    )}
                  </span>
                )}
              </div>
              <PassphraseInput
                id={createConfirmId}
                value={createConfirm}
                onChange={(e) => setCreateConfirm(e.target.value)}
                autoComplete="new-password"
                disabled={offline || setupMutation.isPending}
                placeholder={i18n._(msg`Re-enter sync passphrase`)}
              />
            </div>
          </div>

          <div className="grid grid-cols-1 @md:grid-cols-2 gap-4 items-end">
            <div className="space-y-1.5">
              <Label htmlFor={createLabelId} className="text-xs font-semibold">
                <Trans>Device label (optional)</Trans>
              </Label>
              <Input
                id={createLabelId}
                value={createLabel}
                onChange={(e) => setCreateLabel(e.target.value)}
                disabled={offline || setupMutation.isPending}
                maxLength={MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS}
                placeholder={i18n._(msg`e.g. Home NAS or Production VPS`)}
              />
              {!createLabelValid && (
                <p className="text-xs text-destructive">
                  <Trans>
                    Device label must be at most 128 characters with no control
                    characters.
                  </Trans>
                </p>
              )}
            </div>

            <div className="flex items-center justify-between gap-3 rounded-lg border border-border/60 bg-background/60 px-3.5 py-2.5">
              <div className="space-y-0.5 min-w-0">
                <Label
                  htmlFor={createAutoId}
                  className="text-xs font-semibold cursor-pointer"
                >
                  <Trans>Daily automatic backups</Trans>
                </Label>
                <p className="text-[11px] text-muted-foreground">
                  <Trans>Upload one encrypted snapshot every 24 hours</Trans>
                </p>
              </div>
              <Switch
                id={createAutoId}
                checked={createAutoBackup}
                onCheckedChange={setCreateAutoBackup}
                disabled={offline || setupMutation.isPending}
              />
            </div>
          </div>

          {keyConflict && (
            <Alert variant="destructive">
              <AlertCircle className="h-4 w-4" />
              <AlertTitle>
                <Trans>An encryption key already exists for this account</Trans>
              </AlertTitle>
              <AlertDescription className="space-y-3">
                <p className="text-xs leading-relaxed">
                  <Trans>
                    This account already has a cloud backup key (likely set up
                    on another device). Unlock with your existing passphrase or
                    recovery key to keep access to previous snapshots, or
                    overwrite the key to start fresh.
                  </Trans>
                </p>
                <div className="flex flex-wrap gap-2">
                  <Button
                    type="button"
                    size="sm"
                    onClick={() => {
                      setKeyConflict(false);
                      setUserPickedPath('unlock');
                    }}
                  >
                    <Trans>Switch to unlock</Trans>
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    className="border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive"
                    disabled={!canSubmitCreate}
                    onClick={() => setOverwriteDialogOpen(true)}
                  >
                    <Trans>Overwrite existing key…</Trans>
                  </Button>
                </div>
              </AlertDescription>
            </Alert>
          )}

          <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
            <span className="text-xs text-muted-foreground flex items-center gap-1.5">
              <Lock className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <Trans>A one-time recovery key will be displayed next.</Trans>
            </span>
            <Button type="submit" disabled={!canSubmitCreate} className="gap-2">
              {setupMutation.isPending ? (
                <>
                  <Loader2 className="h-4 w-4 animate-spin" />
                  <Trans>Creating key…</Trans>
                </>
              ) : (
                <>
                  <KeyRound className="h-4 w-4" />
                  <Trans>Create encryption key</Trans>
                </>
              )}
            </Button>
          </div>
        </form>
      ) : (
        <form
          onSubmit={handleUnlockSubmit}
          className="rounded-xl border border-border/60 bg-muted/20 p-4 sm:p-5 space-y-4"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="text-sm font-semibold">
              <Trans>Unlock existing cloud backups</Trans>
            </div>
            <div
              role="group"
              aria-label={i18n._(msg`Unlock method`)}
              className="inline-flex rounded-lg border border-border/60 bg-background/60 p-0.5 gap-0.5"
            >
              <button
                type="button"
                aria-pressed={unlockMethod === 'passphrase'}
                onClick={() => setUnlockMethod('passphrase')}
                className={cn(
                  'px-2.5 py-1 text-xs font-medium rounded-md transition-colors cursor-pointer',
                  unlockMethod === 'passphrase'
                    ? 'bg-primary text-primary-foreground shadow-xs'
                    : 'text-muted-foreground hover:text-foreground',
                )}
              >
                <Trans>Sync passphrase</Trans>
              </button>
              <button
                type="button"
                aria-pressed={unlockMethod === 'recovery_key'}
                onClick={() => setUnlockMethod('recovery_key')}
                className={cn(
                  'px-2.5 py-1 text-xs font-medium rounded-md transition-colors cursor-pointer',
                  unlockMethod === 'recovery_key'
                    ? 'bg-primary text-primary-foreground shadow-xs'
                    : 'text-muted-foreground hover:text-foreground',
                )}
              >
                <Trans>Recovery key</Trans>
              </button>
            </div>
          </div>

          {unlockMethod === 'passphrase' ? (
            <div className="space-y-1.5">
              <Label htmlFor={unlockPassId} className="text-xs font-semibold">
                <Trans>Sync passphrase</Trans>
              </Label>
              <PassphraseInput
                id={unlockPassId}
                value={unlockPassphrase}
                onChange={(e) => setUnlockPassphrase(e.target.value)}
                autoComplete="current-password"
                disabled={offline || setupMutation.isPending}
                placeholder={i18n._(msg`Enter your existing sync passphrase`)}
              />
            </div>
          ) : (
            <div className="space-y-3">
              <div className="space-y-1.5">
                <div className="flex items-center justify-between gap-2">
                  <Label
                    htmlFor={recoveryKeyId}
                    className="text-xs font-semibold"
                  >
                    <Trans>Recovery key</Trans>
                  </Label>
                  <input
                    ref={recoveryFileInputRef}
                    type="file"
                    accept=".txt,text/plain"
                    onChange={(event) => void handleRecoveryFileSelect(event)}
                    className="hidden"
                  />
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={offline || setupMutation.isPending}
                    onClick={() => recoveryFileInputRef.current?.click()}
                    className="h-6 px-2 text-xs gap-1 text-muted-foreground hover:text-foreground"
                  >
                    <FileUp className="h-3 w-3" aria-hidden="true" />
                    <Trans context="cloud-backup">Load .txt</Trans>
                  </Button>
                </div>
                <Input
                  id={recoveryKeyId}
                  value={recoveryKey}
                  onChange={(e) => setRecoveryKey(e.target.value)}
                  disabled={offline || setupMutation.isPending}
                  spellCheck={false}
                  autoComplete="off"
                  autoCapitalize="none"
                  autoCorrect="off"
                  className="font-mono text-xs"
                  placeholder="SRK1-..."
                />
              </div>

              {!readOnly && (
                <div className="space-y-3 rounded-lg border border-border/60 bg-background/50 p-3.5">
                  <div className="flex items-start gap-2.5">
                    <Checkbox
                      id={resetPassCheckId}
                      checked={resetPassphrase}
                      onCheckedChange={(checked) => {
                        const enabled = checked === true;
                        setResetPassphrase(enabled);
                        if (!enabled) {
                          setRecoveryNewPassphrase('');
                          setRecoveryNewConfirm('');
                        }
                      }}
                      disabled={offline || setupMutation.isPending}
                      className="mt-0.5"
                    />
                    <div className="space-y-0.5">
                      <Label
                        htmlFor={resetPassCheckId}
                        className="text-xs font-semibold cursor-pointer"
                      >
                        <Trans>Also set a new sync passphrase</Trans>
                      </Label>
                      <p className="text-[11px] text-muted-foreground leading-relaxed">
                        <Trans>
                          Re-wrap your existing backup key with a new passphrase
                          without affecting previously uploaded snapshots.
                        </Trans>
                      </p>
                    </div>
                  </div>

                  {resetPassphrase && (
                    <div className="grid grid-cols-1 @md:grid-cols-2 gap-3 pt-1">
                      <div className="space-y-1.5">
                        <Label
                          htmlFor={recoveryNewPassId}
                          className="text-xs font-semibold"
                        >
                          <Trans>New sync passphrase</Trans>
                        </Label>
                        <PassphraseInput
                          id={recoveryNewPassId}
                          value={recoveryNewPassphrase}
                          onChange={(e) =>
                            setRecoveryNewPassphrase(e.target.value)
                          }
                          autoComplete="new-password"
                          disabled={offline || setupMutation.isPending}
                          placeholder={i18n._(msg`At least 12 characters`)}
                        />
                      </div>
                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <Label
                            htmlFor={recoveryNewConfirmId}
                            className="text-xs font-semibold"
                          >
                            <Trans>Confirm new sync passphrase</Trans>
                          </Label>
                          {recoveryNewConfirm.length > 0 &&
                            !recoveryNewMatches && (
                              <span className="text-[11px] text-destructive">
                                <Trans>Does not match</Trans>
                              </span>
                            )}
                        </div>
                        <PassphraseInput
                          id={recoveryNewConfirmId}
                          value={recoveryNewConfirm}
                          onChange={(e) =>
                            setRecoveryNewConfirm(e.target.value)
                          }
                          autoComplete="new-password"
                          disabled={offline || setupMutation.isPending}
                          placeholder={i18n._(msg`Re-enter new passphrase`)}
                        />
                      </div>
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          {!readOnly && (
            <div className="grid grid-cols-1 @md:grid-cols-2 gap-4 items-end">
              <div className="space-y-1.5">
                <Label
                  htmlFor={unlockLabelId}
                  className="text-xs font-semibold"
                >
                  <Trans>Device label (optional)</Trans>
                </Label>
                <Input
                  id={unlockLabelId}
                  value={unlockLabel}
                  onChange={(e) => setUnlockLabel(e.target.value)}
                  disabled={offline || setupMutation.isPending}
                  maxLength={MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS}
                  placeholder={i18n._(msg`e.g. Home NAS or Production VPS`)}
                />
                {!unlockLabelValid && (
                  <p className="text-xs text-destructive">
                    <Trans>
                      Device label must be at most 128 characters with no
                      control characters.
                    </Trans>
                  </p>
                )}
              </div>

              <div className="flex items-center justify-between gap-3 rounded-lg border border-border/60 bg-background/60 px-3.5 py-2.5">
                <div className="space-y-0.5 min-w-0">
                  <Label
                    htmlFor={unlockAutoId}
                    className="text-xs font-semibold cursor-pointer"
                  >
                    <Trans>Daily automatic backups</Trans>
                  </Label>
                  <p className="text-[11px] text-muted-foreground">
                    <Trans>Upload one encrypted snapshot every 24 hours</Trans>
                  </p>
                </div>
                <Switch
                  id={unlockAutoId}
                  checked={unlockAutoBackup}
                  onCheckedChange={setUnlockAutoBackup}
                  disabled={offline || setupMutation.isPending}
                />
              </div>
            </div>
          )}

          <div className="flex justify-end pt-1">
            <Button type="submit" disabled={!canSubmitUnlock} className="gap-2">
              {setupMutation.isPending ? (
                <>
                  <Loader2 className="h-4 w-4 animate-spin" />
                  <Trans>Unlocking…</Trans>
                </>
              ) : (
                <>
                  <Unlock className="h-4 w-4" />
                  <Trans>Unlock cloud backups</Trans>
                </>
              )}
            </Button>
          </div>
        </form>
      )}

      <ConfirmDialog
        open={overwriteDialogOpen}
        onOpenChange={setOverwriteDialogOpen}
        title={<Trans>Overwrite existing cloud encryption key?</Trans>}
        description={
          <Trans>
            This replaces the wrapped encryption key stored for your account.
            Existing cloud backups encrypted with the previous key will no
            longer be decryptable with the new key.
          </Trans>
        }
        confirmLabel={<Trans>Overwrite key</Trans>}
        onConfirm={() => submitCreate(true)}
      />
    </div>
  );
}
