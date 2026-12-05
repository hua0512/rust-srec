import { useEffect, useState, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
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
import { cn } from '@/lib/utils';

/** Trimmed binary/config-dir overrides passed to netdisk tool endpoints. */
interface NetdiskToolOverrides {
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
interface NetdiskAccountStatus {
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
 * Compact live CLI status, storage quota, and login/logout strip for netdisk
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

  const isMissingOrError =
    !isPending && (isError || (status != null && !status.binary_ok));
  const isUnauthenticated =
    !isPending && !isError && Boolean(status?.binary_ok && !status.logged_in);

  return (
    <div
      className={cn(
        cardSurfaceVariants(),
        'px-4 py-3 space-y-2.5',
        isMissingOrError
          ? 'border-destructive/40 bg-destructive/5'
          : isUnauthenticated && 'border-amber-500/35',
      )}
    >
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
          <div
            className={cn(
              'flex size-8 shrink-0 items-center justify-center rounded-lg border',
              isMissingOrError
                ? 'border-destructive/30 bg-destructive/10 text-destructive'
                : isUnauthenticated
                  ? 'border-amber-500/30 bg-amber-500/10 text-amber-600 dark:text-amber-400'
                  : 'border-primary/20 bg-primary/10 text-primary',
            )}
          >
            <UserRound className="size-4" />
          </div>

          <span className="text-sm font-semibold text-foreground">{title}</span>

          {isPending ? (
            <Skeleton className="h-5 w-36 rounded-md" />
          ) : isError ? (
            <span className="inline-flex items-center gap-1.5 text-xs text-destructive">
              <TriangleAlert className="size-3.5 shrink-0" />
              {queryErrorMessage}
            </span>
          ) : !status?.binary_ok ? (
            <Badge variant="destructive" className="text-[11px]">
              <Trans>Not installed</Trans>
            </Badge>
          ) : (
            <>
              {status.logged_in ? (
                <>
                  <Badge className="bg-emerald-500/15 text-emerald-600 dark:text-emerald-400 hover:bg-emerald-500/15">
                    <Trans>Logged in</Trans>
                  </Badge>
                  {renderLoggedInMeta?.(status)}
                </>
              ) : (
                <Badge
                  variant="secondary"
                  className="bg-amber-500/12 text-amber-700 dark:text-amber-400"
                >
                  <Trans>Not logged in</Trans>
                </Badge>
              )}
              {status.version && (
                <Badge variant="outline" className="font-mono text-[11px]">
                  {status.version}
                </Badge>
              )}
              {renderExtraBadges?.(status)}
              {status.logged_in && quotaPercent != null && (
                <div className="inline-flex items-center gap-2 text-xs text-muted-foreground">
                  <Progress value={quotaPercent} className="h-1.5 w-20" />
                  <span className="tabular-nums whitespace-nowrap">
                    <Trans>
                      {formatBytes(status.quota_used_bytes)} /{' '}
                      {formatBytes(status.quota_total_bytes)}
                    </Trans>
                  </span>
                </div>
              )}
            </>
          )}
        </div>

        <div className="ml-auto flex flex-wrap items-center gap-2 shrink-0">
          {!isPending && !isError && status?.binary_ok && (
            <>
              {status.logged_in ? (
                <>
                  {renderExtraLoggedInActions?.(status)}
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-8 text-xs"
                    onClick={onLogout}
                    disabled={actionsDisabled || isLoggingOut}
                  >
                    {isLoggingOut ? (
                      <Loader2 className="mr-1.5 size-3.5 animate-spin" />
                    ) : (
                      <LogOut className="mr-1.5 size-3.5" />
                    )}
                    <Trans>Log out</Trans>
                  </Button>
                </>
              ) : (
                <Button
                  type="button"
                  size="sm"
                  className="h-8 text-xs"
                  onClick={onOpenLogin}
                  disabled={actionsDisabled}
                >
                  <LogIn className="mr-1.5 size-3.5" />
                  <Trans>Log in</Trans>
                </Button>
              )}
            </>
          )}
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8 text-muted-foreground hover:text-foreground"
            aria-label={i18n._(msg`Refresh status`)}
            onClick={onRefresh}
            disabled={isFetching}
          >
            <RefreshCw
              className={cn('size-3.5', isFetching && 'animate-spin')}
            />
          </Button>
        </div>
      </div>

      {!isPending && !isError && !status?.binary_ok && (
        <div className="space-y-1 pl-10">
          <p className="flex items-start gap-1.5 text-xs text-destructive">
            <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
            <span>{binaryMissingMessage}</span>
          </p>
          {status?.detail && (
            <p className="break-all font-mono text-xs text-muted-foreground">
              {status.detail}
            </p>
          )}
        </div>
      )}

      {status?.logged_in && status.quota_error && (
        <div className="space-y-1 pl-10">
          <p className="flex items-start gap-1.5 text-xs text-destructive">
            <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
            <Trans>Could not read the storage quota.</Trans>
          </p>
          <p className="break-all font-mono text-xs text-muted-foreground">
            {status.quota_error}
          </p>
        </div>
      )}

      {!isPending &&
        !isError &&
        status?.binary_ok &&
        !status.logged_in &&
        status.detail && (
          <p className="break-all pl-10 font-mono text-xs text-muted-foreground">
            {status.detail}
          </p>
        )}

      {loginDialog}
    </div>
  );
}
