import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { Badge } from '@/components/ui/badge';
import { Progress } from '@/components/ui/progress';
import { DecoratedCard } from '@/components/shared/decorated-card';
import { QueryError } from '@/components/shared/query-error';
import { StreamerCard } from '@/components/streamers/streamer-card';
import { groupDisksByMountPoint } from '@/components/health/storage-usage-card';
import {
  Activity,
  ChevronRight,
  CloudUpload,
  Download,
  Film,
  HardDrive,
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
import {
  formatBytes,
  formatBytesParts,
  formatSpeed,
  formatSpeedParts,
  formatTimecode,
} from '@/lib/format';
import { getHealthStatusMeta } from '@/lib/health-status';
import { getMediaUrl } from '@/lib/url';
import type { ComponentHealth, PipelineStats } from '@/api/schemas/system';
import type { Session } from '@/api/schemas/session';
import {
  type ReactNode,
  memo,
  useEffect,
  useId,
  useMemo,
  useState,
} from 'react';
import { useHydrated } from '@/hooks/use-hydrated';
import { useStreamerMutations } from '@/hooks/use-streamer-mutations';
import {
  type Download as DownloadView,
  useDownloadStore,
} from '@/store/downloads';
import { useUploadStore } from '@/store/uploads';

const SKELETON_COUNT = 4;
const RECENT_SESSION_DEFAULT_COUNT = 4;
const RECENT_SESSION_LIMIT = 5;
const GRID_4 = cn(STAT_GRID, 'gap-4');
const GRID_STREAMERS = cn(CARD_GRID, 'gap-4');
// Aligns with GRID_4 (1 -> 2 -> 4 columns), then steps to 5 columns at 94rem
// (5 * 18rem + 4 * 1rem) to match GRID_STREAMERS on wide monitors so recent
// cards stay proportional instead of stretching wide.
const GRID_RECENT = cn(GRID_4, '@[94rem]:grid-cols-5');
const RECENT_WIDE_ONLY_CLASS = 'hidden @[94rem]:block';
const CARD_LINK_CLASS =
  'block h-full rounded-xl focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring';
const KPI_CARD_CLASS = 'py-4 gap-2.5';
const KPI_HEADER_CLASS =
  'px-4 py-0 flex flex-row items-center justify-between gap-2 space-y-0';
const KPI_HERO_NUM_CLASS =
  'text-[25px] font-bold tracking-tight leading-none tabular-nums truncate';
const KPI_HERO_UNIT_CLASS =
  'text-xs font-medium text-muted-foreground shrink-0';
const KPI_VIZ_CLASS = 'h-6 flex items-center w-full';
const KPI_FOOTER_CLASS =
  'flex items-center justify-between gap-2 text-xs text-muted-foreground tabular-nums min-w-0';
const KPI_CHEVRON_CLASS =
  'h-3.5 w-3.5 shrink-0 text-muted-foreground/50 transition-all duration-200 group-hover/card:translate-x-0.5 group-hover/card:text-foreground/80';
const KPI_ICON_TONES = {
  streamers: 'bg-blue-500/10 text-blue-600 dark:text-blue-400',
  bandwidth: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
  pipeline: 'bg-violet-500/10 text-violet-600 dark:text-violet-400',
  disk: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
} as const;
const KPI_PILL_TONES = {
  neutral: 'bg-muted text-muted-foreground',
  emerald: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
  blue: 'bg-blue-500/10 text-blue-600 dark:text-blue-400',
  amber: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
  red: 'bg-red-500/10 text-red-600 dark:text-red-400',
} as const;
type KpiPillTone = keyof typeof KPI_PILL_TONES;
const BANDWIDTH_HISTORY_LIMIT = 20;
const BANDWIDTH_SAMPLE_MIN_INTERVAL_MS = 500;
const SPARKLINE_VB_W = 300;
const SPARKLINE_VB_H = 24;

function sumActiveDownloadSpeed(viewsById: Map<string, DownloadView>): number {
  let totalSpeed = 0n;
  for (const view of viewsById.values()) {
    totalSpeed += view.speedBytesPerSec;
  }
  return Number(totalSpeed);
}

const compactNumberFormatters = new Map<string, Intl.NumberFormat>();

function formatCompactNumber(value: number, locale: string): string {
  let formatter = compactNumberFormatters.get(locale);
  if (!formatter) {
    formatter = new Intl.NumberFormat(locale, {
      notation: 'compact',
      maximumFractionDigits: 1,
    });
    compactNumberFormatters.set(locale, formatter);
  }
  return formatter.format(value);
}

function StatusDot({
  className,
  pulse = false,
}: {
  className: string;
  pulse?: boolean;
}) {
  return (
    <span className="relative inline-flex size-1.5 shrink-0">
      {pulse && (
        <span
          className={cn(
            'motion-safe:animate-ping absolute inline-flex h-full w-full rounded-full opacity-75',
            className,
          )}
        />
      )}
      <span
        className={cn('relative inline-flex size-1.5 rounded-full', className)}
      />
    </span>
  );
}

function KpiStatusPill({
  tone = 'neutral',
  dotClass,
  pulse = false,
  className,
  children,
}: {
  tone?: KpiPillTone;
  dotClass?: string;
  pulse?: boolean;
  className?: string;
  children: ReactNode;
}) {
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[11px] font-semibold leading-4 shrink-0 tabular-nums',
        KPI_PILL_TONES[tone],
        className,
      )}
    >
      {dotClass && <StatusDot className={dotClass} pulse={pulse} />}
      {children}
    </span>
  );
}

interface BarSegment {
  key: string;
  pct: number;
  className: string;
}

function KpiSegmentedBar({
  segments,
  title,
}: {
  segments: BarSegment[];
  title?: string;
}) {
  const visible = segments.filter((s) => s.pct > 0);
  return (
    <div className={KPI_VIZ_CLASS} title={title} aria-hidden="true">
      <div className="flex h-1.5 w-full items-center gap-0.5 overflow-hidden rounded-full bg-foreground/[0.08] dark:bg-foreground/12">
        {visible.map((segment) => (
          <span
            key={segment.key}
            className={cn(
              'h-full rounded-full transition-all duration-300',
              segment.className,
            )}
            style={{ width: `${segment.pct.toFixed(1)}%` }}
          />
        ))}
      </div>
    </div>
  );
}

function computeSparklineGeometry(samples: number[]) {
  const series = samples.length === 1 ? [samples[0], samples[0]] : samples;
  const padY = 3.5;
  const rightPad = 5;
  const usableW = SPARKLINE_VB_W - rightPad;
  const usableH = SPARKLINE_VB_H - padY * 2;
  const minVal = Math.min(...series);
  const maxVal = Math.max(...series);
  const spread = maxVal - minVal;
  const stepX = usableW / (series.length - 1);

  const pts: Array<[number, number]> = series.map((v, i) => {
    const x = +(i * stepX).toFixed(1);
    if (spread < 1) {
      return [x, SPARKLINE_VB_H * 0.5];
    }
    const lo = Math.max(0, minVal - spread * 0.25);
    const hi = maxVal + spread * 0.18;
    const norm = (v - lo) / Math.max(hi - lo, 1);
    return [x, +(SPARKLINE_VB_H - padY - norm * usableH).toFixed(1)];
  });

  let linePath = `M${pts[0][0]},${pts[0][1]}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const [x0, y0] = pts[i];
    const [x1, y1] = pts[i + 1];
    const cx = +((x0 + x1) / 2).toFixed(1);
    linePath += ` C${cx},${y0} ${cx},${y1} ${x1},${y1}`;
  }
  const [lastX, lastY] = pts[pts.length - 1];
  const areaPath = `${linePath} L${lastX},${SPARKLINE_VB_H} L0,${SPARKLINE_VB_H} Z`;
  const dotTopPct = ((lastY / SPARKLINE_VB_H) * 100).toFixed(1);

  return { linePath, areaPath, dotTopPct };
}

/**
 * Isolated WebSocket subscriber that maintains a bounded client-side ring
 * buffer of aggregated download throughput directly from store notifications,
 * avoiding a post-render effect cascade on every progress tick.
 */
const LiveBandwidthSparkline = memo(
  ({
    active,
    toneClass,
    dotClass,
  }: {
    active: boolean;
    toneClass: string;
    dotClass: string;
  }) => {
    const gradientId = useId();
    const [samples, setSamples] = useState<number[]>(() => {
      const { viewsById } = useDownloadStore.getState();
      return viewsById.size > 0 ? [sumActiveDownloadSpeed(viewsById)] : [];
    });

    useEffect(() => {
      let lastSampledAt = 0;
      return useDownloadStore.subscribe((state, prev) => {
        if (state.version === prev.version) return;
        if (state.viewsById.size === 0) {
          lastSampledAt = 0;
          setSamples((current) => (current.length === 0 ? current : []));
          return;
        }
        const now = Date.now();
        const speed = sumActiveDownloadSpeed(state.viewsById);
        setSamples((current) => {
          const last = current[current.length - 1];
          if (
            current.length > 0 &&
            speed === last &&
            now - lastSampledAt < BANDWIDTH_SAMPLE_MIN_INTERVAL_MS
          ) {
            return current;
          }
          lastSampledAt = now;
          const next = [...current, speed];
          return next.length > BANDWIDTH_HISTORY_LIMIT
            ? next.slice(next.length - BANDWIDTH_HISTORY_LIMIT)
            : next;
        });
      });
    }, []);

    if (!active || samples.length === 0) {
      return (
        <div className={KPI_VIZ_CLASS} aria-hidden="true">
          <div className="h-px w-full rounded-full bg-border" />
        </div>
      );
    }

    const { linePath, areaPath, dotTopPct } = computeSparklineGeometry(samples);

    return (
      <div
        className={cn(KPI_VIZ_CLASS, 'relative', toneClass)}
        aria-hidden="true"
      >
        <svg
          viewBox={`0 0 ${SPARKLINE_VB_W} ${SPARKLINE_VB_H}`}
          className="block h-6 w-full overflow-visible"
          preserveAspectRatio="none"
          focusable="false"
        >
          <defs>
            <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="currentColor" stopOpacity="0.24" />
              <stop offset="100%" stopColor="currentColor" stopOpacity="0.01" />
            </linearGradient>
          </defs>
          <path d={areaPath} fill={`url(#${gradientId})`} />
          <path
            d={linePath}
            fill="none"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            vectorEffect="non-scaling-stroke"
          />
        </svg>
        <span
          className={cn(
            'pointer-events-none absolute right-0.5 size-1.5 -translate-y-1/2 rounded-full ring-3 ring-current/20',
            dotClass,
          )}
          style={{ top: `${dotTopPct}%` }}
        />
      </div>
    );
  },
);

LiveBandwidthSparkline.displayName = 'LiveBandwidthSparkline';

function buildPipelineBarSegments(stats: PipelineStats): BarSegment[] {
  const {
    pending_count: pending,
    processing_count: processing,
    completed_count: completed,
    failed_count: failed,
  } = stats;

  if (failed > 0) {
    const queueActive = processing + pending;
    if (queueActive > 0) {
      const total = failed + queueActive;
      const failedPct = Math.max(20, (failed / total) * 100);
      const rest = 100 - failedPct;
      const procPct = (processing / queueActive) * rest;
      return [
        { key: 'failed', pct: failedPct, className: 'bg-red-500' },
        { key: 'processing', pct: procPct, className: 'bg-blue-500' },
        {
          key: 'pending',
          pct: Math.max(0, rest - procPct),
          className: 'bg-amber-500/80',
        },
      ];
    }
    const failedPct =
      completed > 0
        ? Math.min(100, Math.max(18, (failed / (failed + completed)) * 100))
        : 100;
    return [
      { key: 'failed', pct: failedPct, className: 'bg-red-500' },
      {
        key: 'completed',
        pct: Math.max(0, 100 - failedPct),
        className: 'bg-violet-500/35 dark:bg-violet-400/35',
      },
    ];
  }

  if (processing > 0 || pending > 0) {
    const queueTotal = processing + pending;
    const procPct =
      processing > 0 ? Math.max(14, (processing / queueTotal) * 100) : 0;
    return [
      { key: 'processing', pct: procPct, className: 'bg-blue-500' },
      {
        key: 'pending',
        pct: Math.max(0, 100 - procPct),
        className: 'bg-amber-500/80',
      },
    ];
  }

  if (completed > 0) {
    return [
      {
        key: 'completed',
        pct: 100,
        className: 'bg-violet-500/60 dark:bg-violet-400/60',
      },
    ];
  }

  return [];
}

function OverviewStatCard({
  title,
  icon,
  badge,
  cardClass,
  iconClass = 'bg-secondary/50 text-secondary-foreground',
  unavailable = false,
  children,
}: {
  title: ReactNode;
  icon: ReactNode;
  badge?: ReactNode;
  cardClass?: string;
  iconClass?: string;
  unavailable?: boolean;
  children?: ReactNode;
}) {
  return (
    <DecoratedCard
      hover="interactive"
      className={cn(KPI_CARD_CLASS, unavailable && 'opacity-60', cardClass)}
    >
      <CardHeader className={KPI_HEADER_CLASS}>
        <div className="flex items-center gap-2 min-w-0">
          <div
            className={cn(
              'flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ring-1 ring-inset ring-black/5 dark:ring-white/5',
              iconClass,
            )}
          >
            {icon}
          </div>
          <CardTitle className="text-xs font-medium text-muted-foreground truncate">
            {title}
          </CardTitle>
        </div>
        {badge}
      </CardHeader>
      <CardContent className="px-4 flex flex-1 flex-col gap-2.5 min-w-0">
        {unavailable ? (
          <div className="text-sm text-muted-foreground">
            <Trans>Not available</Trans>
          </div>
        ) : (
          children
        )}
      </CardContent>
    </DecoratedCard>
  );
}

function healthTone(
  status: string,
  healthyIconClass = 'bg-secondary/50 text-secondary-foreground',
) {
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
          : healthyIconClass,
    ),
    textClass: cn(
      isDegraded && 'text-yellow-600 dark:text-yellow-400',
      isUnhealthy && 'text-red-500 dark:text-red-400',
    ),
  };
}

// --- Skeleton components ---

function OverviewCardSkeleton() {
  return (
    <Card className={cn('h-full', KPI_CARD_CLASS)}>
      <CardHeader className={KPI_HEADER_CLASS}>
        <div className="flex items-center gap-2">
          <Skeleton className="size-6 rounded-md" />
          <Skeleton className="h-3.5 w-20 rounded" />
        </div>
        <Skeleton className="h-5 w-11 rounded-full" />
      </CardHeader>
      <CardContent className="px-4 flex flex-1 flex-col gap-2.5">
        <div className="flex items-baseline min-h-[30px]">
          <Skeleton className="h-7 w-24 rounded" />
        </div>
        <div className={KPI_VIZ_CLASS}>
          <Skeleton className="h-1.5 w-full rounded-full" />
        </div>
        <div className="flex items-center justify-between gap-2">
          <Skeleton className="h-3 w-28 rounded" />
          <Skeleton className="h-3 w-3 rounded" />
        </div>
      </CardContent>
    </Card>
  );
}

function RecentSessionCardSkeleton() {
  return (
    <Card className="h-full p-5 gap-4 justify-between">
      <div className="space-y-3">
        <div className="flex items-center gap-2.5">
          <Skeleton className="size-8 rounded-full shrink-0" />
          <Skeleton className="h-3.5 w-24 rounded" />
          <Skeleton className="h-3 w-12 rounded ml-auto" />
        </div>
        <Skeleton className="h-4 w-4/5 rounded" />
      </div>
      <div className="flex items-center justify-between">
        <Skeleton className="h-5 w-16 rounded-md" />
        <Skeleton className="h-3.5 w-24 rounded" />
      </div>
    </Card>
  );
}

function StreamerCardSkeleton() {
  return (
    <Card className="p-5 gap-3.5 justify-between">
      <div className="space-y-3">
        <div className="flex items-center justify-between">
          <Skeleton className="h-6 w-14 rounded-full" />
          <Skeleton className="h-6 w-6 rounded-md" />
        </div>
        <div className="flex items-center gap-3">
          <Skeleton className="h-10 w-10 rounded-full shrink-0" />
          <div className="space-y-1.5 flex-1">
            <Skeleton className="h-4 w-28 rounded" />
            <Skeleton className="h-5 w-16 rounded-md" />
          </div>
        </div>
      </div>
      <div className="flex items-center justify-between border-t border-border/40 pt-3">
        <Skeleton className="h-3.5 w-28 rounded" />
        <Skeleton className="h-3.5 w-16 rounded" />
      </div>
    </Card>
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
  const overallTone = health ? healthTone(health.status) : null;
  const overallMeta = health ? getHealthStatusMeta(health.status) : null;
  const healthButtonTitle = useMemo(() => {
    if (!health || !overallMeta) return undefined;
    const parts = [i18n._(overallMeta.label)];
    if (componentSummary.failing.length > 0) {
      parts.push(
        componentSummary.failing.length === 1 &&
          componentSummary.failing[0]?.message
          ? componentSummary.failing[0].message
          : i18n._(
              msg`${plural(componentSummary.failing.length, {
                one: '# component needs attention',
                other: '# components need attention',
              })}`,
            ),
      );
    } else {
      parts.push(
        i18n._(
          msg`Uptime ${formatLocalizedDuration(health.uptime_secs, i18n.locale)}`,
        ),
      );
      if (componentSummary.total > 0) {
        parts.push(
          i18n._(
            msg`${componentSummary.healthy}/${componentSummary.total} components`,
          ),
        );
      }
    }
    return parts.join(' · ');
  }, [health, overallMeta, componentSummary, i18n]);

  return (
    <div className="@container space-y-8">
      {/* System Overview Section */}
      <section className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 className="text-xl font-bold tracking-tight text-foreground flex items-center gap-3">
            <div className="p-2 rounded-lg bg-primary/10 text-primary">
              <Activity className="h-5 w-5" />
            </div>
            <Trans>System Overview</Trans>
          </h2>
          <div className="flex items-center gap-2">
            {healthError && !health && (
              <Button
                variant="outline"
                size="sm"
                onClick={() => void refetchHealth()}
                className="border-red-500/30 bg-red-500/5 text-red-600 dark:text-red-400 hover:bg-red-500/10 hover:text-red-600 dark:hover:text-red-400"
              >
                <RefreshCw className="mr-1.5 h-3.5 w-3.5" />
                <Trans>Health unavailable · Retry</Trans>
              </Button>
            )}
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
              className={cn(
                'transition-all duration-300',
                overallTone?.isFailing
                  ? cn(
                      overallTone.cardClass,
                      overallTone.textClass,
                      'hover:opacity-90',
                    )
                  : 'bg-card/50 backdrop-blur-md border-primary/20 hover:bg-primary/10 hover:border-primary/40',
              )}
            >
              <Link to="/system/health" title={healthButtonTitle}>
                {health && overallTone && overallMeta && (
                  <StatusDot
                    className={overallMeta.dot}
                    pulse={overallTone.isFailing}
                  />
                )}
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
              <OverviewCardSkeleton />
            ) : (
              <Link to="/system/health" className={CARD_LINK_CLASS}>
                <DiskStatusCard
                  component={diskComponent}
                  extraDiskCount={extraDiskCount}
                />
              </Link>
            )}
          </div>
        </div>
      </section>

      {/* Recent Recordings Section */}
      <section className="space-y-4">
        <div className="flex items-center justify-between gap-4">
          <h2 className="text-xl font-bold tracking-tight text-foreground flex items-center gap-3">
            <div className="p-2 rounded-lg bg-primary/10 text-primary">
              <Film className="h-5 w-5" />
            </div>
            <Trans>Recent Recordings</Trans>
          </h2>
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
                className={cn(
                  'min-w-0',
                  i >= RECENT_SESSION_DEFAULT_COUNT && RECENT_WIDE_ONLY_CLASS,
                )}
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
                  'rs-dashboard-grid-item min-w-0',
                  index >= RECENT_SESSION_DEFAULT_COUNT &&
                    RECENT_WIDE_ONLY_CLASS,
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
          <div className="rounded-xl border border-dashed border-border/60 bg-card-surface px-5 py-4 text-sm text-muted-foreground">
            <Trans>Completed recordings will appear here.</Trans>
          </div>
        )}
      </section>

      {/* Active Recordings Section */}
      <section className="space-y-4">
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
            <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-dashed border-border/60 bg-card-surface px-5 py-4">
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
        useShallow((state) => ({
          activeCount: state.viewsById.size,
          queuedCount: state.queuedByStreamer.size,
          totalSpeedBytesPerSec: sumActiveDownloadSpeed(state.viewsById),
        })),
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

    const statusMeta = getHealthStatusMeta(
      downloadMgrComponent?.status ?? 'healthy',
    );
    const tone = healthTone(
      downloadMgrComponent?.status ?? 'healthy',
      KPI_ICON_TONES.bandwidth,
    );
    const isDegradedOrUnhealthy = tone.isFailing;
    const speedParts = formatSpeedParts(totalSpeedBytesPerSec, {
      fixedDecimals: true,
    });
    const uploadSpeedText =
      uploadSpeedBytesPerSec > 0
        ? formatSpeed(uploadSpeedBytesPerSec, { fixedDecimals: true })
        : null;

    const pill = isDegradedOrUnhealthy ? (
      <KpiStatusPill
        tone={tone.isUnhealthy ? 'red' : 'amber'}
        dotClass={statusMeta.dot}
      >
        {i18n._(statusMeta.label)}
      </KpiStatusPill>
    ) : queuedCount > 0 ? (
      <KpiStatusPill tone="amber" dotClass="bg-amber-500">
        {i18n._(msg`${queuedCount} queued`)}
      </KpiStatusPill>
    ) : activeCount > 0 ? (
      <KpiStatusPill tone="emerald" dotClass="bg-emerald-500" pulse>
        <Trans context="kpi-status">Active</Trans>
      </KpiStatusPill>
    ) : (
      <KpiStatusPill tone="neutral">
        <Trans context="kpi-status">Idle</Trans>
      </KpiStatusPill>
    );

    const sparkToneClass = tone.isUnhealthy
      ? 'text-red-500'
      : tone.isDegraded
        ? 'text-yellow-500'
        : 'text-emerald-500';
    const sparkDotClass = tone.isUnhealthy
      ? 'bg-red-500'
      : tone.isDegraded
        ? 'bg-yellow-500'
        : 'bg-emerald-500';

    return (
      <Link
        to={isDegradedOrUnhealthy ? '/system/health' : '/streamers'}
        search={isDegradedOrUnhealthy ? undefined : { state: 'LIVE' }}
        className={CARD_LINK_CLASS}
      >
        <OverviewStatCard
          title={<Trans>Live Bandwidth</Trans>}
          icon={<Download className="h-3.5 w-3.5" />}
          badge={pill}
          cardClass={tone.cardClass}
          iconClass={tone.iconClass}
        >
          <div className="flex items-baseline gap-1.5 min-h-[30px] min-w-0">
            <span
              className={cn(
                KPI_HERO_NUM_CLASS,
                isDegradedOrUnhealthy
                  ? tone.textClass
                  : activeCount > 0
                    ? 'text-foreground'
                    : 'text-muted-foreground',
              )}
            >
              {activeCount > 0 ? speedParts.value : '0'}
            </span>
            <span className={KPI_HERO_UNIT_CLASS}>
              {activeCount > 0 ? speedParts.unit : 'B/s'}
            </span>
          </div>

          <LiveBandwidthSparkline
            active={activeCount > 0}
            toneClass={sparkToneClass}
            dotClass={sparkDotClass}
          />

          <div className={KPI_FOOTER_CLASS}>
            {isDegradedOrUnhealthy && downloadMgrComponent?.message ? (
              <span
                className={cn('truncate min-w-0', tone.textClass)}
                title={downloadMgrComponent.message}
              >
                {downloadMgrComponent.message}
              </span>
            ) : (
              <span className="truncate min-w-0">
                {activeCount > 0 ? (
                  i18n._(
                    msg`${plural(activeCount, {
                      one: '# active download',
                      other: '# active downloads',
                    })}`,
                  )
                ) : queuedCount > 0 ? (
                  <span className="text-amber-600 dark:text-amber-400 font-medium">
                    {i18n._(msg`${queuedCount} queued`)}
                  </span>
                ) : (
                  <Trans>No active downloads</Trans>
                )}
              </span>
            )}

            <span className="inline-flex items-center gap-1.5 shrink-0">
              {activeUploads > 0 && (
                <span className="inline-flex items-center gap-1 text-muted-foreground/80">
                  <CloudUpload className="h-3 w-3 shrink-0" />
                  <span>
                    {uploadSpeedText ??
                      i18n._(
                        msg`${plural(activeUploads, {
                          one: '# active upload',
                          other: '# active uploads',
                        })}`,
                      )}
                  </span>
                </span>
              )}
              <ChevronRight className={KPI_CHEVRON_CLASS} />
            </span>
          </div>
        </OverviewStatCard>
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
      return <OverviewCardSkeleton />;
    }

    if (!summary) {
      return (
        <Link to="/streamers" className={CARD_LINK_CLASS}>
          <OverviewStatCard
            title={<Trans>Monitored Streamers</Trans>}
            icon={<Users className="h-3.5 w-3.5" />}
            unavailable
          />
        </Link>
      );
    }

    const monitoredCount = Math.max(0, summary.total - summary.disabled);
    const attentionCount = summary.error + summary.exceptional;
    const hasAttention = attentionCount > 0;
    const tone = healthTone(
      hasAttention ? 'degraded' : 'healthy',
      KPI_ICON_TONES.streamers,
    );
    const search =
      summary.error > 0 && summary.exceptional === 0
        ? { state: 'ERROR' }
        : summary.exceptional > 0 && summary.error === 0
          ? { exceptional: [...EXCEPTIONAL_STREAMER_STATES] }
          : undefined;

    const pill =
      summary.live > 0 ? (
        <KpiStatusPill tone="red" dotClass="bg-red-500" pulse>
          <Trans context="kpi-status">LIVE</Trans>
        </KpiStatusPill>
      ) : hasAttention ? (
        <KpiStatusPill tone="amber" dotClass="bg-amber-500">
          <Trans context="kpi-status">Attention</Trans>
        </KpiStatusPill>
      ) : undefined;

    return (
      <Link to="/streamers" search={search} className={CARD_LINK_CLASS}>
        <OverviewStatCard
          title={<Trans>Monitored Streamers</Trans>}
          icon={<Users className="h-3.5 w-3.5" />}
          badge={pill}
          cardClass={tone.cardClass}
          iconClass={tone.iconClass}
        >
          <div className="flex items-center justify-between gap-3 min-h-[64px] min-w-0">
            <div className="flex items-baseline gap-1.5 min-w-0">
              <span
                className={cn(
                  KPI_HERO_NUM_CLASS,
                  summary.live > 0
                    ? 'text-foreground'
                    : 'text-muted-foreground',
                )}
              >
                {summary.total > 0 ? summary.live : '0'}
              </span>
              <span className={KPI_HERO_UNIT_CLASS}>
                {summary.total > 0 ? (
                  <Trans context="kpi-unit">live</Trans>
                ) : (
                  <Trans>No streamers</Trans>
                )}
              </span>
            </div>

            {summary.total > 0 && (
              <div className="flex items-center gap-3.5 border-l border-border/70 pl-3.5 shrink-0">
                <div className="flex flex-col items-end gap-0.5">
                  <span className="text-[15px] font-bold leading-none tabular-nums text-foreground">
                    {monitoredCount}
                  </span>
                  <span className="text-[10.5px] leading-none text-muted-foreground">
                    <Trans context="kpi-chip">monitored</Trans>
                  </span>
                </div>
                {summary.disabled > 0 && (
                  <div className="flex flex-col items-end gap-0.5">
                    <span className="text-[15px] font-bold leading-none tabular-nums text-muted-foreground">
                      {summary.disabled}
                    </span>
                    <span className="text-[10.5px] leading-none text-muted-foreground">
                      <Trans context="kpi-chip">disabled</Trans>
                    </span>
                  </div>
                )}
              </div>
            )}
          </div>

          <div className={KPI_FOOTER_CLASS}>
            {summary.total > 0 ? (
              <span
                className={cn(
                  'truncate min-w-0',
                  hasAttention &&
                    'font-medium text-amber-600 dark:text-amber-400',
                )}
              >
                {hasAttention
                  ? i18n._(
                      msg`${plural(attentionCount, {
                        one: '# needs attention',
                        other: '# need attention',
                      })}`,
                    )
                  : i18n._(
                      msg`${plural(summary.total, {
                        one: '# streamer total',
                        other: '# streamers total',
                      })}`,
                    )}
              </span>
            ) : (
              <span className="truncate min-w-0">
                <Trans>Add a streamer to start</Trans>
              </span>
            )}
            <ChevronRight className={KPI_CHEVRON_CLASS} />
          </div>
        </OverviewStatCard>
      </Link>
    );
  },
);

MonitoredStreamersCard.displayName = 'MonitoredStreamersCard';

const DiskStatusCard = memo(
  ({
    component,
    extraDiskCount,
  }: {
    component: ComponentHealth | undefined;
    extraDiskCount: number;
  }) => {
    const { i18n } = useLingui();

    if (!component) {
      return (
        <OverviewStatCard
          title={<Trans>Disk</Trans>}
          icon={<HardDrive className="h-3.5 w-3.5" />}
          unavailable
        />
      );
    }

    const statusMeta = getHealthStatusMeta(component.status);
    const tone = healthTone(component.status, KPI_ICON_TONES.disk);
    const disk = component.disk;
    const freeParts = disk ? formatBytesParts(disk.available_bytes) : null;
    const totalFormatted = disk ? formatBytes(disk.total_bytes) : null;
    const usedPercent = disk
      ? Math.min(100, Math.max(0, disk.used_percent))
      : undefined;
    const pathCaption = disk
      ? `${disk.path}${extraDiskCount > 0 ? ` (+${extraDiskCount})` : ''}`
      : undefined;

    const pillTone: KpiPillTone = tone.isUnhealthy
      ? 'red'
      : tone.isDegraded
        ? 'amber'
        : 'emerald';

    const pill = (
      <KpiStatusPill
        tone={pillTone}
        className={disk ? 'font-mono' : 'capitalize'}
      >
        {disk ? `${disk.used_percent.toFixed(0)}%` : i18n._(statusMeta.label)}
      </KpiStatusPill>
    );

    return (
      <OverviewStatCard
        title={<Trans>Disk</Trans>}
        icon={<HardDrive className="h-3.5 w-3.5" />}
        badge={pill}
        cardClass={tone.cardClass}
        iconClass={tone.iconClass}
      >
        <div className="flex items-baseline justify-between gap-2 min-h-[30px] min-w-0">
          {freeParts ? (
            <div className="flex items-baseline gap-1.5 min-w-0">
              <span className={cn(KPI_HERO_NUM_CLASS, tone.textClass)}>
                {freeParts.value}
              </span>
              <span className={KPI_HERO_UNIT_CLASS}>
                {i18n._(msg`${freeParts.unit} free`)}
              </span>
            </div>
          ) : (
            <span
              className={cn(
                'text-xl font-bold capitalize tracking-tight truncate',
                tone.textClass,
              )}
            >
              {i18n._(statusMeta.label)}
            </span>
          )}
        </div>

        <div className={KPI_VIZ_CLASS}>
          {usedPercent !== undefined ? (
            <Progress
              value={usedPercent}
              className="h-1.5 bg-foreground/[0.08] dark:bg-foreground/12"
              indicatorClassName={
                tone.isFailing ? statusMeta.dot : 'bg-emerald-500'
              }
            />
          ) : (
            <div className="h-px w-full rounded-full bg-border" />
          )}
        </div>

        <div className={KPI_FOOTER_CLASS}>
          {tone.isFailing && component.message && !freeParts ? (
            <span
              className={cn('truncate min-w-0', tone.textClass)}
              title={component.message}
            >
              {component.message}
            </span>
          ) : pathCaption && disk ? (
            <DiskRunwayCaption
              baseCaption={pathCaption}
              tooltipSuffix={totalFormatted ?? undefined}
              availableBytes={disk.available_bytes}
              usedPercent={disk.used_percent}
            />
          ) : (
            <span />
          )}

          <ChevronRight className={KPI_CHEVRON_CLASS} />
        </div>
      </OverviewStatCard>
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
    tooltipSuffix,
    availableBytes,
    usedPercent,
  }: {
    baseCaption: string;
    tooltipSuffix?: string;
    availableBytes: number;
    usedPercent: number;
  }) => {
    const { i18n } = useLingui();
    const roundedRunwaySecs = useDownloadStore((state) => {
      if (availableBytes <= 0 || state.viewsById.size === 0) return null;
      const speed = sumActiveDownloadSpeed(state.viewsById);
      if (speed < MIN_RUNWAY_SPEED_BYTES) return null;
      const secs = Math.floor(availableBytes / speed);
      if (secs <= 0 || secs >= MAX_URGENT_RUNWAY_SECS) return null;
      return roundRunwaySecs(secs);
    });

    const showRunway = roundedRunwaySecs !== null;
    const isLowRunway = showRunway && roundedRunwaySecs < LOW_RUNWAY_WARN_SECS;

    const text = showRunway
      ? i18n._(
          msg`${usedPercent.toFixed(0)}% · ~${formatLocalizedDuration(roundedRunwaySecs, i18n.locale)} left`,
        )
      : baseCaption;

    const tooltip = [baseCaption, tooltipSuffix, showRunway ? text : null]
      .filter(Boolean)
      .join(' · ');

    return (
      <span
        className={cn(
          'truncate min-w-0 tabular-nums',
          !showRunway && 'font-mono',
          isLowRunway
            ? 'font-medium text-amber-600 dark:text-amber-400'
            : 'text-muted-foreground',
        )}
        title={tooltip}
      >
        {text}
      </span>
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
      return <OverviewCardSkeleton />;
    }

    if (!stats) {
      return (
        <Link to="/pipeline/jobs" className={CARD_LINK_CLASS}>
          <OverviewStatCard
            title={<Trans>Pipeline</Trans>}
            icon={<Workflow className="h-3.5 w-3.5" />}
            unavailable
          />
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
    const tone = healthTone(
      hasFailed ? 'unhealthy' : 'healthy',
      KPI_ICON_TONES.pipeline,
    );

    const search = hasFailed
      ? { status: 'FAILED' as const }
      : isActive
        ? { status: 'PROCESSING' as const }
        : isQueuedOnly
          ? { status: 'PENDING' as const }
          : undefined;

    const pill = hasFailed ? (
      <KpiStatusPill tone="red" dotClass="bg-red-500">
        <Trans context="kpi-status">Failed</Trans>
      </KpiStatusPill>
    ) : isActive ? (
      <KpiStatusPill tone="blue" dotClass="bg-blue-500" pulse>
        <Trans context="kpi-status">Running</Trans>
      </KpiStatusPill>
    ) : isQueuedOnly ? (
      <KpiStatusPill tone="amber" dotClass="bg-amber-500">
        <Trans context="kpi-status">Queued</Trans>
      </KpiStatusPill>
    ) : (
      <KpiStatusPill tone="emerald" dotClass="bg-emerald-500">
        <Trans context="kpi-status">Idle</Trans>
      </KpiStatusPill>
    );

    const barSegments = buildPipelineBarSegments(stats);
    const heroCount = hasFailed
      ? failed
      : isActive
        ? processing
        : isQueuedOnly
          ? pending
          : completed;

    return (
      <Link to="/pipeline/jobs" search={search} className={CARD_LINK_CLASS}>
        <OverviewStatCard
          title={<Trans>Pipeline</Trans>}
          icon={<Workflow className="h-3.5 w-3.5" />}
          badge={pill}
          cardClass={tone.cardClass}
          iconClass={tone.iconClass}
        >
          <div className="flex items-baseline gap-1.5 min-h-[30px] min-w-0">
            <span
              className={cn(
                KPI_HERO_NUM_CLASS,
                hasFailed
                  ? tone.textClass
                  : heroCount > 0
                    ? 'text-foreground'
                    : 'text-muted-foreground',
              )}
            >
              {heroCount}
            </span>
            <span className={KPI_HERO_UNIT_CLASS}>
              {hasFailed ? (
                <Trans context="kpi-unit">failed</Trans>
              ) : isActive ? (
                <Trans context="kpi-unit">processing</Trans>
              ) : isQueuedOnly ? (
                <Trans context="kpi-unit">pending</Trans>
              ) : (
                <Trans context="kpi-unit">completed</Trans>
              )}
            </span>
          </div>

          <KpiSegmentedBar segments={barSegments} />

          <div className={KPI_FOOTER_CLASS}>
            <span className="truncate min-w-0">
              {hasFailed ? (
                processing > 0 || pending > 0 ? (
                  i18n._(msg`${processing} processing · ${pending} pending`)
                ) : (
                  i18n._(msg`${completed} completed`)
                )
              ) : isActive ? (
                pending > 0 ? (
                  i18n._(msg`${pending} pending · ${completed} completed`)
                ) : (
                  i18n._(msg`${completed} completed`)
                )
              ) : isQueuedOnly ? (
                i18n._(msg`${completed} completed`)
              ) : stats.avg_duration_secs != null &&
                stats.avg_duration_secs > 0 ? (
                <Trans>
                  Avg.{' '}
                  {formatLocalizedDuration(
                    stats.avg_duration_secs,
                    i18n.locale,
                  )}
                </Trans>
              ) : null}
            </span>

            <ChevronRight className={KPI_CHEVRON_CLASS} />
          </div>
        </OverviewStatCard>
      </Link>
    );
  },
);

PipelineStatusCard.displayName = 'PipelineStatusCard';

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
        ? formatTimecode(session.duration_secs)
        : null;
    const secondaryMetric =
      session.danmu_count != null && session.danmu_count > 0
        ? i18n._(
            msg`${formatCompactNumber(session.danmu_count, i18n.locale)} danmaku`,
          )
        : session.output_count > 0
          ? i18n._(
              msg`${plural(session.output_count, {
                one: '# file',
                other: '# files',
              })}`,
            )
          : null;

    return (
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: session.id }}
        className={CARD_LINK_CLASS}
      >
        <DecoratedCard
          hover="interactive"
          className="p-5 gap-4 justify-between"
        >
          <div className="space-y-3 min-w-0">
            <div className="flex items-center gap-2.5 min-w-0">
              <StreamerAvatar
                src={session.streamer_avatar}
                name={session.streamer_name}
                className="size-8 shrink-0 border border-border/60"
                fallbackClassName="text-xs font-semibold"
              />
              <span
                className="text-sm font-semibold leading-tight text-foreground truncate min-w-0 flex-1"
                title={session.streamer_name}
              >
                {session.streamer_name}
              </span>
              <span className="text-xs text-muted-foreground/80 tabular-nums shrink-0">
                {mounted ? formatShortRelativeTime(endedAt, i18n.locale) : '-'}
              </span>
            </div>

            <div className="flex items-center justify-between gap-3 min-w-0">
              <p
                className={cn(
                  'text-sm leading-snug text-foreground/80 group-hover/card:text-primary transition-colors min-w-0 flex-1',
                  showThumbnail ? 'line-clamp-2 wrap-break-word' : 'truncate',
                )}
                title={session.title || undefined}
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
                  className="w-16 aspect-video rounded-md object-cover border border-border/50 bg-muted shrink-0"
                />
              )}
            </div>
          </div>

          <div className="flex items-center justify-between gap-2 text-xs text-muted-foreground tabular-nums min-w-0">
            {durationClock && (
              <span className="inline-flex items-center rounded-md bg-secondary/80 px-2 py-0.5 font-mono text-xs font-medium text-foreground/85 shrink-0">
                {durationClock}
              </span>
            )}
            <span className="truncate ml-auto">
              {formatBytes(session.total_size_bytes)}
              {secondaryMetric ? ` · ${secondaryMetric}` : null}
            </span>
          </div>
        </DecoratedCard>
      </Link>
    );
  },
);

RecentSessionCard.displayName = 'RecentSessionCard';
