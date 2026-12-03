import { useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  AlertCircle,
  BadgeCheck,
  KeyRound,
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
import { SettingsCard } from '@/components/config/settings-card';
import {
  CONFIG_DESCRIPTION,
  CONFIG_SELECT_CONTENT,
  CONFIG_SELECT_TRIGGER,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { QueryError } from '@/components/shared/query-error';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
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

function LicenseStatusBadge({ status }: { status: LicenseState }) {
  switch (status) {
    case 'active':
      return (
        <Badge
          variant="outline"
          className="border-emerald-500/40 text-emerald-600 dark:text-emerald-400"
        >
          <Trans context="license-status">Active</Trans>
        </Badge>
      );
    case 'updates_expired':
      return (
        <Badge
          variant="outline"
          className="border-amber-500/40 text-amber-600 dark:text-amber-400"
        >
          <Trans context="license-status">Updates expired</Trans>
        </Badge>
      );
    case 'revoked':
      return (
        <Badge
          variant="outline"
          className="border-destructive/40 text-destructive"
        >
          <Trans context="license-status">Revoked</Trans>
        </Badge>
      );
    case 'invalid':
      return (
        <Badge
          variant="outline"
          className="border-destructive/40 text-destructive"
        >
          <Trans context="license-status">Invalid</Trans>
        </Badge>
      );
    case 'none':
      return (
        <Badge variant="outline" className="opacity-70">
          <Trans context="license-status">No license</Trans>
        </Badge>
      );
  }
}

function LicenseSourceText({
  source,
}: {
  source: LicenseSource | null | undefined;
}) {
  switch (source) {
    case 'env':
      return <Trans context="license-source">Environment variable</Trans>;
    case 'file':
      return <Trans context="license-source">Saved on server</Trans>;
    default:
      return <Trans context="license-source">None</Trans>;
  }
}

export function LicensePanel() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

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
      syncAfterLicenseChange(nextStatus);
      toast.success(i18n._(msg`License removed`));
    },
    onError: (error) => {
      handleMutationError(error, i18n._(msg`Failed to remove license`));
    },
  });

  if (healthQuery.isPending) {
    return (
      <SettingsCard
        title={<Trans>License</Trans>}
        description={
          <Trans>
            View your license status, update eligibility, and verification
            settings.
          </Trans>
        }
        icon={BadgeCheck}
      >
        <div className="space-y-3 pt-2">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-20 w-full" />
        </div>
      </SettingsCard>
    );
  }

  if (healthQuery.error && !healthQuery.data) {
    return (
      <SettingsCard
        title={<Trans>License</Trans>}
        description={
          <Trans>
            View your license status, update eligibility, and verification
            settings.
          </Trans>
        }
        icon={BadgeCheck}
      >
        <QueryError
          title={<Trans>Failed to load license status</Trans>}
          error={healthQuery.error}
          onRetry={() => void healthQuery.refetch()}
          className="mt-2"
        />
      </SettingsCard>
    );
  }

  if (!hasLicenseManagement) {
    return (
      <SettingsCard
        title={<Trans>License</Trans>}
        description={
          <Trans>
            License management is not enabled on this server instance.
          </Trans>
        }
        icon={BadgeCheck}
      >
        <p className="text-sm text-muted-foreground">
          <Trans>
            This server does not expose license management endpoints.
          </Trans>
        </p>
      </SettingsCard>
    );
  }

  if (licenseQuery.error && !licenseQuery.data) {
    return (
      <SettingsCard
        title={<Trans>License</Trans>}
        description={
          <Trans>
            View your license status, update eligibility, and verification
            settings.
          </Trans>
        }
        icon={BadgeCheck}
      >
        <QueryError
          title={<Trans>Failed to load license status</Trans>}
          error={licenseQuery.error}
          onRetry={() => void licenseQuery.refetch()}
          className="mt-2"
        />
      </SettingsCard>
    );
  }

  if (licenseQuery.isLoading || !licenseQuery.data) {
    return (
      <SettingsCard
        title={<Trans>License</Trans>}
        description={
          <Trans>
            View your license status, update eligibility, and verification
            settings.
          </Trans>
        }
        icon={BadgeCheck}
      >
        <div className="space-y-3 pt-2">
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      </SettingsCard>
    );
  }

  const license = licenseQuery.data;
  const isEnvManaged = license.source === 'env';
  const hasInstalledLicense = license.status !== 'none';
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

  const handleRouteChange = (value: string) => {
    const nextRoute = value as LicenseNetworkRoute;
    if (nextRoute === selectedRoute || isMutating) return;
    if (conflictMessage) setConflictMessage(null);
    routeMutation.mutate(nextRoute);
  };

  return (
    <div className="flex flex-col gap-6">
      <SettingsCard
        title={<Trans>License</Trans>}
        description={
          <Trans>
            View your license status, update eligibility, and verification
            settings.
          </Trans>
        }
        icon={BadgeCheck}
        action={
          <div className="flex flex-wrap items-center gap-2">
            {license.plan && (
              <Badge variant="secondary" className="font-medium">
                {license.plan}
              </Badge>
            )}
            <LicenseStatusBadge status={license.status} />
          </div>
        }
      >
        <div className="space-y-4">
          {license.offline && (
            <Alert className="border-amber-500/40 bg-amber-500/5 text-amber-700 dark:text-amber-300">
              <WifiOff className="h-4 w-4" />
              <AlertTitle>
                <Trans>Offline mode</Trans>
              </AlertTitle>
              <AlertDescription className="text-amber-700/90 dark:text-amber-300/90">
                <Trans>
                  Using cached license verification because the verification
                  service could not be reached.
                </Trans>
              </AlertDescription>
            </Alert>
          )}

          {isEnvManaged && (
            <Alert className="border-sky-500/40 bg-sky-500/5 text-sky-700 dark:text-sky-300">
              <Lock className="h-4 w-4" />
              <AlertTitle>
                <Trans>Managed by environment variable</Trans>
              </AlertTitle>
              <AlertDescription className="text-sky-700/90 dark:text-sky-300/90">
                <Trans>
                  This license is configured through a server environment
                  variable. License activation and removal are read-only here;
                  update the environment variable and restart the server to make
                  changes.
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
              <AlertDescription>{conflictMessage}</AlertDescription>
            </Alert>
          )}

          <div className="grid grid-cols-1 @md:grid-cols-2 gap-3">
            <div className="rounded-xl border border-border/50 bg-muted/20 p-3.5 space-y-1 min-w-0">
              <div className="text-xs font-medium text-muted-foreground">
                <Trans>License ID</Trans>
              </div>
              <div className="text-sm font-medium truncate">
                {license.license_id ? (
                  <code className="rounded bg-muted px-1.5 py-0.5 text-xs font-mono">
                    {license.license_id}
                  </code>
                ) : (
                  <span className="text-muted-foreground">—</span>
                )}
              </div>
            </div>

            <div className="rounded-xl border border-border/50 bg-muted/20 p-3.5 space-y-1 min-w-0">
              <div className="text-xs font-medium text-muted-foreground">
                <Trans>Source</Trans>
              </div>
              <div className="text-sm font-medium">
                <LicenseSourceText source={license.source} />
              </div>
            </div>

            <div className="rounded-xl border border-border/50 bg-muted/20 p-3.5 space-y-1 min-w-0">
              <div className="text-xs font-medium text-muted-foreground">
                <Trans>Updates included until</Trans>
              </div>
              <div className="text-sm font-medium">
                {updatesUntil ?? (
                  <span className="text-muted-foreground">—</span>
                )}
              </div>
            </div>

            <div className="rounded-xl border border-border/50 bg-muted/20 p-3.5 space-y-1 min-w-0">
              <div className="text-xs font-medium text-muted-foreground">
                <Trans>Cloud features active until</Trans>
              </div>
              <div className="text-sm font-medium">
                {expiresAt ?? <span className="text-muted-foreground">—</span>}
              </div>
            </div>

            {refreshedAt && (
              <div className="rounded-xl border border-border/50 bg-muted/20 p-3.5 space-y-1 min-w-0 @md:col-span-2">
                <div className="text-xs font-medium text-muted-foreground">
                  <Trans>Last verified</Trans>
                </div>
                <div className="text-sm font-medium">{refreshedAt}</div>
              </div>
            )}
          </div>

          {license.features.length > 0 && (
            <div className="space-y-2 pt-1">
              <div className="text-xs font-medium text-muted-foreground">
                <Trans>Included features</Trans>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {license.features.map((feature) => (
                  <Badge
                    key={feature}
                    variant="secondary"
                    className="font-mono text-xs"
                  >
                    {feature}
                  </Badge>
                ))}
              </div>
            </div>
          )}
        </div>
      </SettingsCard>

      <SettingsCard
        title={<Trans>License key & verification</Trans>}
        description={
          <Trans>
            Activate or replace your license token and select the verification
            network route.
          </Trans>
        }
        icon={KeyRound}
      >
        <div className="space-y-6">
          <form onSubmit={handleTokenSubmit} className="space-y-3">
            <ConfigFieldLabel plain>
              <Trans>License token</Trans>
            </ConfigFieldLabel>
            <Textarea
              id="license-token"
              aria-label={i18n._(msg`License token`)}
              value={token}
              onChange={(event) => {
                setToken(event.target.value);
                if (conflictMessage) setConflictMessage(null);
              }}
              readOnly={isEnvManaged}
              aria-readonly={isEnvManaged}
              rows={3}
              spellCheck={false}
              autoComplete="off"
              autoCapitalize="none"
              autoCorrect="off"
              placeholder={
                isEnvManaged
                  ? i18n._(msg`Managed by server environment variable`)
                  : i18n._(msg`Paste your license token`)
              }
              className={cn(
                'font-mono text-xs bg-background/50 rounded-xl border-border/50 focus:bg-background transition-all shadow-sm resize-y',
                isEnvManaged && 'opacity-60 cursor-not-allowed',
              )}
            />
            <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
              <Button
                type="submit"
                disabled={
                  isEnvManaged || token.trim().length === 0 || isMutating
                }
              >
                {tokenMutation.isPending ? (
                  <Trans>Saving…</Trans>
                ) : hasInstalledLicense ? (
                  <Trans>Replace license</Trans>
                ) : (
                  <Trans>Activate license</Trans>
                )}
              </Button>

              {hasInstalledLicense && (
                <Button
                  type="button"
                  variant="outline"
                  className="gap-2 text-destructive hover:text-destructive border-destructive/30 hover:bg-destructive/10"
                  disabled={isEnvManaged || isMutating}
                  onClick={() => setRemoveDialogOpen(true)}
                >
                  <Trash2 className="h-4 w-4" />
                  <Trans>Remove license</Trans>
                </Button>
              )}
            </div>
          </form>

          <Separator className="opacity-50" />

          <div className="space-y-2 max-w-sm">
            <ConfigFieldLabel plain>
              <Trans>Network route</Trans>
            </ConfigFieldLabel>
            <Select
              value={selectedRoute}
              onValueChange={handleRouteChange}
              disabled={isMutating}
            >
              <SelectTrigger
                aria-label={i18n._(msg`Network route`)}
                className={CONFIG_SELECT_TRIGGER}
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent className={CONFIG_SELECT_CONTENT}>
                <SelectItem value="auto">
                  <Trans context="license-network-route">Auto</Trans>
                </SelectItem>
                <SelectItem value="global">
                  <Trans context="license-network-route">Global</Trans>
                </SelectItem>
                <SelectItem value="asia">
                  <Trans context="license-network-route">Asia</Trans>
                </SelectItem>
              </SelectContent>
            </Select>
            <p className={CONFIG_DESCRIPTION}>
              <Trans>
                Preferred route used by the server when verifying or refreshing
                the license.
              </Trans>
            </p>
          </div>
        </div>
      </SettingsCard>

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
    </div>
  );
}
