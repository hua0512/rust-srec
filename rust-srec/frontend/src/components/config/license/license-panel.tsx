import {
  useId,
  useRef,
  useState,
  type ChangeEvent,
  type FormEvent,
} from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  AlertCircle,
  BadgeCheck,
  Check,
  Clock,
  FileUp,
  Globe,
  KeyRound,
  Loader2,
  Lock,
  Trash2,
  WifiOff,
} from 'lucide-react';

import { systemHealthQueryOptions } from '@/api/dashboard';
import { queryKeys } from '@/api/query-keys';
import type {
  LicenseNetworkRoute,
  LicenseSource,
  LicenseState,
  LicenseStatus,
} from '@/api/schemas/license';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { QueryError } from '@/components/shared/query-error';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Label } from '@/components/ui/label';
import { Skeleton } from '@/components/ui/skeleton';
import { Textarea } from '@/components/ui/textarea';
import { errorMessage, isConflictError } from '@/lib/api-error';
import { formatDate, NUMERIC_DATE_TIME } from '@/lib/datetime';
import { cn } from '@/lib/utils';
import {
  deleteLicense,
  getLicenseStatus,
  updateLicense,
} from '@/server/functions/license';

const MAX_LICENSE_FILE_BYTES = 16 * 1024;

function formatUnixDate(
  seconds: number | null | undefined,
  locale: string,
): string | null {
  if (seconds == null) return null;
  return formatDate(locale, seconds * 1000);
}

function formatUnixDateTime(
  seconds: number | null | undefined,
  locale: string,
): string | null {
  if (seconds == null) return null;
  return formatDate(locale, seconds * 1000, NUMERIC_DATE_TIME);
}

function formatPlanName(plan: string): string {
  const trimmed = plan.trim();
  if (!trimmed) return trimmed;
  return trimmed[0].toUpperCase() + trimmed.slice(1);
}

function formatFeatureLabel(feature: string, i18n: I18n): string {
  switch (feature) {
    case 'config_sync':
      return i18n._(msg`Encrypted Cloud Backup`);
    case 'douyin_batch_detection':
      return i18n._(msg`Douyin Batch Detection`);
    case 'douyu_batch_detection':
      return i18n._(msg`Douyu Batch Detection`);
    case 'huya_batch_detection':
      return i18n._(msg`Huya Batch Detection`);
    case 'redbook_batch_detection':
      return i18n._(msg`Redbook Batch Detection`);
    case 'weibo_batch_detection':
      return i18n._(msg`Weibo Batch Detection`);
    default:
      return feature;
  }
}

function LicenseStatusBadge({ status }: { status: LicenseState }) {
  switch (status) {
    case 'active':
      return (
        <Badge
          variant="outline"
          className="border-emerald-500/40 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400 gap-1.5"
        >
          <span
            className="h-1.5 w-1.5 rounded-full bg-emerald-500"
            aria-hidden="true"
          />
          <Trans context="license-status">Active</Trans>
        </Badge>
      );
    case 'updates_expired':
      return (
        <Badge
          variant="outline"
          className="border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400 gap-1.5"
        >
          <span
            className="h-1.5 w-1.5 rounded-full bg-amber-500"
            aria-hidden="true"
          />
          <Trans context="license-status">Updates expired</Trans>
        </Badge>
      );
    case 'revoked':
      return (
        <Badge
          variant="outline"
          className="border-destructive/40 bg-destructive/10 text-destructive"
        >
          <Trans context="license-status">Revoked</Trans>
        </Badge>
      );
    case 'invalid':
      return (
        <Badge
          variant="outline"
          className="border-destructive/40 bg-destructive/10 text-destructive"
        >
          <Trans context="license-status">Invalid</Trans>
        </Badge>
      );
    case 'none':
      return (
        <Badge variant="outline" className="text-muted-foreground">
          <Trans context="license-status">No license</Trans>
        </Badge>
      );
  }
}

function LicenseSourceBadge({
  source,
}: {
  source: LicenseSource | null | undefined;
}) {
  if (source === 'env') {
    return (
      <Badge
        variant="outline"
        className="border-sky-500/35 bg-sky-500/10 text-sky-700 dark:text-sky-300 text-[11px] h-5"
      >
        <Trans context="license-source">Environment variable</Trans>
      </Badge>
    );
  }
  if (source === 'file') {
    return (
      <Badge
        variant="secondary"
        className="text-[11px] h-5 font-normal text-muted-foreground"
      >
        <Trans context="license-source">Saved on server</Trans>
      </Badge>
    );
  }
  return null;
}

function LicenseCardShell({ children }: { children: React.ReactNode }) {
  return (
    <Card className="@container overflow-hidden py-0 gap-0">{children}</Card>
  );
}

export function LicensePanel() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const tokenInputId = useId();
  const keyFileInputRef = useRef<HTMLInputElement>(null);

  const healthQuery = useQuery({
    ...systemHealthQueryOptions,
    staleTime: 5 * 60 * 1000,
    retry: false,
    refetchOnWindowFocus: false,
  });
  const hasLicenseManagement = Boolean(
    healthQuery.data?.capabilities.includes('license_management'),
  );

  const licenseQuery = useQuery({
    queryKey: queryKeys.license,
    queryFn: () => getLicenseStatus(),
    enabled: hasLicenseManagement,
  });

  const [token, setToken] = useState('');
  const [manageOpen, setManageOpen] = useState(false);
  const [removeDialogOpen, setRemoveDialogOpen] = useState(false);
  const [conflictMessage, setConflictMessage] = useState<string | null>(null);

  const syncAfterLicenseChange = (nextStatus: LicenseStatus) => {
    setConflictMessage(null);
    queryClient.setQueryData(queryKeys.license, nextStatus);
    void queryClient.invalidateQueries({
      queryKey: systemHealthQueryOptions.queryKey,
    });
  };

  const handleMutationError = (error: unknown, fallback: string) => {
    const detail = errorMessage(error, fallback);
    if (isConflictError(error)) {
      setConflictMessage(detail);
      toast.error(detail);
      void queryClient.invalidateQueries({ queryKey: queryKeys.license });
      void queryClient.invalidateQueries({
        queryKey: systemHealthQueryOptions.queryKey,
      });
      return;
    }
    toast.error(detail);
  };

  const tokenMutation = useMutation({
    mutationFn: (nextToken: string) =>
      updateLicense({ data: { token: nextToken } }),
    onSuccess: (nextStatus) => {
      setToken('');
      setManageOpen(false);
      syncAfterLicenseChange(nextStatus);
      toast.success(i18n._(msg`License updated`));
    },
    onError: (error) => {
      handleMutationError(error, i18n._(msg`Failed to update license`));
    },
  });

  const routeMutation = useMutation({
    mutationFn: (nextRoute: LicenseNetworkRoute) =>
      updateLicense({ data: { network_route: nextRoute } }),
    onSuccess: (nextStatus) => {
      syncAfterLicenseChange(nextStatus);
      toast.success(i18n._(msg`Network route updated`));
    },
    onError: (error) => {
      handleMutationError(error, i18n._(msg`Failed to update network route`));
    },
  });

  const deleteMutation = useMutation({
    mutationFn: () => deleteLicense(),
    onSuccess: (nextStatus) => {
      setToken('');
      setManageOpen(false);
      syncAfterLicenseChange(nextStatus);
      toast.success(i18n._(msg`License removed`));
    },
    onError: (error) => {
      handleMutationError(error, i18n._(msg`Failed to remove license`));
    },
  });

  if (healthQuery.isPending) {
    return (
      <LicenseCardShell>
        <div className="p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-3.5">
            <Skeleton className="h-11 w-11 rounded-xl" />
            <div className="space-y-2 flex-1">
              <Skeleton className="h-5 w-44" />
              <Skeleton className="h-3.5 w-72" />
            </div>
          </div>
          <Skeleton className="h-24 w-full rounded-xl" />
        </div>
      </LicenseCardShell>
    );
  }

  if (healthQuery.error && !healthQuery.data) {
    return (
      <LicenseCardShell>
        <div className="p-5 sm:p-6">
          <QueryError
            title={<Trans>Failed to load license status</Trans>}
            error={healthQuery.error}
            onRetry={() => void healthQuery.refetch()}
          />
        </div>
      </LicenseCardShell>
    );
  }

  if (!hasLicenseManagement) {
    return (
      <LicenseCardShell>
        <div className="px-5 py-5 sm:px-6 border-b border-border/50 flex items-center gap-3.5">
          <div className="h-11 w-11 rounded-xl border border-border bg-muted/60 text-muted-foreground flex items-center justify-center shrink-0">
            <BadgeCheck className="h-5 w-5" aria-hidden="true" />
          </div>
          <div className="space-y-1">
            <h2 className="text-lg font-semibold tracking-tight leading-none">
              <Trans>License</Trans>
            </h2>
            <p className="text-xs text-muted-foreground">
              <Trans>
                License management is not enabled on this server instance.
              </Trans>
            </p>
          </div>
        </div>
        <div className="px-5 py-4 sm:px-6">
          <p className="text-sm text-muted-foreground">
            <Trans>
              This server does not expose license management endpoints.
            </Trans>
          </p>
        </div>
      </LicenseCardShell>
    );
  }

  if (licenseQuery.error && !licenseQuery.data) {
    return (
      <LicenseCardShell>
        <div className="p-5 sm:p-6">
          <QueryError
            title={<Trans>Failed to load license status</Trans>}
            error={licenseQuery.error}
            onRetry={() => void licenseQuery.refetch()}
          />
        </div>
      </LicenseCardShell>
    );
  }

  if (licenseQuery.isLoading || !licenseQuery.data) {
    return (
      <LicenseCardShell>
        <div className="p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-3.5">
            <Skeleton className="h-11 w-11 rounded-xl" />
            <div className="space-y-2 flex-1">
              <Skeleton className="h-5 w-44" />
              <Skeleton className="h-3.5 w-72" />
            </div>
          </div>
          <Skeleton className="h-24 w-full rounded-xl" />
        </div>
      </LicenseCardShell>
    );
  }

  const license = licenseQuery.data;
  const isEnvManaged = license.source === 'env';
  const hasInstalledLicense = license.status !== 'none';
  const needsKeyAttention =
    license.status === 'none' ||
    license.status === 'invalid' ||
    license.status === 'revoked';
  const showKeyDrawer = !isEnvManaged && (needsKeyAttention || manageOpen);
  const isMutating =
    tokenMutation.isPending ||
    routeMutation.isPending ||
    deleteMutation.isPending;
  const selectedRoute: LicenseNetworkRoute = license.network_route ?? 'auto';
  const updatesUntil = formatUnixDate(license.updates_until, i18n.locale);
  const expiresAt = formatUnixDate(license.expires_at, i18n.locale);
  const refreshedAt = formatUnixDateTime(license.refreshed_at, i18n.locale);

  const handleTokenSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmed = token.trim();
    if (isEnvManaged || !trimmed || isMutating) return;
    tokenMutation.mutate(trimmed);
  };

  const handleKeyFileSelect = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (keyFileInputRef.current) {
      keyFileInputRef.current.value = '';
    }
    if (!file || isEnvManaged) return;
    if (file.size > MAX_LICENSE_FILE_BYTES) {
      toast.error(i18n._(msg`Selected file is too large for a license token`));
      return;
    }
    try {
      const content = (await file.text()).trim();
      if (!content) {
        toast.error(i18n._(msg`Selected license file is empty`));
        return;
      }
      setToken(content);
      if (conflictMessage) setConflictMessage(null);
      toast.success(i18n._(msg`License token loaded from file`));
    } catch {
      toast.error(i18n._(msg`Failed to read license file`));
    }
  };

  const handleRouteSelect = (nextRoute: LicenseNetworkRoute) => {
    if (nextRoute === 'asia' || nextRoute === selectedRoute || isMutating) {
      return;
    }
    if (conflictMessage) setConflictMessage(null);
    routeMutation.mutate(nextRoute);
  };

  const heroTintClass =
    license.status === 'revoked' || license.status === 'invalid'
      ? 'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,var(--destructive)_10%,transparent),transparent_62%)]'
      : license.status === 'updates_expired' || license.offline
        ? 'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,#f59e0b_11%,transparent),transparent_62%)]'
        : license.status === 'active'
          ? 'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,var(--primary)_11%,transparent),transparent_62%)]'
          : '';

  return (
    <>
      <LicenseCardShell>
        {/* Credential Hero Header */}
        <div
          className={cn(
            'relative px-5 py-5 sm:px-6 border-b border-border/50',
            heroTintClass,
          )}
        >
          <div className="flex flex-col @lg:flex-row @lg:items-center justify-between gap-4">
            <div className="flex items-start @sm:items-center gap-3.5 min-w-0">
              <div
                className={cn(
                  'h-11 w-11 rounded-xl border flex items-center justify-center shrink-0 shadow-xs',
                  license.status === 'revoked' || license.status === 'invalid'
                    ? 'bg-destructive/10 border-destructive/30 text-destructive'
                    : license.status === 'updates_expired' || license.offline
                      ? 'bg-amber-500/10 border-amber-500/30 text-amber-600 dark:text-amber-400'
                      : license.status === 'active'
                        ? 'bg-primary/15 border-primary/30 text-primary'
                        : 'bg-muted/60 border-border text-muted-foreground',
                )}
              >
                {license.offline ? (
                  <WifiOff className="h-5 w-5" aria-hidden="true" />
                ) : license.status === 'revoked' ||
                  license.status === 'invalid' ? (
                  <AlertCircle className="h-5 w-5" aria-hidden="true" />
                ) : license.status === 'updates_expired' ? (
                  <Clock className="h-5 w-5" aria-hidden="true" />
                ) : license.status === 'active' ? (
                  <BadgeCheck className="h-5 w-5" aria-hidden="true" />
                ) : (
                  <KeyRound className="h-5 w-5" aria-hidden="true" />
                )}
              </div>

              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-lg font-semibold tracking-tight leading-none">
                    <Trans>License</Trans>
                  </h2>

                  {license.plan && (
                    <Badge
                      variant="outline"
                      className="border-primary/35 bg-primary/10 text-primary font-semibold"
                    >
                      {formatPlanName(license.plan)}
                    </Badge>
                  )}

                  <LicenseStatusBadge status={license.status} />

                  {license.license_id && (
                    <code className="rounded-md bg-muted/70 px-1.5 py-0.5 text-[11px] font-mono text-foreground/80">
                      {license.license_id}
                    </code>
                  )}

                  <LicenseSourceBadge source={license.source} />
                </div>

                <p className="text-xs text-muted-foreground leading-snug">
                  {license.status === 'none' ? (
                    <Trans>
                      Paste a license token below to activate licensed server
                      features.
                    </Trans>
                  ) : license.status === 'revoked' ? (
                    <Trans>
                      This license has been revoked. Activate a replacement
                      license token to restore licensed features.
                    </Trans>
                  ) : license.status === 'invalid' ? (
                    <Trans>
                      The stored license token failed signature verification.
                      Paste a valid token to replace it.
                    </Trans>
                  ) : license.status === 'updates_expired' ? (
                    <Trans>
                      This build is newer than your update window. Renew your
                      plan or use an earlier build covered by your license.
                    </Trans>
                  ) : license.offline ? (
                    <Trans>
                      Verified locally in offline mode — automatic online
                      refresh is paused.
                    </Trans>
                  ) : refreshedAt ? (
                    <Trans>
                      Signature verified locally · Last refreshed {refreshedAt}
                    </Trans>
                  ) : (
                    <Trans>Signature verified locally</Trans>
                  )}
                </p>
              </div>
            </div>

            {hasInstalledLicense && !isEnvManaged && !needsKeyAttention && (
              <Button
                type="button"
                variant={manageOpen ? 'secondary' : 'outline'}
                aria-expanded={manageOpen}
                onClick={() => setManageOpen((prev) => !prev)}
                className="gap-1.5 shrink-0 self-start @lg:self-auto"
              >
                <KeyRound className="h-4 w-4" aria-hidden="true" />
                <Trans context="license">Manage key</Trans>
              </Button>
            )}
          </div>
        </div>

        {/* Contextual Alerts */}
        {(license.offline ||
          isEnvManaged ||
          (conflictMessage && !isEnvManaged)) && (
          <div className="px-5 py-4 sm:px-6 space-y-3 border-b border-border/50">
            {license.offline && (
              <Alert className="border-amber-500/40 bg-amber-500/5 text-amber-800 dark:text-amber-200">
                <WifiOff className="h-4 w-4 text-amber-600 dark:text-amber-400" />
                <AlertTitle>
                  <Trans>Offline mode</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs text-amber-800/90 dark:text-amber-200/90 leading-relaxed">
                  <Trans>
                    Offline license mode is active. Automatic license refresh
                    and cloud features are paused while local signed features
                    continue working normally.
                  </Trans>
                </AlertDescription>
              </Alert>
            )}

            {isEnvManaged && (
              <Alert className="border-sky-500/40 bg-sky-500/5 text-sky-800 dark:text-sky-200">
                <Lock className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                <AlertTitle>
                  <Trans>Managed by environment variable</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs text-sky-800/90 dark:text-sky-200/90 leading-relaxed">
                  <Trans>
                    This license is configured through a server environment
                    variable. License activation and removal are read-only here;
                    update the environment variable and restart the server to
                    make changes.
                  </Trans>
                </AlertDescription>
              </Alert>
            )}

            {conflictMessage && !isEnvManaged && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertTitle>
                  <Trans>License change rejected</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs leading-relaxed">
                  {conflictMessage}
                </AlertDescription>
              </Alert>
            )}
          </div>
        )}

        {/* Collapsible Key Activation / Replacement Drawer */}
        {showKeyDrawer && (
          <form
            onSubmit={handleTokenSubmit}
            className="px-5 py-4 sm:px-6 bg-muted/25 border-b border-border/50 space-y-3"
          >
            <div className="flex items-center justify-between gap-2">
              <Label htmlFor={tokenInputId} className="text-xs font-semibold">
                <Trans>License token</Trans>
              </Label>
              <input
                ref={keyFileInputRef}
                type="file"
                accept=".key,.txt,text/plain"
                onChange={(event) => void handleKeyFileSelect(event)}
                className="hidden"
              />
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={isMutating}
                onClick={() => keyFileInputRef.current?.click()}
                className="h-6 px-2 text-xs gap-1 text-muted-foreground hover:text-foreground"
              >
                <FileUp className="h-3 w-3" aria-hidden="true" />
                <Trans context="license">Load .key file</Trans>
              </Button>
            </div>

            <Textarea
              id={tokenInputId}
              aria-label={i18n._(msg`License token`)}
              value={token}
              onChange={(event) => {
                setToken(event.target.value);
                if (conflictMessage) setConflictMessage(null);
              }}
              rows={3}
              spellCheck={false}
              autoComplete="off"
              autoCapitalize="none"
              autoCorrect="off"
              placeholder={i18n._(msg`Paste your license token`)}
              className="font-mono text-xs bg-background/80 rounded-xl border-border/60 focus:bg-background transition-all resize-y"
            />

            <div className="flex flex-wrap items-center justify-between gap-3 pt-0.5">
              <Button
                type="submit"
                size="sm"
                disabled={token.trim().length === 0 || isMutating}
                className="gap-1.5"
              >
                {tokenMutation.isPending ? (
                  <>
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    <Trans>Saving…</Trans>
                  </>
                ) : hasInstalledLicense ? (
                  <Trans>Replace license</Trans>
                ) : (
                  <Trans>Activate license</Trans>
                )}
              </Button>

              {hasInstalledLicense && (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  className="gap-1.5 text-destructive hover:text-destructive border-destructive/30 hover:bg-destructive/10"
                  disabled={isMutating}
                  onClick={() => setRemoveDialogOpen(true)}
                >
                  <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                  <Trans>Remove license</Trans>
                </Button>
              )}
            </div>
          </form>
        )}

        {/* 3-Column Quiet Telemetry Strip (Installed License) */}
        {hasInstalledLicense && (
          <div className="grid grid-cols-1 @md:grid-cols-3 divide-y @md:divide-y-0 @md:divide-x divide-border/50 border-b border-border/50 bg-muted/15">
            <div className="px-5 py-3.5 space-y-1 min-w-0">
              <div className="text-xs text-muted-foreground">
                <Trans>Updates included until</Trans>
              </div>
              <div className="text-sm font-semibold tabular-nums">
                {updatesUntil ?? (
                  <span className="text-muted-foreground">—</span>
                )}
              </div>
              <div className="text-[11px] text-muted-foreground">
                {license.status === 'updates_expired' ? (
                  <Trans>Renewal required for newer builds</Trans>
                ) : (
                  <Trans>Builds released up to this date keep working</Trans>
                )}
              </div>
            </div>

            <div className="px-5 py-3.5 space-y-1 min-w-0">
              <div className="text-xs text-muted-foreground">
                <Trans>Cloud features active until</Trans>
              </div>
              <div className="text-sm font-semibold tabular-nums">
                {expiresAt ?? <span className="text-muted-foreground">—</span>}
              </div>
              <div className="text-[11px] text-muted-foreground">
                {license.status === 'updates_expired' ? (
                  <Trans>Lapsed · read-only backup recovery only</Trans>
                ) : (
                  <Trans>Includes 7-day grace window</Trans>
                )}
              </div>
            </div>

            <div className="px-5 py-3.5 space-y-1 min-w-0">
              <div className="text-xs text-muted-foreground">
                <Trans>Verification status</Trans>
              </div>
              <div className="text-sm font-semibold flex items-center gap-1.5">
                <span
                  className={cn(
                    'h-2 w-2 rounded-full shrink-0',
                    license.offline ? 'bg-amber-500' : 'bg-emerald-500',
                  )}
                  aria-hidden="true"
                />
                {license.offline ? (
                  <Trans context="license-verification">Offline mode</Trans>
                ) : (
                  <Trans context="license-verification">Online refresh</Trans>
                )}
              </div>
              <div className="text-[11px] text-muted-foreground truncate tabular-nums">
                {refreshedAt ? (
                  <Trans>Last: {refreshedAt}</Trans>
                ) : (
                  <Trans context="license-verification">
                    Not refreshed yet
                  </Trans>
                )}
              </div>
            </div>
          </div>
        )}

        {/* Unlocked Capabilities */}
        {license.features.length > 0 && (
          <div className="px-5 py-4 sm:px-6 border-b border-border/50 space-y-2.5">
            <div className="flex items-center gap-2 text-xs font-semibold text-muted-foreground">
              <Trans>Included features</Trans>
              <Badge variant="secondary" className="text-[10px] font-mono h-5">
                {license.features.length}
              </Badge>
            </div>
            <div className="flex flex-wrap gap-2">
              {license.features.map((feature) => (
                <span
                  key={feature}
                  title={feature}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-primary/25 bg-primary/[0.06] px-2.5 py-1 text-xs font-medium text-foreground"
                >
                  <Check
                    className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400 shrink-0"
                    aria-hidden="true"
                  />
                  {formatFeatureLabel(feature, i18n)}
                </span>
              ))}
            </div>
          </div>
        )}

        {/* Inline Network Route Segmented Control */}
        <div className="px-5 py-4 sm:px-6 flex flex-col @lg:flex-row @lg:items-center justify-between gap-3">
          <div className="flex items-start @sm:items-center gap-3 min-w-0">
            <div className="h-9 w-9 rounded-lg border border-border/70 bg-muted/50 text-muted-foreground flex items-center justify-center shrink-0">
              <Globe className="h-4 w-4" aria-hidden="true" />
            </div>
            <div className="min-w-0">
              <div className="text-sm font-semibold leading-tight">
                <Trans>Network route</Trans>
              </div>
              <p className="text-xs text-muted-foreground mt-0.5 leading-snug">
                <Trans>
                  Preferred route used by the server when verifying or
                  refreshing the license.
                </Trans>
              </p>
            </div>
          </div>

          <div
            role="group"
            aria-label={i18n._(msg`Network route`)}
            className="inline-flex flex-wrap items-center rounded-xl border border-border/60 bg-muted/40 p-1 gap-1 self-start @lg:self-auto shrink-0"
          >
            <button
              type="button"
              aria-pressed={selectedRoute === 'auto'}
              disabled={isMutating}
              onClick={() => handleRouteSelect('auto')}
              className={cn(
                'px-3 py-1.5 text-xs font-medium rounded-lg transition-all cursor-pointer',
                'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                selectedRoute === 'auto'
                  ? 'bg-background text-foreground shadow-xs font-semibold'
                  : 'text-muted-foreground hover:text-foreground',
              )}
            >
              <Trans context="license-network-route">Auto</Trans>
            </button>
            <button
              type="button"
              aria-pressed={selectedRoute === 'global'}
              disabled={isMutating}
              onClick={() => handleRouteSelect('global')}
              className={cn(
                'px-3 py-1.5 text-xs font-medium rounded-lg transition-all cursor-pointer',
                'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                selectedRoute === 'global'
                  ? 'bg-background text-foreground shadow-xs font-semibold'
                  : 'text-muted-foreground hover:text-foreground',
              )}
            >
              <Trans context="license-network-route">Global</Trans>
            </button>
            <button
              type="button"
              aria-pressed={selectedRoute === 'asia'}
              disabled
              title={i18n._(msg`Asia route is not available yet`)}
              className={cn(
                'px-3 py-1.5 text-xs font-medium rounded-lg inline-flex items-center gap-1.5 cursor-not-allowed',
                selectedRoute === 'asia'
                  ? 'bg-background/70 text-foreground/75 shadow-xs'
                  : 'text-muted-foreground/55',
              )}
            >
              <Trans context="license-network-route">Asia</Trans>
              <Badge
                variant="outline"
                className="text-[10px] h-4 px-1.5 font-normal border-border/70 text-muted-foreground/80"
              >
                <Trans context="license-network-route">Soon</Trans>
              </Badge>
            </button>
          </div>
        </div>

        {/* Calm Security Footer */}
        <div className="px-5 py-2.5 sm:px-6 border-t border-border/50 bg-muted/15 flex flex-wrap items-center gap-1.5 text-[11.5px] text-muted-foreground">
          <Lock
            className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400 shrink-0"
            aria-hidden="true"
          />
          <span>
            <Trans>
              Verified locally with signed offline tokens — covered builds keep
              working even if the verification service is unreachable.
            </Trans>
          </span>
        </div>
      </LicenseCardShell>

      <ConfirmDialog
        open={removeDialogOpen}
        onOpenChange={setRemoveDialogOpen}
        title={<Trans>Remove license?</Trans>}
        description={
          <Trans>
            Removing the license will immediately disable licensed features on
            this server until another license is activated.
          </Trans>
        }
        confirmLabel={<Trans>Remove</Trans>}
        onConfirm={() => deleteMutation.mutate()}
      />
    </>
  );
}
