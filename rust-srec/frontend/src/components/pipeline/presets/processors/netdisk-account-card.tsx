import { useEffect, useState, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Progress } from '@/components/ui/progress';
import { Skeleton } from '@/components/ui/skeleton';
import {
  Loader2,
  LogIn,
  LogOut,
  RefreshCw,
  TriangleAlert,
  UserRound,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { formatBytes } from '@/lib/format';
import { ProcessorSection } from './processor-form-layout';

/** Trimmed binary/config-dir overrides passed to netdisk tool endpoints. */
export interface NetdiskToolOverrides {
  binary_path: string | undefined;
  config_dir: string | undefined;
}

const OVERRIDE_PROBE_DEBOUNCE_MS = 600;

/**
 * Debounce form overrides (`binary_path`, `config_dir`) before feeding them
 * into live status probes so typing does not spawn a CLI process per keystroke.
 */
export function useDebouncedToolOverrides(
  binaryPath: string | undefined,
  configDir: string | undefined,
): NetdiskToolOverrides {
  const trimmedBinary = binaryPath?.trim() || undefined;
  const trimmedConfig = configDir?.trim() || undefined;
  const [debounced, setDebounced] = useState<NetdiskToolOverrides>({
    binary_path: trimmedBinary,
    config_dir: trimmedConfig,
  });

  useEffect(() => {
    if (
      debounced.binary_path === trimmedBinary &&
      debounced.config_dir === trimmedConfig
    ) {
      return;
    }
    const timer = window.setTimeout(() => {
      setDebounced({
        binary_path: trimmedBinary,
        config_dir: trimmedConfig,
      });
    }, OVERRIDE_PROBE_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [
    trimmedBinary,
    trimmedConfig,
    debounced.binary_path,
    debounced.config_dir,
  ]);

  return debounced;
}

/** Base account/binary status fields shared by netdisk tool status responses. */
export interface NetdiskAccountStatus {
  resolved_binary_path: string;
  binary_ok: boolean;
  version?: string | null;
  logged_in: boolean;
  quota_used_bytes?: number | null;
  quota_total_bytes?: number | null;
  quota_error?: string | null;
  detail?: string | null;
}

interface NetdiskAccountCardProps<T extends NetdiskAccountStatus> {
  title: ReactNode;
  status: T | undefined;
  isPending: boolean;
  isError: boolean;
  isFetching: boolean;
  onRefresh: () => void;
  /** Disable login/logout actions (e.g. while an upload or login holds the lock). */
  actionsDisabled?: boolean;
  isLoggingOut: boolean;
  onLogout: () => void;
  onOpenLogin: () => void;
  queryErrorMessage: ReactNode;
  binaryMissingMessage: ReactNode;
  renderLoggedInMeta?: (status: T) => ReactNode;
  renderExtraBadges?: (status: T) => ReactNode;
  renderExtraLoggedInActions?: (status: T) => ReactNode;
  loginDialog: ReactNode;
}

/**
 * Shared live CLI status, storage quota, and login/logout card for netdisk
 * uploaders (`BaiduPCS-Go`, `aliyunpan`). Provider-specific copy is passed via
 * `ReactNode` slots so Lingui macros stay statically extractable at each call site.
 */
export function NetdiskAccountCard<T extends NetdiskAccountStatus>({
  title,
  status,
  isPending,
  isError,
  isFetching,
  onRefresh,
  actionsDisabled = false,
  isLoggingOut,
  onLogout,
  onOpenLogin,
  queryErrorMessage,
  binaryMissingMessage,
  renderLoggedInMeta,
  renderExtraBadges,
  renderExtraLoggedInActions,
  loginDialog,
}: NetdiskAccountCardProps<T>) {
  const { i18n } = useLingui();

  const quotaPercent =
    status?.quota_used_bytes != null &&
    status?.quota_total_bytes != null &&
    status.quota_total_bytes > 0
      ? Math.min(
          100,
          (status.quota_used_bytes / status.quota_total_bytes) * 100,
        )
      : null;

  return (
    <ProcessorSection
      icon={UserRound}
      iconClassName="text-primary"
      title={title}
      actions={
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="h-8 w-8"
          aria-label={i18n._(msg`Refresh status`)}
          onClick={onRefresh}
          disabled={isFetching}
        >
          <RefreshCw
            className={`h-4 w-4 ${isFetching ? 'animate-spin' : ''}`}
          />
        </Button>
      }
    >
      {isPending ? (
        <div className="space-y-2">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-1/2" />
        </div>
      ) : isError ? (
        <p className="flex items-start gap-2 text-sm text-destructive">
          <TriangleAlert className="mt-0.5 h-4 w-4 shrink-0" />
          {queryErrorMessage}
        </p>
      ) : !status?.binary_ok ? (
        <div className="space-y-2">
          <p className="flex items-start gap-2 text-sm text-destructive">
            <TriangleAlert className="mt-0.5 h-4 w-4 shrink-0" />
            {binaryMissingMessage}
          </p>
          {status?.detail && (
            <p className="break-all font-mono text-xs text-muted-foreground">
              {status.detail}
            </p>
          )}
        </div>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-2">
            {status.version && (
              <Badge variant="outline" className="font-mono text-xs">
                {status.version}
              </Badge>
            )}
            {status.logged_in ? (
              <>
                <Badge className="bg-emerald-500/15 text-emerald-500 hover:bg-emerald-500/15">
                  <Trans>Logged in</Trans>
                </Badge>
                {renderLoggedInMeta?.(status)}
              </>
            ) : (
              <Badge variant="secondary">
                <Trans>Not logged in</Trans>
              </Badge>
            )}
            {renderExtraBadges?.(status)}
          </div>

          {status.logged_in && quotaPercent != null && (
            <div className="space-y-1.5">
              <Progress value={quotaPercent} className="h-2" />
              <p className="text-xs text-muted-foreground">
                <Trans>
                  {formatBytes(status.quota_used_bytes)} of{' '}
                  {formatBytes(status.quota_total_bytes)} used
                </Trans>
              </p>
            </div>
          )}

          {status.logged_in && status.quota_error && (
            <div className="space-y-1">
              <p className="flex items-start gap-2 text-xs text-destructive">
                <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <Trans>Could not read the storage quota.</Trans>
              </p>
              <p className="break-all font-mono text-xs text-muted-foreground">
                {status.quota_error}
              </p>
            </div>
          )}

          {!status.logged_in && status.detail && (
            <p className="break-all font-mono text-xs text-muted-foreground">
              {status.detail}
            </p>
          )}

          <div className="flex flex-wrap items-center gap-2 pt-1">
            {status.logged_in ? (
              <>
                {renderExtraLoggedInActions?.(status)}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={onLogout}
                  disabled={actionsDisabled || isLoggingOut}
                >
                  {isLoggingOut ? (
                    <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                  ) : (
                    <LogOut className="mr-2 h-4 w-4" />
                  )}
                  <Trans>Log out</Trans>
                </Button>
              </>
            ) : (
              <Button
                type="button"
                size="sm"
                onClick={onOpenLogin}
                disabled={actionsDisabled}
              >
                <LogIn className="mr-2 h-4 w-4" />
                <Trans>Log in</Trans>
              </Button>
            )}
          </div>
        </>
      )}

      {loginDialog}
    </ProcessorSection>
  );
}
