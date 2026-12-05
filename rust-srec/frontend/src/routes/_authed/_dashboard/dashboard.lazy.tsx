import { CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { Badge } from '@/components/ui/badge';
import { Progress } from '@/components/ui/progress';
import { DashboardCard } from '@/components/dashboard/dashboard-card';
import { QueryError } from '@/components/shared/query-error';
import { StreamerCard } from '@/components/streamers/streamer-card';
import { groupDisksByMountPoint } from '@/components/health/storage-usage-card';
import {
  Activity,
  Clock,
  CloudUpload,
  Download,
  Film,
  HardDrive,
  Layers,
  PlayCircle,
  Plus,
  RefreshCw,
  Users,
  Workflow,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg, plural } from '@lingui/core/macro';
import { createLazyFileRoute, Link } from '@tanstack/react-router';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useShallow } from 'zustand/react/shallow';
import { toast } from 'sonner';
import {
  liveStreamersQueryOptions,
  outputSummaryQueryOptions,
  pipelineStatsQueryOptions,
  recentSessionsQueryOptions,
  streamerSummaryQueryOptions,
  systemHealthQueryOptions,
} from '@/api/dashboard';
import { queryKeys } from '@/api/query-keys';
import { retryAllFailedPipelines } from '@/server/functions/pipeline';
import {
  EXCEPTIONAL_STREAMER_STATES,
  type StreamerSummary,
} from '@/server/functions/streamers';
import { cn } from '@/lib/utils';
import { CARD_GRID, STAT_GRID } from '@/lib/grid';
import { Button } from '@/components/ui/button';
import { StreamerAvatar } from '@/components/shared/streamer-avatar';
import {
  formatLocalizedDuration,
  formatShortRelativeTime,
} from '@/lib/datetime';
import { formatBytes, formatSpeed } from '@/lib/format';
import { getHealthStatusMeta } from '@/lib/health-status';
import { getMediaUrl } from '@/lib/url';
import type { ComponentHealth, PipelineStats } from '@/api/schemas/system';
import type { Session } from '@/api/schemas/session';
import { useMemo, useState, memo } from 'react';
import { useHydrated } from '@/hooks/use-hydrated';
import { useStreamerMutations } from '@/hooks/use-streamer-mutations';
import { useDownloadStore } from '@/store/downloads';
import { useUploadStore } from '@/store/uploads';

const SKELETON_COUNT = 4;
const RECENT_SESSION_LIMIT = 5;
const GRID_4 = cn(STAT_GRID, 'gap-4 md:gap-6');
const GRID_STREAMERS = cn(CARD_GRID, 'gap-4 md:gap-6');
// Steps from 4 to 5 columns at 96rem (5 * 18rem + 4 * 1.5rem), matching
// CARD_GRID's 5-column breakpoint so recent cards stay the same width as live
// streamer cards without leaving an empty trailing slot on wide monitors.
const GRID_RECENT =
  'grid grid-cols-1 @xl:grid-cols-2 @6xl:grid-cols-4 @[96rem]:grid-cols-5 gap-4 md:gap-6';
const CARD_LINK_CLASS =
  'block h-full rounded-xl focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring';
const CLICKABLE_CARD_CLASS =
  'hover:border-primary/40 hover:shadow-lg hover:shadow-primary/5 cursor-pointer active:scale-[0.98]';

function healthTone(status: string) {
  const normalized = status.toLowerCase();
  const isDegraded = normalized === 'degraded';
  const isUnhealthy = normalized === 'unhealthy';
  return {
    isDegraded,
    isUnhealthy,
    isFailing: isDegraded || isUnhealthy,
    cardClass: cn(
      isDegraded && 'border-yellow-500/30 bg-yellow-500/5',
      isUnhealthy && 'border-red-500/30 bg-red-500/5',
    ),
    iconClass: cn(
      isDegraded
        ? 'bg-yellow-500/10 text-yellow-600 dark:text-yellow-400'
        : isUnhealthy
          ? 'bg-red-500/10 text-red-500'
          : 'bg-secondary/50 text-secondary-foreground',
    ),
    textClass: cn(
      isDegraded && 'text-yellow-600 dark:text-yellow-400',
      isUnhealthy && 'text-red-500 dark:text-red-400',
    ),
  };
}

// --- Skeleton components ---

function CardSkeleton() {
  return (
    <DashboardCard className="h-full">
      <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
        <Skeleton className="h-3.5 w-24 rounded" />
        <Skeleton className="h-8 w-8 rounded-xl" />
      </CardHeader>
      <CardContent className="space-y-3">
        <Skeleton className="h-7 w-16 rounded" />
        <Skeleton className="h-2.5 w-28 rounded" />
      </CardContent>
    </DashboardCard>
  );
}

function RecentSessionCardSkeleton() {
  return (
    <DashboardCard className="h-full p-5 gap-3.5 justify-between">
      <div className="space-y-3">
        <div className="flex items-center gap-3">
          <Skeleton className="size-9 rounded-full shrink-0" />
          <div className="space-y-1.5 flex-1">
            <Skeleton className="h-3.5 w-24 rounded" />
            <Skeleton className="h-3 w-14 rounded" />
          </div>
        </div>
        <div className="space-y-1.5 min-h-10">
          <Skeleton className="h-3.5 w-4/5 rounded" />
          <Skeleton className="h-3.5 w-3/5 rounded" />
        </div>
      </div>
      <div className="flex items-center justify-between border-t border-border/40 pt-3">
        <Skeleton className="h-3.5 w-16 rounded" />
        <Skeleton className="h-3.5 w-24 rounded" />
      </div>
    </DashboardCard>
  );
}

function StreamerCardSkeleton() {
  return (
    <DashboardCard>
      <CardHeader className="pb-2">
        <div className="flex items-center gap-3">
          <Skeleton className="h-10 w-10 rounded-full" />
          <div className="space-y-2 flex-1">
            <Skeleton className="h-4 w-28 rounded" />
            <Skeleton className="h-3 w-20 rounded" />
          </div>
        </div>
      </CardHeader>
      <CardContent className="space-y-3">
        <Skeleton className="h-3 w-full rounded" />
        <Skeleton className="h-3 w-2/3 rounded" />
        <div className="flex gap-2 pt-2">
          <Skeleton className="h-8 w-20 rounded-md" />
          <Skeleton className="h-8 w-20 rounded-md" />
        </div>
      </CardContent>
    </DashboardCard>
  );
}

export const Route = createLazyFileRoute('/_authed/_dashboard/dashboard')({
  component: Dashboard,
});

function Dashboard() {
  // Overview summaries share the same relaxed interval the other overview
  // pages use. Anything that moves second by second — download and upload
  // progress — arrives over the live connection, not from here.
  // A failed poll keeps the last good data on screen; the error replaces a
  // section only when there is nothing to show.
  const {
    data: health,
    isLoading: isHealthLoading,
    error: healthError,
    refetch: refetchHealth,
  } = useQuery({
    ...systemHealthQueryOptions,
    refetchInterval: 10000,
  });

  const { data: streamerSummary, isLoading: isStreamerSummaryLoading } =
    useQuery({
      ...streamerSummaryQueryOptions,
      refetchInterval: 10000,
    });

  const { data: stats, isLoading: isStatsLoading } = useQuery({
    ...pipelineStatsQueryOptions,
    refetchInterval: 10000,
  });

  const { data: outputSummary } = useQuery({
    ...outputSummaryQueryOptions,
    refetchInterval: 30000,
  });

  const { data: recentSessionsData, isLoading: isRecentSessionsLoading } =
    useQuery({
      ...recentSessionsQueryOptions,
      refetchInterval: 30000,
    });

  const {
    data: streamers,
    isLoading: isStreamersLoading,
    error: streamersError,
    refetch: refetchStreamers,
  } = useQuery({
    ...liveStreamersQueryOptions,
    refetchInterval: 10000,
  });

  const { user } = Route.useRouteContext();
  const mounted = useHydrated();
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const accessToken = user?.token?.access_token;

  // `/api/sessions` returns rows ordered by `start_time DESC`, whereas each
  // card surfaces when the recording finished; sort the completed slice by
  // `end_time DESC` so timestamps read monotonically across the row.
  const completedSessions = useMemo(
    () =>
      (recentSessionsData?.items ?? [])
        .filter((s): s is Session & { end_time: string } => s.end_time != null)
        .sort(
          (a, b) =>
            new Date(b.end_time).getTime() - new Date(a.end_time).getTime(),
        )
        .slice(0, RECENT_SESSION_LIMIT),
    [recentSessionsData],
  );
  const monitoredStreamerCount = streamerSummary
    ? Math.max(0, streamerSummary.total - streamerSummary.disabled)
    : 0;

  const retryAllFailedMutation = useMutation({
    mutationFn: () => retryAllFailedPipelines(),
    onSuccess: (result) => {
      if (result.count === 0) {
        toast.info(i18n._(msg`No pipelines were retried`));
      } else {
        toast.success(
          i18n._(
            msg`${plural(result.count, {
              one: 'Retried # pipeline',
              other: 'Retried # pipelines',
            })}`,
          ),
        );
      }
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.stats(),
      });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.dags.lists(),
      });
    },
    onError: () => toast.error(i18n._(msg`Failed to retry pipelines`)),
  });

  const activeStreamers = useMemo(() => streamers?.items || [], [streamers]);

  const { handleDelete, handleToggle } = useStreamerMutations();

  const downloadMgrComponent = useMemo(
    () => health?.components.find((c) => c.name === 'download_manager'),
    [health],
  );
  // Several disk probes can be registered (one per configured output root),
  // so surface the one closest to full — that is the disk a clean-up is due
  // on. Falls back to the first `disk:` component when none reports capacity.
  const { diskComponent, extraDiskCount } = useMemo(() => {
    const components = health?.components ?? [];
    const groups = groupDisksByMountPoint(components);
    const disks = components.filter((c) => c.name.startsWith('disk:'));
    const worst = disks.reduce<ComponentHealth | undefined>(
      (acc, candidate) =>
        (candidate.disk?.used_percent ?? -1) > (acc?.disk?.used_percent ?? -1)
          ? candidate
          : acc,
      disks[0],
    );
    return {
      diskComponent: worst,
      extraDiskCount: Math.max(0, groups.length - 1),
    };
  }, [health]);
  const componentSummary = useMemo(() => {
    const components = health?.components ?? [];
    const failing = components.filter((c) => {
      const s = c.status.toLowerCase();
      return s === 'degraded' || s === 'unhealthy';
    });
    return {
      total: components.length,
      healthy: components.length - failing.length,
      failing,
    };
  }, [health]);
  const free = diskComponent?.disk
    ? formatBytes(diskComponent.disk.available_bytes)
    : null;
  const overallTone = health ? healthTone(health.status) : null;
  const overallMeta = health ? getHealthStatusMeta(health.status) : null;

  return (
    <div className="@container space-y-10">
      {/* System Overview Section */}
      <section className="space-y-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-3 min-w-0">
            <h2 className="text-xl font-bold tracking-tight text-foreground flex items-center gap-3">
              <div className="p-2 rounded-lg bg-primary/10 text-primary">
                <Activity className="h-5 w-5" />
              </div>
              <Trans>System Overview</Trans>
            </h2>
            {health && overallTone && overallMeta ? (
              <Link
                to="/system/health"
                className={cn(
                  'inline-flex items-center gap-2 rounded-full border px-3 py-1 text-xs transition-colors max-w-full',
                  overallTone.isFailing
                    ? cn(overallTone.cardClass, overallTone.textClass)
                    : 'border-border/70 bg-card/60 backdrop-blur-sm text-muted-foreground hover:border-primary/40',
                )}
                title={
                  componentSummary.failing[0]?.message ??
                  i18n._(overallMeta.label)
                }
              >
                <span className="relative flex h-2 w-2 shrink-0">
                  {overallTone.isFailing && (
                    <span
                      className={cn(
                        'motion-safe:animate-ping absolute inline-flex h-full w-full rounded-full opacity-75',
                        overallMeta.dot,
                      )}
                    />
                  )}
                  <span
                    className={cn(
                      'relative inline-flex h-2 w-2 rounded-full',
                      overallMeta.dot,
                    )}
                  />
                </span>
                <span
                  className={cn(
                    'font-semibold capitalize shrink-0',
                    !overallTone.isFailing && 'text-foreground',
                  )}
                >
                  {i18n._(overallMeta.label)}
                </span>
                {componentSummary.failing.length > 0 ? (
                  <span className="truncate">
                    {'· '}
                    {componentSummary.failing.length === 1 &&
                    componentSummary.failing[0]?.message
                      ? componentSummary.failing[0].message
                      : i18n._(
                          msg`${plural(componentSummary.failing.length, {
                            one: '# component needs attention',
                            other: '# components need attention',
                          })}`,
                        )}
                  </span>
                ) : (
                  <>
                    <span className="hidden sm:inline tabular-nums">
                      {'· '}
                      <Trans>
                        Uptime{' '}
                        {formatLocalizedDuration(
                          health.uptime_secs,
                          i18n.locale,
                        )}
                      </Trans>
                    </span>
                    {componentSummary.total > 0 && (
                      <span className="hidden md:inline tabular-nums">
                        {'· '}
                        <Trans>
                          {componentSummary.healthy}/{componentSummary.total}{' '}
                          components
                        </Trans>
                      </span>
                    )}
                  </>
                )}
              </Link>
            ) : healthError && !health ? (
              <button
                type="button"
                onClick={() => void refetchHealth()}
                className="inline-flex items-center gap-1.5 rounded-full border border-red-500/30 bg-red-500/5 px-3 py-1 text-xs font-medium text-red-600 dark:text-red-400 hover:bg-red-500/10 transition-colors cursor-pointer"
              >
                <RefreshCw className="h-3 w-3" />
                <Trans>Health unavailable · Retry</Trans>
              </button>
            ) : null}
          </div>
          <div className="flex items-center gap-2">
            {(stats?.failed_count ?? 0) > 0 && (
              <Button
                variant="outline"
                size="sm"
                disabled={retryAllFailedMutation.isPending}
                onClick={() => retryAllFailedMutation.mutate()}
                className="border-red-500/30 bg-red-500/5 text-red-600 dark:text-red-400 hover:bg-red-500/10 hover:text-red-600 dark:hover:text-red-400"
              >
                <RefreshCw
                  className={cn(
                    'mr-1.5 h-3.5 w-3.5',
                    retryAllFailedMutation.isPending && 'animate-spin',
                  )}
                />
                <Trans>Retry Failed</Trans>
              </Button>
            )}
            <Button
              variant="outline"
              size="sm"
              asChild
              className="bg-card/50 backdrop-blur-md border-primary/20 hover:bg-primary/10 hover:border-primary/40 transition-all duration-300"
            >
              <Link to="/system/health">
                <Trans>System Health</Trans>
              </Link>
            </Button>
          </div>
        </div>

        <div className={`${GRID_4} rs-dashboard-grid`}>
          <div className="rs-dashboard-grid-item">
            <MonitoredStreamersCard
              summary={streamerSummary}
              isLoading={isStreamerSummaryLoading}
            />
          </div>
          <div className="rs-dashboard-grid-item">
            <LiveBandwidthCard downloadMgrComponent={downloadMgrComponent} />
          </div>
          <div className="rs-dashboard-grid-item">
            <PipelineStatusCard stats={stats} isLoading={isStatsLoading} />
          </div>
          <div className="rs-dashboard-grid-item">
            {isHealthLoading && !health ? (
              <CardSkeleton />
            ) : (
              <Link to="/system/health" className={CARD_LINK_CLASS}>
                <DiskStatusCard
                  component={diskComponent}
                  free={free}
                  extraDiskCount={extraDiskCount}
                />
              </Link>
            )}
          </div>
        </div>
      </section>

      {/* Recent Recordings Section */}
      <section className="space-y-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-3 min-w-0">
            <h2 className="text-xl font-bold tracking-tight text-foreground flex items-center gap-3">
              <div className="p-2 rounded-lg bg-primary/10 text-primary">
                <Film className="h-5 w-5" />
              </div>
              <Trans>Recent Recordings</Trans>
            </h2>
            {outputSummary && outputSummary.total_count > 0 && (
              <Link
                to="/pipeline/outputs"
                className="inline-flex items-center gap-1.5 rounded-full border border-border/70 bg-card/60 backdrop-blur-sm px-3 py-1 text-xs text-muted-foreground hover:border-primary/40 hover:text-foreground transition-colors tabular-nums"
              >
                <Layers className="h-3 w-3 shrink-0" />
                <span>
                  {i18n._(
                    msg`${plural(outputSummary.total_count, {
                      one: '# output',
                      other: '# outputs',
                    })} · ${formatBytes(outputSummary.total_size_bytes)}`,
                  )}
                </span>
              </Link>
            )}
          </div>
          <Button
            variant="outline"
            size="sm"
            asChild
            className="bg-card/50 backdrop-blur-md border-primary/20 hover:bg-primary/10 hover:border-primary/40 transition-all duration-300"
          >
            <Link to="/sessions">
              <Trans>View All</Trans>
            </Link>
          </Button>
        </div>

        {isRecentSessionsLoading ? (
          <div className={GRID_RECENT}>
            {Array.from({ length: RECENT_SESSION_LIMIT }, (_, i) => (
              <div
                key={i}
                className={i >= 4 ? 'hidden @[96rem]:block' : undefined}
              >
                <RecentSessionCardSkeleton />
              </div>
            ))}
          </div>
        ) : completedSessions.length > 0 ? (
          <div className={`${GRID_RECENT} rs-dashboard-grid`}>
            {completedSessions.map((session, index) => (
              <div
                key={session.id}
                className={cn(
                  'rs-dashboard-grid-item',
                  index >= 4 && 'hidden @[96rem]:block',
                )}
              >
                <RecentSessionCard
                  session={session}
                  mounted={mounted}
                  accessToken={accessToken}
                />
              </div>
            ))}
          </div>
        ) : (
          <div className="rounded-2xl border border-dashed border-border/60 bg-card/40 backdrop-blur-sm px-5 py-4 text-sm text-muted-foreground">
            <Trans>Completed recordings will appear here.</Trans>
          </div>
        )}
      </section>

      {/* Active Recordings Section */}
      <section className="space-y-6">
        <div className="flex items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <h2 className="text-xl font-bold tracking-tight text-foreground flex items-center gap-3">
              <div className="p-2 rounded-lg bg-red-500/10 text-red-500">
                <PlayCircle className="h-5 w-5" />
              </div>
              <Trans>Active Recordings</Trans>
            </h2>
            {!isStreamersLoading && !streamersError && (
              <Badge
                variant="secondary"
                className="tabular-nums font-semibold px-2 py-0.5 text-xs"
              >
                {activeStreamers.length}
              </Badge>
            )}
          </div>
          <Button
            variant="outline"
            size="sm"
            asChild
            className="bg-card/50 backdrop-blur-md border-primary/20 hover:bg-primary/10 hover:border-primary/40 transition-all duration-300"
          >
            <Link to="/streamers">
              <Trans>View All</Trans>
            </Link>
          </Button>
        </div>

        {streamersError && !streamers ? (
          <QueryError
            title={<Trans>Failed to load active recordings</Trans>}
            error={streamersError}
            onRetry={() => void refetchStreamers()}
          />
        ) : isStreamersLoading ? (
          <div className={GRID_STREAMERS}>
            {Array.from({ length: SKELETON_COUNT }, (_, i) => (
              <StreamerCardSkeleton key={i} />
            ))}
          </div>
        ) : activeStreamers.length > 0 ? (
          <div className={`${GRID_STREAMERS} rs-dashboard-grid`}>
            {activeStreamers.map((streamer) => (
              <div key={streamer.id} className="rs-dashboard-grid-item">
                <StreamerCard
                  streamer={streamer}
                  onDelete={handleDelete}
                  onToggle={handleToggle}
                />
              </div>
            ))}
          </div>
        ) : (
          <div className="rs-dashboard-empty-enter">
            <div className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-dashed border-border/60 bg-card/40 backdrop-blur-sm px-5 py-4">
              <div className="flex items-center gap-3 min-w-0">
                <span
                  className={cn(
                    'h-2.5 w-2.5 rounded-full shrink-0',
                    monitoredStreamerCount > 0
                      ? 'bg-emerald-500'
                      : 'bg-muted-foreground/40',
                  )}
                />
                <p className="text-sm text-muted-foreground">
                  <span className="font-medium text-foreground">
                    <Trans>No active recordings</Trans>
                  </span>
                  {' · '}
                  {monitoredStreamerCount > 0 ? (
                    i18n._(
                      msg`${plural(monitoredStreamerCount, {
                        one: 'Monitoring # streamer for live streams',
                        other: 'Monitoring # streamers for live streams',
                      })}`,
                    )
                  ) : (
                    <Trans>Streamers currently live will appear here.</Trans>
                  )}
                </p>
              </div>
              <Button size="sm" asChild>
                <Link to="/streamers/new">
                  <Plus className="mr-1.5 h-4 w-4" />
                  <Trans>Add Streamer</Trans>
                </Link>
              </Button>
            </div>
          </div>
        )}
      </section>
    </div>
  );
}

/**
 * Isolated WebSocket subscriber for aggregated recording and upload throughput
 * so live progress ticks re-render only this card, never the whole dashboard.
 */
const LiveBandwidthCard = memo(
  ({
    downloadMgrComponent,
  }: {
    downloadMgrComponent: ComponentHealth | undefined;
  }) => {
    const { i18n } = useLingui();
    const { activeCount, queuedCount, totalSpeedBytesPerSec } =
      useDownloadStore(
        useShallow((state) => {
          let totalSpeed = 0n;
          for (const view of state.viewsById.values()) {
            totalSpeed += view.speedBytesPerSec;
          }
          return {
            activeCount: state.viewsById.size,
            queuedCount: state.queuedByStreamer.size,
            totalSpeedBytesPerSec: Number(totalSpeed),
          };
        }),
      );
    const { activeUploads, uploadSpeedBytesPerSec } = useUploadStore(
      useShallow((state) => {
        const uploads = state.getActiveUploads();
        let speed = 0;
        for (const upload of uploads) {
          speed += upload.speedBytesPerSec ?? 0;
        }
        return {
          activeUploads: uploads.length,
          uploadSpeedBytesPerSec: speed,
        };
      }),
    );

    const tone = downloadMgrComponent
      ? healthTone(downloadMgrComponent.status)
      : healthTone('healthy');
    const isDegradedOrUnhealthy = tone.isFailing;
    const downloadSpeedText = formatSpeed(totalSpeedBytesPerSec, {
      fixedDecimals: true,
    });
    const uploadSpeedText =
      uploadSpeedBytesPerSec > 0
        ? formatSpeed(uploadSpeedBytesPerSec, { fixedDecimals: true })
        : null;

    return (
      <Link
        to={isDegradedOrUnhealthy ? '/system/health' : '/streamers'}
        search={isDegradedOrUnhealthy ? undefined : { state: 'LIVE' }}
        className={CARD_LINK_CLASS}
      >
        <DashboardCard
          className={cn('h-full', CLICKABLE_CARD_CLASS, tone.cardClass)}
        >
          <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm font-medium text-muted-foreground uppercase tracking-wider">
              <Trans>Live Bandwidth</Trans>
            </CardTitle>
            <div
              className={cn(
                'p-1.5 rounded-md transition-colors',
                tone.iconClass,
              )}
            >
              <Download className="h-4 w-4" />
            </div>
          </CardHeader>
          <CardContent className="flex flex-1 flex-col">
            <div
              className={cn(
                'text-xl font-bold tracking-tight tabular-nums truncate',
                isDegradedOrUnhealthy
                  ? tone.textClass
                  : activeCount > 0
                    ? 'text-foreground'
                    : 'text-muted-foreground',
              )}
            >
              {activeCount > 0 ? downloadSpeedText : <Trans>Idle</Trans>}
            </div>

            <div className="mt-auto pt-3 space-y-1">
              <p className="text-xs text-muted-foreground tabular-nums truncate">
                {activeCount > 0 ? (
                  <>
                    <span>
                      {i18n._(
                        msg`${plural(activeCount, {
                          one: '# active download',
                          other: '# active downloads',
                        })}`,
                      )}
                    </span>
                    {queuedCount > 0 && (
                      <span className="text-yellow-600 dark:text-yellow-400 font-medium">
                        {' · '}
                        {i18n._(msg`${queuedCount} queued`)}
                      </span>
                    )}
                  </>
                ) : queuedCount > 0 ? (
                  <span className="text-yellow-600 dark:text-yellow-400 font-medium">
                    {i18n._(msg`${queuedCount} queued`)}
                  </span>
                ) : (
                  <Trans>No active downloads</Trans>
                )}
              </p>

              {isDegradedOrUnhealthy && downloadMgrComponent?.message ? (
                <p
                  className={cn('text-xs truncate', tone.textClass)}
                  title={downloadMgrComponent.message}
                >
                  {downloadMgrComponent.message}
                </p>
              ) : activeUploads > 0 ? (
                <p className="text-xs text-muted-foreground/75 flex items-center gap-1.5 tabular-nums truncate">
                  <CloudUpload className="h-3 w-3 shrink-0" />
                  <span>
                    {uploadSpeedText
                      ? i18n._(msg`Uploading ${uploadSpeedText}`)
                      : i18n._(
                          msg`${plural(activeUploads, {
                            one: '# active upload',
                            other: '# active uploads',
                          })}`,
                        )}
                  </span>
                </p>
              ) : null}
            </div>
          </CardContent>
        </DashboardCard>
      </Link>
    );
  },
);

LiveBandwidthCard.displayName = 'LiveBandwidthCard';

const MonitoredStreamersCard = memo(
  ({
    summary,
    isLoading,
  }: {
    summary: StreamerSummary | undefined;
    isLoading: boolean;
  }) => {
    const { i18n } = useLingui();

    if (isLoading && !summary) {
      return <CardSkeleton />;
    }

    if (!summary) {
      return (
        <Link to="/streamers" className={CARD_LINK_CLASS}>
          <DashboardCard
            className={cn('h-full opacity-60', CLICKABLE_CARD_CLASS)}
          >
            <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
              <CardTitle className="text-sm font-medium text-muted-foreground uppercase tracking-wider">
                <Trans>Monitored Streamers</Trans>
              </CardTitle>
              <div className="p-1.5 rounded-md bg-secondary/50 text-secondary-foreground">
                <Users className="h-4 w-4" />
              </div>
            </CardHeader>
            <CardContent>
              <div className="text-sm text-muted-foreground">
                <Trans>Not available</Trans>
              </div>
            </CardContent>
          </DashboardCard>
        </Link>
      );
    }

    const monitoredCount = Math.max(0, summary.total - summary.disabled);
    const attentionCount = summary.error + summary.exceptional;
    const search =
      summary.error > 0 && summary.exceptional === 0
        ? { state: 'ERROR' }
        : summary.exceptional > 0 && summary.error === 0
          ? { exceptional: [...EXCEPTIONAL_STREAMER_STATES] }
          : undefined;

    return (
      <Link to="/streamers" search={search} className={CARD_LINK_CLASS}>
        <DashboardCard className={cn('h-full', CLICKABLE_CARD_CLASS)}>
          <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm font-medium text-muted-foreground uppercase tracking-wider">
              <Trans>Monitored Streamers</Trans>
            </CardTitle>
            <div className="p-1.5 rounded-md bg-secondary/50 text-secondary-foreground transition-colors">
              <Users className="h-4 w-4" />
            </div>
          </CardHeader>
          <CardContent className="flex flex-1 flex-col">
            <div className="flex items-center gap-2 min-w-0">
              {summary.live > 0 && (
                <span className="inline-flex h-2 w-2 rounded-full bg-red-500 shrink-0" />
              )}
              <span
                className={cn(
                  'text-xl font-bold tracking-tight tabular-nums truncate',
                  summary.live > 0
                    ? 'text-foreground'
                    : 'text-muted-foreground',
                )}
              >
                {summary.total > 0 ? (
                  i18n._(msg`${summary.live} live`)
                ) : (
                  <Trans>No streamers</Trans>
                )}
              </span>
            </div>

            <div className="mt-auto pt-3 space-y-1">
              {summary.total > 0 ? (
                <>
                  <p className="text-xs text-muted-foreground tabular-nums truncate">
                    {summary.disabled > 0
                      ? i18n._(
                          msg`${monitoredCount} monitored · ${summary.disabled} disabled`,
                        )
                      : i18n._(msg`${monitoredCount} monitored`)}
                  </p>
                  {attentionCount > 0 ? (
                    <p className="text-xs font-medium text-amber-600 dark:text-amber-400 tabular-nums truncate">
                      {i18n._(
                        msg`${plural(attentionCount, {
                          one: '# needs attention',
                          other: '# need attention',
                        })}`,
                      )}
                    </p>
                  ) : (
                    <p className="text-xs text-muted-foreground/70 truncate">
                      <Trans>All healthy</Trans>
                    </p>
                  )}
                </>
              ) : (
                <p className="text-xs text-muted-foreground truncate">
                  <Trans>Add a streamer to start</Trans>
                </p>
              )}
            </div>
          </CardContent>
        </DashboardCard>
      </Link>
    );
  },
);

MonitoredStreamersCard.displayName = 'MonitoredStreamersCard';

const DiskStatusCard = memo(
  ({
    component,
    free,
    extraDiskCount,
  }: {
    component: ComponentHealth | undefined;
    free: string | null;
    extraDiskCount: number;
  }) => {
    const { i18n } = useLingui();

    if (!component) {
      return (
        <DashboardCard
          className={cn('h-full opacity-60', CLICKABLE_CARD_CLASS)}
        >
          <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm font-medium text-muted-foreground uppercase tracking-wider">
              <Trans>Disk</Trans>
            </CardTitle>
            <div className="p-1.5 rounded-md bg-secondary/50 text-secondary-foreground">
              <HardDrive className="h-4 w-4" />
            </div>
          </CardHeader>
          <CardContent>
            <div className="text-sm text-muted-foreground">
              <Trans>Not available</Trans>
            </div>
          </CardContent>
        </DashboardCard>
      );
    }

    const statusMeta = getHealthStatusMeta(component.status);
    const tone = healthTone(component.status);
    const disk = component.disk;
    const usedPercent = disk
      ? Math.min(100, Math.max(0, disk.used_percent))
      : undefined;
    const caption = disk
      ? `${disk.path} · ${disk.used_percent.toFixed(0)}%${
          extraDiskCount > 0 ? ` (+${extraDiskCount})` : ''
        }`
      : undefined;

    return (
      <DashboardCard
        className={cn('h-full', CLICKABLE_CARD_CLASS, tone.cardClass)}
      >
        <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
          <CardTitle className="text-sm font-medium text-muted-foreground uppercase tracking-wider">
            <Trans>Disk</Trans>
          </CardTitle>
          <div
            className={cn('p-1.5 rounded-md transition-colors', tone.iconClass)}
          >
            <HardDrive className="h-4 w-4" />
          </div>
        </CardHeader>
        <CardContent className="flex flex-1 flex-col">
          <div
            className={cn(
              'text-xl font-bold truncate tracking-tight tabular-nums',
              !free && 'capitalize',
              tone.textClass,
            )}
          >
            {free ? i18n._(msg`${free} free`) : i18n._(statusMeta.label)}
          </div>

          <div className="mt-auto pt-3 space-y-1.5">
            {usedPercent !== undefined && (
              <Progress
                value={usedPercent}
                className="h-1.5 bg-muted"
                indicatorClassName={
                  tone.isFailing ? statusMeta.dot : 'bg-emerald-500'
                }
              />
            )}
            {tone.isFailing && component.message && !free ? (
              <p
                className={cn('text-xs truncate', tone.textClass)}
                title={component.message}
              >
                {component.message}
              </p>
            ) : caption && disk ? (
              <DiskRunwayCaption
                baseCaption={caption}
                availableBytes={disk.available_bytes}
                usedPercent={disk.used_percent}
              />
            ) : caption ? (
              <p
                className="text-xs text-muted-foreground truncate tabular-nums"
                title={caption}
              >
                {caption}
              </p>
            ) : null}
          </div>
        </CardContent>
      </DashboardCard>
    );
  },
);

DiskStatusCard.displayName = 'DiskStatusCard';

const MIN_RUNWAY_SPEED_BYTES = 100_000;
const MAX_URGENT_RUNWAY_SECS = 24 * 3600;
const LOW_RUNWAY_WARN_SECS = 6 * 3600;

function roundRunwaySecs(secs: number): number {
  if (secs >= 2 * 3600) return Math.round(secs / 3600) * 3600;
  if (secs >= 10 * 60) return Math.round(secs / 300) * 300;
  return Math.max(60, Math.round(secs / 60) * 60);
}

/**
 * Isolated WebSocket subscriber that surfaces a coarse recording runway
 * estimate only when remaining space would fill within 24 hours at current
 * throughput, keeping the disk path visible on healthy drives.
 */
const DiskRunwayCaption = memo(
  ({
    baseCaption,
    availableBytes,
    usedPercent,
  }: {
    baseCaption: string;
    availableBytes: number;
    usedPercent: number;
  }) => {
    const { i18n } = useLingui();
    const totalSpeedBytesPerSec = useDownloadStore((state) => {
      let total = 0n;
      for (const view of state.viewsById.values()) {
        total += view.speedBytesPerSec;
      }
      return Number(total);
    });

    const runwaySecs =
      totalSpeedBytesPerSec >= MIN_RUNWAY_SPEED_BYTES && availableBytes > 0
        ? Math.floor(availableBytes / totalSpeedBytesPerSec)
        : null;
    const showRunway =
      runwaySecs !== null &&
      runwaySecs > 0 &&
      runwaySecs < MAX_URGENT_RUNWAY_SECS;
    const isLowRunway = showRunway && runwaySecs < LOW_RUNWAY_WARN_SECS;

    const text = showRunway
      ? i18n._(
          msg`${usedPercent.toFixed(0)}% · ~${formatLocalizedDuration(roundRunwaySecs(runwaySecs), i18n.locale)} left`,
        )
      : baseCaption;

    return (
      <p
        className={cn(
          'text-xs truncate tabular-nums',
          isLowRunway
            ? 'font-medium text-amber-600 dark:text-amber-400'
            : 'text-muted-foreground',
        )}
        title={showRunway ? `${baseCaption} · ${text}` : baseCaption}
      >
        {text}
      </p>
    );
  },
);

DiskRunwayCaption.displayName = 'DiskRunwayCaption';

const PipelineStatusCard = memo(
  ({
    stats,
    isLoading,
  }: {
    stats: PipelineStats | undefined;
    isLoading: boolean;
  }) => {
    const { i18n } = useLingui();

    if (isLoading && !stats) {
      return <CardSkeleton />;
    }

    if (!stats) {
      return (
        <Link to="/pipeline/jobs" className={CARD_LINK_CLASS}>
          <DashboardCard
            className={cn('h-full opacity-60', CLICKABLE_CARD_CLASS)}
          >
            <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
              <CardTitle className="text-sm font-medium text-muted-foreground uppercase tracking-wider">
                <Trans>Pipeline</Trans>
              </CardTitle>
              <div className="p-1.5 rounded-md bg-secondary/50 text-secondary-foreground">
                <Workflow className="h-4 w-4" />
              </div>
            </CardHeader>
            <CardContent>
              <div className="text-sm text-muted-foreground">
                <Trans>Not available</Trans>
              </div>
            </CardContent>
          </DashboardCard>
        </Link>
      );
    }

    const pending = stats.pending_count;
    const processing = stats.processing_count;
    const completed = stats.completed_count;
    const failed = stats.failed_count;
    const hasFailed = failed > 0;
    const isActive = processing > 0;
    const isQueuedOnly = !isActive && pending > 0;
    const tone = healthTone(hasFailed ? 'unhealthy' : 'healthy');

    const search = hasFailed
      ? { status: 'FAILED' as const }
      : isActive
        ? { status: 'PROCESSING' as const }
        : isQueuedOnly
          ? { status: 'PENDING' as const }
          : undefined;

    const dotClass = hasFailed
      ? 'bg-red-500'
      : isActive
        ? 'bg-blue-500'
        : isQueuedOnly
          ? 'bg-yellow-500'
          : null;

    return (
      <Link to="/pipeline/jobs" search={search} className={CARD_LINK_CLASS}>
        <DashboardCard
          className={cn('h-full', CLICKABLE_CARD_CLASS, tone.cardClass)}
        >
          <CardHeader className="pb-2 flex flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm font-medium text-muted-foreground uppercase tracking-wider">
              <Trans>Pipeline</Trans>
            </CardTitle>
            <div
              className={cn(
                'p-1.5 rounded-md transition-colors',
                tone.iconClass,
              )}
            >
              <Workflow className="h-4 w-4" />
            </div>
          </CardHeader>
          <CardContent className="flex flex-1 flex-col">
            <div className="flex items-center gap-2 min-w-0">
              {dotClass && (
                <span
                  className={cn(
                    'inline-flex h-2 w-2 rounded-full shrink-0',
                    dotClass,
                  )}
                />
              )}
              <span
                className={cn(
                  'text-xl font-bold tracking-tight tabular-nums truncate',
                  hasFailed
                    ? tone.textClass
                    : isActive || isQueuedOnly
                      ? 'text-foreground'
                      : 'text-muted-foreground',
                )}
              >
                {hasFailed ? (
                  i18n._(
                    msg`${plural(failed, {
                      one: '# failed',
                      other: '# failed',
                    })}`,
                  )
                ) : isActive ? (
                  i18n._(msg`${processing} processing`)
                ) : isQueuedOnly ? (
                  i18n._(msg`${pending} pending`)
                ) : (
                  <Trans>Queue idle</Trans>
                )}
              </span>
            </div>

            <div className="mt-auto pt-3 space-y-1">
              <p className="text-xs text-muted-foreground tabular-nums truncate">
                {hasFailed
                  ? processing > 0 || pending > 0
                    ? i18n._(msg`${processing} processing · ${pending} pending`)
                    : i18n._(msg`${completed} completed`)
                  : isActive
                    ? i18n._(msg`${pending} pending · ${completed} completed`)
                    : i18n._(msg`${completed} completed · 0 failed`)}
              </p>

              {hasFailed ? (
                <p
                  className={cn(
                    'text-xs font-medium tabular-nums truncate',
                    tone.textClass,
                  )}
                >
                  {i18n._(msg`${completed} completed · Click to inspect`)}
                </p>
              ) : stats.avg_duration_secs != null &&
                stats.avg_duration_secs > 0 ? (
                <p className="text-xs text-muted-foreground/70 tabular-nums truncate">
                  <Trans>
                    Avg.{' '}
                    {formatLocalizedDuration(
                      stats.avg_duration_secs,
                      i18n.locale,
                    )}
                  </Trans>
                </p>
              ) : null}
            </div>
          </CardContent>
        </DashboardCard>
      </Link>
    );
  },
);

PipelineStatusCard.displayName = 'PipelineStatusCard';

function formatDurationClock(totalSecs: number): string {
  const secs = Math.max(0, Math.floor(totalSecs));
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${pad(h)}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

const RecentSessionCard = memo(
  ({
    session,
    mounted,
    accessToken,
  }: {
    session: Session;
    mounted: boolean;
    accessToken: string | undefined;
  }) => {
    const { i18n } = useLingui();
    const [failedThumbUrl, setFailedThumbUrl] = useState<string | null>(null);
    const thumbnailUrl = useMemo(
      () => getMediaUrl(session.thumbnail_url, accessToken),
      [session.thumbnail_url, accessToken],
    );
    const showThumbnail =
      thumbnailUrl != null && failedThumbUrl !== thumbnailUrl;
    const endedAt = session.end_time ?? session.start_time;
    const durationClock =
      session.duration_secs && session.duration_secs > 0
        ? formatDurationClock(session.duration_secs)
        : null;
    const compactNumber = useMemo(
      () =>
        new Intl.NumberFormat(i18n.locale, {
          notation: 'compact',
          maximumFractionDigits: 1,
        }),
      [i18n.locale],
    );

    return (
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: session.id }}
        className={CARD_LINK_CLASS}
      >
        <DashboardCard
          className={cn(
            'h-full p-5 gap-3.5 justify-between',
            CLICKABLE_CARD_CLASS,
          )}
        >
          <div className="space-y-3 min-w-0">
            <div className="flex items-center gap-3 min-w-0">
              <StreamerAvatar
                src={session.streamer_avatar}
                name={session.streamer_name}
                className="size-9 shrink-0 border border-border/60"
                fallbackClassName="text-xs font-semibold"
              />
              <div className="min-w-0 flex-1">
                <p className="text-sm font-semibold leading-tight text-foreground truncate">
                  {session.streamer_name}
                </p>
                <p className="mt-0.5 text-xs text-muted-foreground tabular-nums truncate">
                  {mounted
                    ? formatShortRelativeTime(endedAt, i18n.locale)
                    : '-'}
                </p>
              </div>
            </div>

            <div className="flex items-start justify-between gap-3 min-w-0 min-h-10">
              <p
                className="text-sm leading-snug text-foreground/85 line-clamp-2 wrap-break-word group-hover:text-primary transition-colors"
                title={session.title}
              >
                {session.title || <Trans>Untitled Stream</Trans>}
              </p>
              {showThumbnail && (
                <img
                  src={thumbnailUrl}
                  alt=""
                  aria-hidden="true"
                  loading="lazy"
                  onError={() => setFailedThumbUrl(thumbnailUrl)}
                  className="w-20 aspect-video rounded-md object-cover border border-border/50 bg-muted shrink-0 mt-0.5"
                />
              )}
            </div>
          </div>

          <div className="flex items-center justify-between gap-2 border-t border-border/40 pt-3 text-xs text-muted-foreground tabular-nums min-w-0">
            {durationClock ? (
              <span className="inline-flex items-center gap-1 font-medium text-foreground/80 shrink-0">
                <Clock className="h-3.5 w-3.5 text-muted-foreground/70 shrink-0" />
                {durationClock}
              </span>
            ) : (
              <span />
            )}
            <span className="truncate text-muted-foreground">
              {formatBytes(session.total_size_bytes)}
              {session.danmu_count != null && session.danmu_count > 0 ? (
                <>
                  {' · '}
                  {i18n._(
                    msg`${compactNumber.format(session.danmu_count)} danmaku`,
                  )}
                </>
              ) : session.output_count > 0 ? (
                <>
                  {' · '}
                  {i18n._(
                    msg`${plural(session.output_count, {
                      one: '# file',
                      other: '# files',
                    })}`,
                  )}
                </>
              ) : null}
            </span>
          </div>
        </DashboardCard>
      </Link>
    );
  },
);

RecentSessionCard.displayName = 'RecentSessionCard';
