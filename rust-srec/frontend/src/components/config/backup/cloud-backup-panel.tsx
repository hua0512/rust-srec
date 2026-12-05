import { useId, useMemo, useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  AlertCircle,
  Clock,
  Cloud,
  CloudUpload,
  KeyRound,
  Loader2,
  Lock,
  RefreshCw,
  RotateCcw,
  Settings2,
  ShieldCheck,
  Trash2,
  WifiOff,
} from 'lucide-react';

import { systemHealthQueryOptions } from '@/api/dashboard';
import { queryKeys } from '@/api/query-keys';
import {
  isValidCloudBackupInstallLabel,
  MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS,
  type CloudBackupItem,
  type SetupCloudBackupResponse,
} from '@/api/schemas/cloud-backup';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { QueryError } from '@/components/shared/query-error';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Progress } from '@/components/ui/progress';
import { Skeleton } from '@/components/ui/skeleton';
import { Switch } from '@/components/ui/switch';
import {
  type BackendApiError,
  errorBody,
  errorMessage,
  hasErrorCode,
} from '@/lib/api-error';
import {
  formatDate,
  formatRelativeTime,
  NUMERIC_DATE_TIME,
} from '@/lib/datetime';
import { formatBytes } from '@/lib/format';
import { cn } from '@/lib/utils';
import {
  createCloudBackup,
  deleteCloudBackup,
  getCloudBackupStatus,
  listCloudBackups,
  updateCloudBackupSettings,
} from '@/server/functions/cloudBackups';
import {
  RecoveryKeyDialog,
  RestoreCloudBackupDialog,
  RotatePassphraseDialog,
} from './cloud-backup-dialogs';
import { CloudBackupSetup } from './cloud-backup-setup';

function isFeatureNotEnabledError(error: unknown): boolean {
  if (!(error instanceof Error)) return false;
  const apiErr = error as Partial<BackendApiError>;
  return (
    apiErr.status === 403 &&
    hasErrorCode(errorBody(error), 'FEATURE_NOT_ENABLED')
  );
}

function shortBackupId(id: string): string {
  const firstSegment = id.split('-')[0];
  if (firstSegment && firstSegment.length >= 6 && firstSegment.length <= 12) {
    return firstSegment;
  }
  return id.length > 12 ? id.slice(0, 12).replace(/-+$/, '') : id;
}

/**
 * Capability-gated Encrypted Cloud Backup Vault console.
 *
 * Shown when `/api/health` advertises `config_sync`, or in read-only recovery mode when
 * `license.status === 'updates_expired'` and the backend confirms recovery access for the
 * 90-day retention window. Renders nothing and makes no API calls on servers without access.
 */
export function CloudBackupPanel() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const autoBackupSwitchId = useId();
  const deviceLabelInputId = useId();

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [labelDraft, setLabelDraft] = useState<string | null>(null);
  const [selectedDevice, setSelectedDevice] = useState<string | null>(null);
  const [pendingRecoveryKey, setPendingRecoveryKey] = useState<string | null>(
    null,
  );
  const [rotateDialogOpen, setRotateDialogOpen] = useState(false);
  const [restoreTarget, setRestoreTarget] = useState<CloudBackupItem | null>(
    null,
  );
  const [deleteTarget, setDeleteTarget] = useState<CloudBackupItem | null>(
    null,
  );

  const healthQuery = useQuery({
    ...systemHealthQueryOptions,
    staleTime: 5 * 60 * 1000,
    retry: false,
    refetchOnWindowFocus: false,
  });

  const capabilities = healthQuery.data?.capabilities ?? [];
  const hasConfigSync = capabilities.includes('config_sync');
  const canProbeRecovery =
    !hasConfigSync &&
    capabilities.includes('license_management') &&
    healthQuery.data?.license?.status === 'updates_expired';
  const shouldProbeStatus = hasConfigSync || canProbeRecovery;

  const statusQuery = useQuery({
    queryKey: queryKeys.cloudBackups.status(),
    queryFn: () => getCloudBackupStatus(),
    enabled: shouldProbeStatus,
    retry: false,
  });

  const status = statusQuery.data;
  const listQuery = useQuery({
    queryKey: queryKeys.cloudBackups.list(),
    queryFn: () => listCloudBackups(),
    enabled: Boolean(status && !status.offline),
    retry: false,
  });

  const settingsMutation = useMutation({
    mutationFn: (payload: {
      auto_backup_enabled?: boolean;
      install_label?: string;
    }) => updateCloudBackupSettings({ data: payload }),
    onSuccess: (nextStatus, variables) => {
      queryClient.setQueryData(queryKeys.cloudBackups.status(), nextStatus);
      if (variables.install_label !== undefined) {
        setLabelDraft(null);
        toast.success(i18n._(msg`Device label updated`));
      } else if (variables.auto_backup_enabled !== undefined) {
        toast.success(
          variables.auto_backup_enabled
            ? i18n._(msg`Daily automatic backups enabled`)
            : i18n._(msg`Daily automatic backups disabled`),
        );
      }
    },
    onError: (error) => {
      toast.error(
        errorMessage(
          error,
          i18n._(msg`Failed to update cloud backup settings`),
        ),
      );
    },
  });

  const backupNowMutation = useMutation({
    mutationFn: () => createCloudBackup({ data: {} }),
    onSuccess: () => {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.cloudBackups.all,
      });
      toast.success(i18n._(msg`Encrypted cloud backup uploaded`));
    },
    onError: (error) => {
      toast.error(
        errorMessage(
          error,
          i18n._(msg`Failed to upload encrypted cloud backup`),
        ),
      );
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => deleteCloudBackup({ data: { id } }),
    onSuccess: () => {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.cloudBackups.all,
      });
      toast.success(i18n._(msg`Cloud backup deleted`));
    },
    onError: (error) => {
      toast.error(
        errorMessage(error, i18n._(msg`Failed to delete cloud backup`)),
      );
    },
  });

  const backups = useMemo(
    () => listQuery.data?.backups ?? [],
    [listQuery.data?.backups],
  );

  const sortedBackups = useMemo(
    () => [...backups].sort((a, b) => b.created_at - a.created_at),
    [backups],
  );

  const newestBackupId = sortedBackups[0]?.id ?? null;

  const deviceCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const item of sortedBackups) {
      const key = item.install_label.trim();
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return counts;
  }, [sortedBackups]);

  const effectiveDevice =
    selectedDevice !== null && deviceCounts.has(selectedDevice)
      ? selectedDevice
      : null;

  const visibleBackups = useMemo(() => {
    if (effectiveDevice === null) return sortedBackups;
    return sortedBackups.filter(
      (item) => item.install_label.trim() === effectiveDevice,
    );
  }, [effectiveDevice, sortedBackups]);

  // Completely silent on servers without cloud backup capability (OSS or unlicensed).
  if (!shouldProbeStatus) {
    return null;
  }

  // Hide cleanly whenever the backend reports cloud backups are not enabled
  // (including an expired license without config_sync or a license removed while
  // the health query cache is still warm).
  if (isFeatureNotEnabledError(statusQuery.error)) {
    return null;
  }

  if (statusQuery.isLoading) {
    return (
      <Card className="border-white/10 bg-background/30 backdrop-blur-xl shadow-xl overflow-hidden">
        <div className="p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-3">
            <Skeleton className="h-11 w-11 rounded-xl" />
            <div className="space-y-2 flex-1">
              <Skeleton className="h-5 w-48" />
              <Skeleton className="h-3.5 w-72" />
            </div>
          </div>
          <Skeleton className="h-24 w-full rounded-xl" />
        </div>
      </Card>
    );
  }

  if (statusQuery.error || !status) {
    return (
      <Card className="border-white/10 bg-background/30 backdrop-blur-xl shadow-xl overflow-hidden p-5 sm:p-6">
        <QueryError
          title={<Trans>Failed to load cloud backup status</Trans>}
          error={statusQuery.error}
          onRetry={() => void statusQuery.refetch()}
        />
      </Card>
    );
  }

  const isReadOnly = !hasConfigSync || Boolean(listQuery.data?.read_only);
  const quota = listQuery.data?.quota;
  const retentionUntil = listQuery.data?.retention_until
    ? formatDate(i18n.locale, listQuery.data.retention_until * 1000)
    : null;
  const lastBackupRelative = status.last_backup_at
    ? formatRelativeTime(status.last_backup_at * 1000, i18n.locale)
    : null;
  const lastBackupExact = status.last_backup_at
    ? formatDate(i18n.locale, status.last_backup_at * 1000, NUMERIC_DATE_TIME)
    : null;

  const displayedLabel = labelDraft ?? status.install_label;
  const trimmedDraftLabel = displayedLabel.trim();
  const labelDirty =
    labelDraft !== null && trimmedDraftLabel !== status.install_label;
  const labelValid = isValidCloudBackupInstallLabel(displayedLabel);

  const isMutating =
    settingsMutation.isPending ||
    backupNowMutation.isPending ||
    deleteMutation.isPending;

  const handleLabelSave = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!labelDirty || !labelValid || isMutating || isReadOnly) return;
    settingsMutation.mutate({ install_label: trimmedDraftLabel });
  };

  const handleConfigured = (response: SetupCloudBackupResponse) => {
    if (response.recovery_key) {
      setPendingRecoveryKey(response.recovery_key);
    }
    queryClient.setQueryData(queryKeys.cloudBackups.status(), {
      ...status,
      configured: response.configured,
      auto_backup_enabled: response.auto_backup_enabled,
      install_label: response.install_label,
      last_backup_error: null,
    });
    void queryClient.invalidateQueries({
      queryKey: queryKeys.cloudBackups.all,
    });
    toast.success(
      response.recovery_key
        ? i18n._(msg`Cloud backup encryption key created`)
        : i18n._(msg`Cloud backups unlocked on this device`),
    );
  };

  const versionPercent =
    quota && quota.max_versions > 0 && quota.count > 0
      ? Math.max(
          2,
          Math.min(100, Math.round((quota.count / quota.max_versions) * 100)),
        )
      : 0;
  const bytesPercent =
    quota && quota.max_total_bytes > 0 && quota.total_bytes > 0
      ? Math.max(
          2,
          Math.min(
            100,
            Math.round((quota.total_bytes / quota.max_total_bytes) * 100),
          ),
        )
      : 0;

  return (
    <>
      <Card className="@container border-white/10 bg-background/30 backdrop-blur-xl shadow-xl overflow-hidden py-0 gap-0">
        {/* Vault Hero Header */}
        <div
          className={cn(
            'relative px-5 py-5 sm:px-6 border-b border-border/50',
            'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,var(--primary)_11%,transparent),transparent_62%)]',
          )}
        >
          <div className="flex flex-col @lg:flex-row @lg:items-center justify-between gap-4">
            <div className="flex items-start @sm:items-center gap-3.5 min-w-0">
              <div
                className={cn(
                  'h-11 w-11 rounded-xl border flex items-center justify-center shrink-0 shadow-xs',
                  status.offline || isReadOnly
                    ? 'bg-amber-500/10 border-amber-500/30 text-amber-600 dark:text-amber-400'
                    : status.configured
                      ? 'bg-primary/15 border-primary/30 text-primary'
                      : 'bg-muted/60 border-border text-muted-foreground',
                )}
              >
                {status.offline ? (
                  <WifiOff className="h-5 w-5" aria-hidden="true" />
                ) : status.configured ? (
                  <ShieldCheck className="h-5 w-5" aria-hidden="true" />
                ) : (
                  <Cloud className="h-5 w-5" aria-hidden="true" />
                )}
              </div>

              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-lg font-semibold tracking-tight leading-none">
                    <Trans>Encrypted Cloud Backup</Trans>
                  </h2>

                  {status.offline ? (
                    <Badge
                      variant="outline"
                      className="border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400"
                    >
                      <Trans context="cloud-backup">Offline</Trans>
                    </Badge>
                  ) : isReadOnly ? (
                    <Badge
                      variant="outline"
                      className="border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400"
                    >
                      <Trans context="cloud-backup">Read-only recovery</Trans>
                    </Badge>
                  ) : status.configured ? (
                    <Badge
                      variant="outline"
                      className="border-emerald-500/40 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400 gap-1.5"
                    >
                      <span
                        className="h-1.5 w-1.5 rounded-full bg-emerald-500"
                        aria-hidden="true"
                      />
                      <Trans context="cloud-backup">Protected</Trans>
                    </Badge>
                  ) : (
                    <Badge
                      variant="outline"
                      className="border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400"
                    >
                      <Trans context="cloud-backup">Setup required</Trans>
                    </Badge>
                  )}

                  {status.configured && status.install_label && (
                    <Badge
                      variant="secondary"
                      className="font-mono text-[11px] h-5 max-w-[180px] truncate"
                      title={status.install_label}
                    >
                      {status.install_label}
                    </Badge>
                  )}
                </div>

                <p className="text-xs text-muted-foreground leading-snug">
                  {status.configured && !status.offline ? (
                    <span className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
                      <span>
                        {lastBackupRelative ? (
                          <Trans>Last backup {lastBackupRelative}</Trans>
                        ) : (
                          <Trans>No snapshots uploaded yet</Trans>
                        )}
                      </span>
                      {!isReadOnly && (
                        <>
                          <span aria-hidden="true">·</span>
                          <span>
                            {status.auto_backup_enabled ? (
                              <Trans>Daily auto-backup on</Trans>
                            ) : (
                              <Trans>Manual backups only</Trans>
                            )}
                          </span>
                        </>
                      )}
                    </span>
                  ) : (
                    <Trans>
                      End-to-end encrypted configuration snapshots for safe
                      cross-device migration and disaster recovery.
                    </Trans>
                  )}
                </p>
              </div>
            </div>

            {status.configured && !status.offline && !isReadOnly && (
              <div className="flex flex-wrap items-center gap-2 shrink-0">
                <Button
                  type="button"
                  onClick={() => backupNowMutation.mutate()}
                  disabled={isMutating}
                  className="gap-2"
                >
                  {backupNowMutation.isPending ? (
                    <>
                      <Loader2 className="h-4 w-4 animate-spin" />
                      <Trans>Uploading…</Trans>
                    </>
                  ) : (
                    <>
                      <CloudUpload className="h-4 w-4" />
                      <Trans>Back up now</Trans>
                    </>
                  )}
                </Button>
                <Button
                  type="button"
                  variant={settingsOpen ? 'secondary' : 'outline'}
                  aria-expanded={settingsOpen}
                  onClick={() => setSettingsOpen((prev) => !prev)}
                  className="gap-1.5"
                >
                  <Settings2 className="h-4 w-4" aria-hidden="true" />
                  <Trans context="cloud-backup">Settings</Trans>
                </Button>
              </div>
            )}
          </div>
        </div>

        {/* Contextual Banners */}
        {(status.offline || isReadOnly || status.last_backup_error) && (
          <div className="px-5 py-4 sm:px-6 space-y-3 border-b border-border/50">
            {status.offline && (
              <Alert className="border-amber-500/40 bg-amber-500/5 text-amber-800 dark:text-amber-200">
                <WifiOff className="h-4 w-4 text-amber-600 dark:text-amber-400" />
                <AlertTitle>
                  <Trans>Cloud backups paused in offline mode</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs text-amber-800/90 dark:text-amber-200/90 leading-relaxed">
                  <Trans>
                    Offline license mode is active, so no remote cloud backup
                    requests will be sent. You can continue using local JSON
                    export and import below.
                  </Trans>
                </AlertDescription>
              </Alert>
            )}

            {isReadOnly && !status.offline && (
              <Alert className="border-amber-500/40 bg-amber-500/5 text-amber-800 dark:text-amber-200">
                <Clock className="h-4 w-4 text-amber-600 dark:text-amber-400" />
                <AlertTitle>
                  <Trans>Read-only recovery window</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs text-amber-800/90 dark:text-amber-200/90 leading-relaxed">
                  {retentionUntil ? (
                    <Trans>
                      Your subscription is no longer active. Existing cloud
                      backups remain available to unlock, restore, or delete
                      until {retentionUntil}, but creating new backups and
                      changing backup settings are disabled.
                    </Trans>
                  ) : (
                    <Trans>
                      Your subscription is no longer active. Existing cloud
                      backups remain available to unlock, restore, or delete
                      during the retention period, but creating new backups and
                      changing backup settings are disabled.
                    </Trans>
                  )}
                </AlertDescription>
              </Alert>
            )}

            {status.last_backup_error && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertTitle>
                  <Trans>Last scheduled backup failed</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs leading-relaxed">
                  {status.last_backup_error}
                </AlertDescription>
              </Alert>
            )}
          </div>
        )}

        {/* Collapsible Vault Settings Drawer */}
        {settingsOpen &&
          status.configured &&
          !status.offline &&
          !isReadOnly && (
            <div className="px-5 py-4 sm:px-6 bg-muted/25 border-b border-border/50 flex flex-col @xl:flex-row @xl:items-end justify-between gap-4">
              <form
                onSubmit={handleLabelSave}
                className="flex-1 max-w-md space-y-1.5"
              >
                <Label
                  htmlFor={deviceLabelInputId}
                  className="text-xs font-semibold text-muted-foreground"
                >
                  <Trans>Device label</Trans>
                </Label>
                <div className="flex items-center gap-2">
                  <Input
                    id={deviceLabelInputId}
                    value={displayedLabel}
                    onChange={(e) => setLabelDraft(e.target.value)}
                    disabled={isMutating}
                    maxLength={MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS}
                    placeholder={i18n._(msg`e.g. Home NAS or Production VPS`)}
                    className="h-9 text-sm bg-background/80"
                  />
                  <Button
                    type="submit"
                    size="sm"
                    variant="secondary"
                    disabled={!labelDirty || !labelValid || isMutating}
                  >
                    <Trans context="cloud-backup">Save</Trans>
                  </Button>
                </div>
                {!labelValid && (
                  <p className="text-xs text-destructive">
                    <Trans>
                      Device label must be at most 128 characters with no
                      control characters.
                    </Trans>
                  </p>
                )}
              </form>

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={isMutating}
                  onClick={() => setRotateDialogOpen(true)}
                  className="gap-1.5"
                >
                  <KeyRound className="h-3.5 w-3.5" aria-hidden="true" />
                  <Trans>Change sync passphrase</Trans>
                </Button>
              </div>
            </div>
          )}

        {/* 3-Column Quiet Telemetry Strip (Configured + Online) */}
        {status.configured && !status.offline && (
          <div className="grid grid-cols-1 @md:grid-cols-3 divide-y @md:divide-y-0 @md:divide-x divide-border/50 border-b border-border/50 bg-muted/15">
            <div className="px-5 py-3.5 space-y-1.5 min-w-0">
              <div className="flex items-center justify-between text-xs text-muted-foreground">
                <span>
                  <Trans>Versions</Trans>
                </span>
                {quota && (
                  <span>
                    <Trans>Limit {quota.max_versions}</Trans>
                  </span>
                )}
              </div>
              <div className="text-sm font-semibold tabular-nums">
                {quota ? (
                  <Trans>
                    {quota.count} of {quota.max_versions} snapshots
                  </Trans>
                ) : (
                  <span className="text-muted-foreground">—</span>
                )}
              </div>
              <Progress
                value={versionPercent}
                className="h-1.5"
                aria-label={i18n._(msg`Cloud backup version quota`)}
              />
            </div>

            <div className="px-5 py-3.5 space-y-1.5 min-w-0">
              <div className="flex items-center justify-between text-xs text-muted-foreground">
                <span>
                  <Trans>Cloud storage</Trans>
                </span>
                {quota && (
                  <span>
                    <Trans>Limit {formatBytes(quota.max_total_bytes)}</Trans>
                  </span>
                )}
              </div>
              <div className="text-sm font-semibold tabular-nums truncate">
                {quota ? (
                  <span>
                    {formatBytes(quota.total_bytes)}{' '}
                    <span className="text-xs font-normal text-muted-foreground">
                      ·{' '}
                      <Trans>
                        max {formatBytes(quota.max_backup_bytes)} each
                      </Trans>
                    </span>
                  </span>
                ) : (
                  <span className="text-muted-foreground">—</span>
                )}
              </div>
              <Progress
                value={bytesPercent}
                className="h-1.5"
                aria-label={i18n._(msg`Cloud backup storage quota`)}
              />
            </div>

            <div className="px-5 py-3.5 space-y-1.5 min-w-0">
              <div className="flex items-center justify-between gap-2 text-xs text-muted-foreground">
                <Label
                  htmlFor={autoBackupSwitchId}
                  className={cn(
                    'text-xs font-normal text-muted-foreground',
                    !isReadOnly && 'cursor-pointer',
                  )}
                >
                  <Trans>Daily automatic backups</Trans>
                </Label>
                <Switch
                  id={autoBackupSwitchId}
                  checked={status.auto_backup_enabled}
                  disabled={isReadOnly || isMutating}
                  onCheckedChange={(checked) =>
                    settingsMutation.mutate({ auto_backup_enabled: checked })
                  }
                />
              </div>
              <div className="text-sm font-semibold">
                {isReadOnly ? (
                  <Trans>Disabled (read-only)</Trans>
                ) : status.auto_backup_enabled ? (
                  <Trans>Every 24 hours</Trans>
                ) : (
                  <Trans>Manual only</Trans>
                )}
              </div>
              <div className="text-[11px] text-muted-foreground truncate">
                {lastBackupExact ? (
                  <Trans>Last: {lastBackupExact}</Trans>
                ) : (
                  <Trans context="cloud-backup">Never backed up</Trans>
                )}
              </div>
            </div>
          </div>
        )}

        {/* Guided 2-Path Setup / Unlock (Unconfigured + Online) */}
        {!status.configured && !status.offline && (
          <div className="border-b border-border/50">
            <CloudBackupSetup
              readOnly={isReadOnly}
              offline={status.offline}
              existingBackupCount={
                listQuery.data ? listQuery.data.backups.length : null
              }
              initialInstallLabel={status.install_label}
              onConfigured={handleConfigured}
            />
          </div>
        )}

        {/* Snapshot Timeline & Device Filter (Online) */}
        {!status.offline && (
          <div>
            <div className="px-5 py-3 sm:px-6 flex flex-wrap items-center justify-between gap-2 border-b border-border/50">
              {deviceCounts.size >= 2 ? (
                <div
                  role="group"
                  aria-label={i18n._(msg`Filter snapshots by device`)}
                  className="flex flex-wrap items-center gap-1"
                >
                  <button
                    type="button"
                    aria-pressed={effectiveDevice === null}
                    onClick={() => setSelectedDevice(null)}
                    className={cn(
                      'px-2.5 py-1 rounded-lg text-xs font-medium transition-colors cursor-pointer border',
                      effectiveDevice === null
                        ? 'bg-muted border-border text-foreground'
                        : 'border-transparent text-muted-foreground hover:text-foreground hover:bg-muted/50',
                    )}
                  >
                    <Trans>All devices · {sortedBackups.length}</Trans>
                  </button>
                  {Array.from(deviceCounts.entries()).map(([label, count]) => (
                    <button
                      key={label || '__unnamed__'}
                      type="button"
                      aria-pressed={effectiveDevice === label}
                      onClick={() => setSelectedDevice(label)}
                      className={cn(
                        'px-2.5 py-1 rounded-lg text-xs font-medium transition-colors cursor-pointer border',
                        effectiveDevice === label
                          ? 'bg-muted border-border text-foreground'
                          : 'border-transparent text-muted-foreground hover:text-foreground hover:bg-muted/50',
                      )}
                    >
                      {label ? (
                        <>
                          {label} · {count}
                        </>
                      ) : (
                        <Trans>Unnamed device · {count}</Trans>
                      )}
                    </button>
                  ))}
                </div>
              ) : (
                <div className="flex items-center gap-2 text-sm font-semibold">
                  <Trans>Cloud Snapshots</Trans>
                  <Badge variant="secondary" className="text-xs font-mono">
                    {sortedBackups.length}
                  </Badge>
                </div>
              )}

              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={listQuery.isFetching}
                onClick={() => void listQuery.refetch()}
                className="gap-1.5 text-muted-foreground hover:text-foreground"
              >
                <RefreshCw
                  className={cn(
                    'h-3.5 w-3.5',
                    listQuery.isFetching && 'animate-spin',
                  )}
                  aria-hidden="true"
                />
                <Trans context="cloud-backup">Refresh</Trans>
              </Button>
            </div>

            {listQuery.isLoading ? (
              <div className="p-5 sm:p-6 space-y-2.5">
                <Skeleton className="h-14 w-full rounded-lg" />
                <Skeleton className="h-14 w-full rounded-lg" />
              </div>
            ) : listQuery.error && !listQuery.data ? (
              <div className="p-5 sm:p-6">
                <QueryError
                  title={<Trans>Failed to load cloud backups</Trans>}
                  error={listQuery.error}
                  onRetry={() => void listQuery.refetch()}
                />
              </div>
            ) : visibleBackups.length === 0 ? (
              <div className="px-5 py-10 sm:px-6 text-center space-y-1.5">
                <Cloud
                  className="h-8 w-8 mx-auto text-muted-foreground/40"
                  aria-hidden="true"
                />
                <p className="text-sm font-medium text-muted-foreground">
                  <Trans>No cloud backups yet</Trans>
                </p>
                <p className="text-xs text-muted-foreground/80">
                  {status.configured && !isReadOnly ? (
                    <Trans>
                      Click Back up now above to upload your first encrypted
                      snapshot.
                    </Trans>
                  ) : (
                    <Trans>
                      Snapshots uploaded from any connected device will appear
                      here.
                    </Trans>
                  )}
                </p>
              </div>
            ) : (
              <ul className="divide-y divide-border/50">
                {visibleBackups.map((item, idx) => {
                  const isNewest = item.id === newestBackupId;
                  const isFirst = idx === 0;
                  const isLast = idx === visibleBackups.length - 1;
                  const createdExact = formatDate(
                    i18n.locale,
                    item.created_at * 1000,
                    NUMERIC_DATE_TIME,
                  );
                  const createdRel = formatRelativeTime(
                    item.created_at * 1000,
                    i18n.locale,
                  );

                  return (
                    <li
                      key={item.id}
                      className="relative flex flex-col @md:flex-row @md:items-center justify-between gap-3 py-3.5 pl-11 pr-5 sm:pr-6 hover:bg-muted/25 transition-colors"
                    >
                      {/* Vertical timeline rail */}
                      <span
                        aria-hidden="true"
                        className={cn(
                          'absolute left-[23px] w-px bg-border/80',
                          isFirst && isLast
                            ? 'hidden'
                            : isFirst
                              ? 'top-1/2 bottom-0'
                              : isLast
                                ? 'top-0 bottom-1/2'
                                : 'top-0 bottom-0',
                        )}
                      />
                      <span
                        aria-hidden="true"
                        className={cn(
                          'absolute left-[19px] top-1/2 -translate-y-1/2 h-[9px] w-[9px] rounded-full border-2 z-10',
                          isNewest
                            ? 'bg-primary border-primary ring-4 ring-primary/15'
                            : 'bg-background border-muted-foreground/60',
                        )}
                      />

                      <div className="min-w-0 space-y-0.5">
                        <div className="flex items-center flex-wrap gap-1.5">
                          <span className="text-sm font-semibold truncate">
                            {item.install_label || (
                              <Trans context="cloud-backup">
                                Unnamed device
                              </Trans>
                            )}
                          </span>
                          {isNewest && (
                            <Badge
                              variant="outline"
                              className="border-primary/40 bg-primary/10 text-primary text-[10px] h-5"
                            >
                              <Trans context="cloud-backup">Latest</Trans>
                            </Badge>
                          )}
                          <Badge
                            variant="secondary"
                            className="font-mono text-[10px] h-5"
                          >
                            v{item.app_version}
                          </Badge>
                        </div>

                        <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-muted-foreground">
                          <span>
                            {createdExact} ({createdRel})
                          </span>
                          <span aria-hidden="true">·</span>
                          <code
                            title={item.id}
                            className="font-mono text-[11px] rounded bg-muted/70 px-1.5 py-0.5 text-foreground/80"
                          >
                            {shortBackupId(item.id)}
                          </code>
                        </div>
                      </div>

                      <div className="flex items-center gap-2 shrink-0 self-end @md:self-auto">
                        <span className="font-mono text-xs text-muted-foreground tabular-nums mr-1">
                          {formatBytes(item.size_bytes)}
                        </span>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={!status.configured || isMutating}
                          title={
                            !status.configured
                              ? i18n._(
                                  msg`Unlock cloud backups first to restore this snapshot`,
                                )
                              : undefined
                          }
                          onClick={() => setRestoreTarget(item)}
                          className="gap-1.5 h-8"
                        >
                          <RotateCcw
                            className="h-3.5 w-3.5"
                            aria-hidden="true"
                          />
                          <Trans context="cloud-backup">Restore</Trans>
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          disabled={isMutating}
                          aria-label={i18n._(msg`Delete cloud backup`)}
                          onClick={() => setDeleteTarget(item)}
                          className="h-8 w-8 text-muted-foreground hover:text-destructive hover:bg-destructive/10"
                        >
                          <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                        </Button>
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        )}

        {/* Calm Security Footer */}
        <div className="px-5 py-2.5 sm:px-6 border-t border-border/50 bg-muted/15 flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-muted-foreground">
          <span className="inline-flex items-center gap-1.5">
            <Lock
              className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400 shrink-0"
              aria-hidden="true"
            />
            <Trans>
              End-to-end encrypted before upload — only ciphertext is stored
              remotely.
            </Trans>
          </span>
          {quota && (
            <span>
              <Trans>Retains up to {quota.max_versions} snapshots</Trans>
            </span>
          )}
        </div>
      </Card>

      <RecoveryKeyDialog
        recoveryKey={pendingRecoveryKey}
        onClose={() => setPendingRecoveryKey(null)}
      />

      <RotatePassphraseDialog
        open={rotateDialogOpen}
        onOpenChange={setRotateDialogOpen}
      />

      <RestoreCloudBackupDialog
        backup={restoreTarget}
        onClose={() => setRestoreTarget(null)}
      />

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        onOpenChange={(next) => {
          if (!next) setDeleteTarget(null);
        }}
        title={<Trans>Delete cloud backup?</Trans>}
        description={
          <Trans>
            This permanently deletes the selected encrypted snapshot from cloud
            storage. This action cannot be undone.
          </Trans>
        }
        confirmLabel={<Trans>Delete</Trans>}
        onConfirm={() => {
          if (deleteTarget) deleteMutation.mutate(deleteTarget.id);
        }}
      />
    </>
  );
}
