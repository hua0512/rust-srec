import {
  type ReactNode,
  memo,
  useCallback,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { MessageDescriptor } from '@lingui/core';
import { useLingui } from '@lingui/react';
import { Plural, Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { motion } from 'motion/react';
import {
  Activity,
  ChevronDown,
  ChevronUp,
  Clock,
  Flame,
  Gift,
  Hash,
  MessageCircleMore,
  Play,
  RotateCcw,
  Users,
  UsersRound,
} from 'lucide-react';
import {
  Area,
  AreaChart,
  Bar,
  BarChart,
  Brush,
  CartesianGrid,
  ReferenceDot,
  ReferenceLine,
  XAxis,
  YAxis,
  type YAxisTickContentProps,
} from 'recharts';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { containerVariants, itemVariants } from '@/lib/animation';
import { StatTile } from '@/components/shared/stat-tile';

import type {
  DanmuHighlight,
  DanmuHighlightKind,
  DanmuPhraseCount,
  SessionDanmuStatistics,
} from '@/api/schemas';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import {
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from '@/components/ui/chart';
import { Skeleton } from '@/components/ui/skeleton';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { STAT_GRID } from '@/lib/grid';
import { formatDate } from '@/lib/datetime';
import { formatTimecode } from '@/lib/format';

// ---------------------------------------------------------------------------
// Module-level constants – never recreated
// ---------------------------------------------------------------------------

const MAX_CHART_POINTS = 150;
// Talkers shown before expanding; the expanded list is scrolled rather than
// grown, since the backend returns up to 100 and a bar per row would otherwise
// make a chart thousands of pixels tall.
const TOP_TALKERS_COLLAPSED = 6;
const EXPANDED_TALKERS_MAX_HEIGHT = 320;
const TOP_PHRASES_COLLAPSED = 12;
const HIGHLIGHTS_MAX_HEIGHT = 360;
// Fallback bucket width for statistics stored before the backend reported it.
const ASSUMED_BUCKET_SECS = 10;
// Cap on synthesised zero buckets, so a long silence cannot generate an
// unbounded number of points before downsampling.
const MAX_GAP_FILL_POINTS = 2000;
const AREA_MARGIN = { top: 8, right: 8, left: 0, bottom: 8 } as const;
const BAR_MARGIN = { top: 4, right: 8, left: 0, bottom: 4 } as const;
const BAR_RADIUS_H: [number, number, number, number] = [0, 4, 4, 0];
const RANK_TICK_MARGIN = 8;
const ACTIVE_DOT = { r: 4, strokeWidth: 0 };
const CURSOR_STYLE = {
  stroke: 'var(--color-count)',
  strokeWidth: 1,
  strokeDasharray: '4 4',
};

interface TimelineChartPoint {
  ts: number;
  label: string;
  count: number;
  highlight?: DanmuHighlight;
}

interface ChartHighlightMarker {
  highlight: DanmuHighlight;
  point: TimelineChartPoint;
}

type HighlightSort = 'timeline' | 'intensity';

function highlightDotColor(kind: DanmuHighlightKind): string {
  return kind === 'chat' ? 'var(--chart-3)' : 'var(--chart-4)';
}

function compareHighlightStrength(
  a: DanmuHighlight,
  b: DanmuHighlight,
): number {
  return (
    b.peak_rate_per_min - a.peak_rate_per_min ||
    b.gift_count - a.gift_count ||
    b.message_count - a.message_count ||
    a.peak_ts - b.peak_ts
  );
}

/**
 * Find the chart point representing a highlight peak. Prefers the highest-rate
 * point inside `[start_ts, end_ts]` so the dot sits on the visible crest, then
 * falls back to the closest timestamp when downsampling skips inside the span.
 */
function findHighlightChartPoint(
  points: readonly TimelineChartPoint[],
  highlight: DanmuHighlight,
): TimelineChartPoint | null {
  if (points.length === 0) return null;

  let bestInSpan: TimelineChartPoint | null = null;
  let bestInSpanDist = Infinity;
  let nearest: TimelineChartPoint = points[0];
  let nearestDist = Math.abs(points[0].ts - highlight.peak_ts);

  for (const point of points) {
    const dist = Math.abs(point.ts - highlight.peak_ts);
    if (dist < nearestDist) {
      nearest = point;
      nearestDist = dist;
    }

    if (point.ts >= highlight.start_ts && point.ts <= highlight.end_ts) {
      if (
        bestInSpan === null ||
        point.count > bestInSpan.count ||
        (point.count === bestInSpan.count && dist < bestInSpanDist)
      ) {
        bestInSpan = point;
        bestInSpanDist = dist;
      }
    }
  }

  return bestInSpan ?? nearest;
}

// Currencies viewers pay for gifts with, by the name the backend gives them.
const SPENT_LABELS: Record<string, MessageDescriptor> = {
  bilibili_gold: msg`Spent (CNY)`,
  douyin_diamond: msg({ message: 'Spent (diamonds)', context: 'Douyin' }),
  douyu_fin_cent: msg`Spent (fins)`,
  huya_coin_cent: msg({ message: 'Spent (coins)', context: 'Huya' }),
  redbook_coin: msg({ message: 'Spent (coins)', context: 'Redbook' }),
  tiktok_coin: msg`Spent (coins)`,
  bigo_diamond: msg({ message: 'Spent (diamonds)', context: 'Bigo' }),
  twitch_bit: msg`Spent (Bits)`,
  soop_balloon: msg`Spent (balloons)`,
};

/** The amount to show under the `SPENT_LABELS` entry of the currency. */
function spentAmount(spent: { coins: number; coin: string }): number {
  switch (spent.coin) {
    // Bilibili sells 1000 gold for a yuan and shows viewers prices in yuan.
    case 'bilibili_gold':
      return spent.coins / 1000;
    case 'douyu_fin_cent':
    case 'huya_coin_cent':
      return spent.coins / 100;
    default:
      return spent.coins;
  }
}

interface RankPayload {
  error?: number;
  /** Gifts behind a ranked amount of money. */
  gift_items?: number;
}

// Ranked counts come from a bounded heavy-hitter structure: an entry that was
// evicted and readmitted carries an overestimate bound in `error`, so its
// numbers are shown as approximate rather than implying they are exact.
function rankTooltip(locale: string) {
  return (
    <ChartTooltipContent
      indicator="dot"
      className="max-w-[min(20rem,calc(100vw-2rem))] [overflow-wrap:anywhere]"
      formatter={(value, _name, item) => {
        const entry = (item.payload ?? {}) as RankPayload;
        const approx = entry.error ? '≈' : '';
        const formatted = `${approx}${Number(value).toLocaleString(locale)}`;
        // A Bit or a balloon is a gift itself, so both numbers are the same.
        if (entry.gift_items == null || entry.gift_items === Number(value)) {
          return formatted;
        }
        return (
          <>
            {formatted}
            <span className="font-normal text-muted-foreground">
              {' · '}
              {approx}
              <Plural value={entry.gift_items} one="# gift" other="# gifts" />
            </span>
          </>
        );
      }}
    />
  );
}

interface TimelineTooltipContentProps {
  active?: boolean;
  payload?: Array<{
    value?: string | number;
    payload?: TimelineChartPoint;
  }>;
  locale: string;
  sessionStartMs: number | null;
  canSeekToTimestamp?: (timestampMs: number) => boolean;
}

function TimelineTooltipContent({
  active,
  payload,
  locale,
  sessionStartMs,
  canSeekToTimestamp,
}: TimelineTooltipContentProps) {
  const { i18n } = useLingui();

  if (!active || !payload || payload.length === 0) {
    return null;
  }

  const point = payload[0]?.payload;
  if (!point) return null;

  const timeText = formatDate(locale, new Date(point.ts), {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
  const relativeText =
    sessionStartMs !== null
      ? `+${formatTimecode(Math.max(0, (point.ts - sessionStartMs) / 1000), {
          alwaysShowHours: true,
        })}`
      : null;
  const highlight = point.highlight;
  const seekable =
    highlight !== undefined && Boolean(canSeekToTimestamp?.(highlight.peak_ts));
  const multiplier =
    highlight &&
    highlight.baseline_rate_per_min > 0 &&
    highlight.peak_rate_per_min > 0
      ? (highlight.peak_rate_per_min / highlight.baseline_rate_per_min).toFixed(
          1,
        )
      : null;
  const peakRateFormatted = highlight
    ? highlight.peak_rate_per_min.toLocaleString(locale)
    : '';

  return (
    <div className="grid min-w-[10rem] max-w-[min(22rem,calc(100vw-2rem))] items-start gap-1.5 rounded-lg border border-border/50 bg-background/95 px-2.5 py-2 text-xs shadow-xl backdrop-blur-sm">
      <div className="flex items-center justify-between gap-3">
        <span className="font-mono font-medium tabular-nums text-foreground">
          {timeText}
        </span>
        {relativeText && (
          <span className="font-mono text-[11px] tabular-nums text-muted-foreground">
            {relativeText}
          </span>
        )}
      </div>

      <div className="flex items-center justify-between gap-3">
        <div className="flex items-center gap-1.5">
          <div
            className="h-0.5 w-3"
            style={{ backgroundColor: 'var(--color-count)' }}
          />
          <span className="text-muted-foreground">
            <Trans>Messages/min</Trans>
          </span>
        </div>
        <span className="font-mono font-medium tabular-nums text-foreground">
          {point.count.toLocaleString(locale)}
        </span>
      </div>

      {highlight && (
        <div className="mt-0.5 space-y-1.5 border-t border-border/50 pt-1.5">
          <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
            <span
              className="h-2 w-2 shrink-0 rounded-full"
              style={{ backgroundColor: highlightDotColor(highlight.kind) }}
            />
            {highlight.peak_rate_per_min > 0 && (
              <span className="font-mono font-medium tabular-nums text-foreground">
                {i18n._(msg`${peakRateFormatted}/min`)}
              </span>
            )}
            {multiplier && (
              <span className="rounded bg-amber-500/15 px-1 py-0.5 font-mono text-[10px] font-semibold tabular-nums text-amber-700 dark:text-amber-300">
                {multiplier}×
              </span>
            )}
            {(highlight.kind === 'gift' || highlight.kind === 'mixed') &&
              highlight.gift_count > 0 && (
                <span className="inline-flex items-center gap-0.5 rounded bg-pink-500/15 px-1 py-0.5 text-[10px] font-medium text-pink-700 dark:text-pink-300">
                  <Gift className="h-2.5 w-2.5 shrink-0" />
                  <Plural
                    value={highlight.gift_count}
                    one="# gift"
                    other="# gifts"
                  />
                </span>
              )}
          </div>

          {highlight.top_phrases.length > 0 ? (
            <div className="flex flex-wrap gap-1">
              {highlight.top_phrases.slice(0, 3).map((phrase) => (
                <span
                  key={phrase.text}
                  className="inline-flex max-w-full min-w-0 items-center gap-1 rounded border border-border/60 bg-muted/50 px-1.5 py-0.5 text-[11px]"
                >
                  <span className="truncate text-foreground">
                    {phrase.text}
                  </span>
                  <span className="shrink-0 font-mono text-[10px] tabular-nums text-muted-foreground">
                    ×{phrase.count.toLocaleString(locale)}
                  </span>
                </span>
              ))}
            </div>
          ) : highlight.sample_messages.length > 0 ? (
            <div className="space-y-0.5 min-w-0">
              {highlight.sample_messages.slice(0, 2).map((sample, index) => (
                <p
                  key={index}
                  className="truncate text-[11px] text-muted-foreground"
                >
                  “{sample}”
                </p>
              ))}
            </div>
          ) : null}

          {seekable && (
            <p className="flex items-center gap-1 text-[10px] text-muted-foreground">
              <Play className="h-2.5 w-2.5 shrink-0 fill-current" />
              <Trans>Click marker to jump to moment</Trans>
            </p>
          )}
        </div>
      )}
    </div>
  );
}

function HighlightDotShape({
  cx,
  cy,
  fill,
  r = 5,
  seekable,
  onSelect,
}: {
  cx?: number;
  cy?: number;
  fill?: string;
  r?: number;
  seekable: boolean;
  onSelect?: () => void;
}) {
  if (typeof cx !== 'number' || typeof cy !== 'number') {
    return <g />;
  }

  return (
    <g
      className={cn(
        'group/peak-dot',
        seekable ? 'cursor-pointer' : 'cursor-default',
      )}
      onClick={
        seekable && onSelect
          ? (event) => {
              event.stopPropagation();
              onSelect();
            }
          : undefined
      }
    >
      <circle
        cx={cx}
        cy={cy}
        r={r + 4}
        fill={fill}
        className="opacity-20 transition-opacity duration-150 group-hover/peak-dot:opacity-45"
      />
      <circle
        cx={cx}
        cy={cy}
        r={r}
        fill={fill}
        stroke="var(--background)"
        strokeWidth={2}
      />
    </g>
  );
}

/**
 * Insert zero-count buckets for gaps in the timeline.
 *
 * The backend only emits a bucket when a message lands in it, so a silent
 * stretch is absent rather than zero. Without filling, the chart draws a
 * straight line across the silence and an average taken over the points
 * present overstates the real rate.
 */
function fillGaps(
  points: { ts: number; count: number }[],
  bucketSecs: number,
): { ts: number; count: number }[] {
  if (points.length < 2 || bucketSecs <= 0) return points;

  const stepMs = bucketSecs * 1000;
  const filled: { ts: number; count: number }[] = [points[0]];
  let synthesised = 0;

  for (let i = 1; i < points.length; i++) {
    const previous = points[i - 1];
    const current = points[i];
    for (
      let ts = previous.ts + stepMs;
      ts < current.ts && synthesised < MAX_GAP_FILL_POINTS;
      ts += stepMs
    ) {
      filled.push({ ts, count: 0 });
      synthesised++;
    }
    filled.push(current);
  }

  return filled;
}

/**
 * Peak-preserving downsample: divides data into equal-sized buckets and keeps
 * the point with the highest count in each bucket. This retains visual spikes
 * while dramatically reducing SVG path complexity for brush interactions.
 */
function downsampleTimeseries<T extends { count: number }>(
  data: T[],
  maxPoints: number,
): T[] {
  if (data.length <= maxPoints) return data;

  const bucketSize = data.length / maxPoints;
  const result: T[] = [data[0]];

  for (let i = 1; i < maxPoints - 1; i++) {
    const start = Math.floor(i * bucketSize);
    const end = Math.min(Math.floor((i + 1) * bucketSize), data.length);
    let best = data[start];
    for (let j = start + 1; j < end; j++) {
      if (data[j].count > best.count) best = data[j];
    }
    result.push(best);
  }

  result.push(data[data.length - 1]);
  return result;
}

// ---------------------------------------------------------------------------
// PanelShell
// ---------------------------------------------------------------------------

function PanelShell({ children }: { children: ReactNode }) {
  return (
    <Card className="relative overflow-hidden">
      <div className="absolute top-0 right-0 w-40 h-40 bg-primary/5 rounded-full blur-3xl -mr-12 -mt-12 pointer-events-none" />
      <CardHeader className="pb-3">
        <CardTitle className="text-lg font-semibold flex items-center gap-2">
          <Activity className="h-5 w-5 text-chart-1" />
          <Trans>Chat Statistics</Trans>
        </CardTitle>
      </CardHeader>
      {children}
    </Card>
  );
}

// ---------------------------------------------------------------------------
// Public entry – handles loading / error / unavailable without any hooks
// ---------------------------------------------------------------------------

interface DanmuStatsPanelProps {
  stats: SessionDanmuStatistics | undefined;
  sessionStartTime?: string | null;
  isLoading: boolean;
  isError: boolean;
  isUnavailable: boolean;
  onRetry: () => void;
  onSeekToTimestamp?: (timestampMs: number) => void;
  canSeekToTimestamp?: (timestampMs: number) => boolean;
}

export function DanmuStatsPanel({
  stats,
  sessionStartTime,
  isLoading,
  isError,
  isUnavailable,
  onRetry,
  onSeekToTimestamp,
  canSeekToTimestamp,
}: DanmuStatsPanelProps) {
  if (isLoading) {
    return (
      <PanelShell>
        <CardContent className="space-y-4">
          <div className={cn(STAT_GRID, 'gap-3')}>
            <Skeleton className="h-20 rounded-xl" />
            <Skeleton className="h-20 rounded-xl" />
            <Skeleton className="h-20 rounded-xl" />
            <Skeleton className="h-20 rounded-xl" />
          </div>
          <Skeleton className="h-56 rounded-xl" />
          <div className="grid grid-cols-1 gap-3 @2xl:grid-cols-2">
            <Skeleton className="h-44 rounded-xl" />
            <Skeleton className="h-44 rounded-xl" />
          </div>
        </CardContent>
      </PanelShell>
    );
  }

  if (isUnavailable) {
    return (
      <PanelShell>
        <CardContent className="text-sm text-muted-foreground">
          <Trans>Chat statistics are not available for this recording.</Trans>
        </CardContent>
      </PanelShell>
    );
  }

  if (isError || !stats) {
    return (
      <PanelShell>
        <CardContent className="space-y-3">
          <p className="text-sm text-muted-foreground">
            <Trans>Failed to load chat statistics.</Trans>
          </p>
          <Button type="button" variant="outline" size="sm" onClick={onRetry}>
            <RotateCcw className="mr-2 h-4 w-4" />
            <Trans>Retry</Trans>
          </Button>
        </CardContent>
      </PanelShell>
    );
  }

  // Only mount the heavy inner component when we actually have data
  return (
    <DanmuStatsPanelInner
      stats={stats}
      sessionStartTime={sessionStartTime}
      onSeekToTimestamp={onSeekToTimestamp}
      canSeekToTimestamp={canSeekToTimestamp}
    />
  );
}

// ---------------------------------------------------------------------------
// Inner – only mounted when `stats` is defined; all hooks live here
// ---------------------------------------------------------------------------

function DanmuStatsPanelInner({
  stats,
  sessionStartTime,
  onSeekToTimestamp,
  canSeekToTimestamp,
}: {
  stats: SessionDanmuStatistics;
  sessionStartTime?: string | null;
  onSeekToTimestamp?: (timestampMs: number) => void;
  canSeekToTimestamp?: (timestampMs: number) => boolean;
}) {
  const { i18n } = useLingui();
  const locale = i18n.locale;
  const prefersReducedMotion = usePrefersReducedMotion();
  const shouldAnimate = !prefersReducedMotion;

  const hasBrushed = useRef(false);
  const onBrushChange = useCallback(() => {
    hasBrushed.current = true;
  }, []);

  const sessionStartMs = useMemo(() => {
    const fromSession = sessionStartTime ? Date.parse(sessionStartTime) : NaN;
    if (Number.isFinite(fromSession)) return fromSession;
    const fromStats = stats.start_time ? Date.parse(stats.start_time) : NaN;
    return Number.isFinite(fromStats) ? fromStats : null;
  }, [sessionStartTime, stats.start_time]);

  const formatTimeTick = useCallback(
    (value: number | string) => {
      const ts = Number(value);
      if (!Number.isFinite(ts)) return String(value);
      return formatDate(locale, new Date(ts), {
        hour: '2-digit',
        minute: '2-digit',
      });
    },
    [locale],
  );

  const timelineTooltipContent = useMemo(
    () => (
      <TimelineTooltipContent
        locale={locale}
        sessionStartMs={sessionStartMs}
        canSeekToTimestamp={canSeekToTimestamp}
      />
    ),
    [locale, sessionStartMs, canSeekToTimestamp],
  );

  // -- derived data --------------------------------------------------------

  // Buckets are not minutes: the backend's width is configurable and is halved
  // again for long sessions, so every rate shown has to be scaled by it.
  const bucketSecs = stats.rate_bucket_secs || ASSUMED_BUCKET_SECS;
  const perMinuteFactor = 60 / bucketSecs;

  const { chartData, highlightMarkers } = useMemo(() => {
    const sorted = [...stats.danmu_rate_timeseries].sort((a, b) => a.ts - b.ts);
    const filled = fillGaps(sorted, bucketSecs);
    const basePoints: TimelineChartPoint[] = downsampleTimeseries(
      filled,
      MAX_CHART_POINTS,
    ).map((point) => ({
      ts: point.ts,
      label: formatDate(locale, new Date(point.ts), {
        hour: '2-digit',
        minute: '2-digit',
      }),
      count: Math.round(point.count * perMinuteFactor),
    }));

    const markersByTs = new Map<number, ChartHighlightMarker>();
    for (const highlight of stats.highlights) {
      const nearestPoint = findHighlightChartPoint(basePoints, highlight);
      if (!nearestPoint) continue;
      const existing = markersByTs.get(nearestPoint.ts);
      if (
        !existing ||
        compareHighlightStrength(highlight, existing.highlight) < 0
      ) {
        markersByTs.set(nearestPoint.ts, { highlight, point: nearestPoint });
      }
    }

    const annotatedPoints =
      stats.highlights.length === 0
        ? basePoints
        : basePoints.map((point) => {
            const matched = markersByTs.get(point.ts);
            if (matched) {
              return { ...point, highlight: matched.highlight };
            }
            let spanHighlight: DanmuHighlight | undefined;
            for (const highlight of stats.highlights) {
              if (
                point.ts >= highlight.start_ts &&
                point.ts <= highlight.end_ts
              ) {
                if (
                  !spanHighlight ||
                  compareHighlightStrength(highlight, spanHighlight) < 0
                ) {
                  spanHighlight = highlight;
                }
              }
            }
            return spanHighlight
              ? { ...point, highlight: spanHighlight }
              : point;
          });

    return {
      chartData: annotatedPoints,
      highlightMarkers: Array.from(markersByTs.values()),
    };
  }, [locale, stats, bucketSecs, perMinuteFactor]);

  const { peakPerMinute, averagePerMinute } = useMemo(() => {
    if (stats.danmu_rate_timeseries.length === 0) {
      return { peakPerMinute: 0, averagePerMinute: 0 };
    }

    let max = 0;
    for (const point of stats.danmu_rate_timeseries) {
      if (point.count > max) max = point.count;
    }

    // Averaged over the session's wall-clock span, not over the buckets that
    // happen to be present: silent stretches emit no bucket, so dividing by the
    // point count would report the average of only the busy moments.
    const minutes = stats.duration_secs ? stats.duration_secs / 60 : 0;
    const average =
      minutes > 0
        ? stats.total_danmus / minutes
        : (stats.danmu_rate_timeseries.reduce(
            (total, point) => total + point.count,
            0,
          ) /
            stats.danmu_rate_timeseries.length) *
          perMinuteFactor;

    return {
      peakPerMinute: Math.round(max * perMinuteFactor),
      averagePerMinute: Math.round(average),
    };
  }, [stats, perMinuteFactor]);

  // Only meaningful when the platform reports gifts; a chat-only room would show
  // the whole total twice. Counts are bound to consts because the lingui macro
  // needs simple identifiers in the template.
  const splitHint = useMemo(() => {
    if (stats.gift_count == null || stats.gift_count <= 0) return undefined;
    const chat = (stats.chat_count ?? 0).toLocaleString(locale);
    const gift = stats.gift_count.toLocaleString(locale);
    return i18n._(msg`${chat} chat · ${gift} gift`);
  }, [i18n, locale, stats]);

  const [showAllTalkers, setShowAllTalkers] = useState(false);
  const toggleShowAllTalkers = useCallback(
    () => setShowAllTalkers((prev) => !prev),
    [],
  );

  const topTalkers = useMemo(
    () =>
      showAllTalkers
        ? stats.top_talkers
        : stats.top_talkers.slice(0, TOP_TALKERS_COLLAPSED),
    [stats, showAllTalkers],
  );

  const talkersChartData = useMemo(
    () =>
      topTalkers.map((item) => ({
        name: item.username || item.user_id,
        message_count: item.message_count,
        error: item.error,
      })),
    [topTalkers],
  );

  // Those who paid come first, so the first entry tells whether prices are
  // known. Without prices the ranking is by the number of gifts.
  const giftersCoin = stats.top_gifters[0]?.spent?.coin;
  const giftersChartData = useMemo(
    () =>
      stats.top_gifters.slice(0, 6).map((item) => ({
        name: item.username || item.user_id,
        error: item.error,
        ...(giftersCoin
          ? {
              spent: item.spent ? spentAmount(item.spent) : 0,
              gift_items: item.message_count,
            }
          : { message_count: item.message_count }),
      })),
    [stats, giftersCoin],
  );
  const topGifts = useMemo(() => stats.top_gifts.slice(0, 10), [stats]);
  const hasGiftData = giftersChartData.length > 0 || topGifts.length > 0;

  // -- chart configs -------------------------------------------------------

  const chartConfig = useMemo(
    () =>
      ({
        count: {
          label: i18n._(msg`Messages/min`),
          color: 'var(--chart-1)',
        },
      }) satisfies ChartConfig,
    [i18n],
  );

  const talkersChartConfig = useMemo(
    () =>
      ({
        message_count: {
          label: i18n._(msg`Messages`),
          color: 'var(--chart-2)',
        },
      }) satisfies ChartConfig,
    [i18n],
  );

  const giftersChartConfig = useMemo(
    () =>
      ({
        message_count: {
          label: i18n._(msg`Gift items`),
          color: 'var(--chart-4)',
        },
        spent: {
          label: i18n._(
            SPENT_LABELS[giftersCoin ?? ''] ?? SPENT_LABELS.tiktok_coin,
          ),
          color: 'var(--chart-4)',
        },
      }) satisfies ChartConfig,
    [i18n, giftersCoin],
  );

  const giftsChartConfig = useMemo(
    () =>
      ({
        count: {
          label: i18n._(msg`Gift items`),
          color: 'var(--chart-5)',
        },
      }) satisfies ChartConfig,
    [i18n],
  );

  const referenceLineLabel = useMemo(
    () => ({
      value: i18n._(msg`avg ${averagePerMinute}`),
      position: 'insideTopRight' as const,
      fontSize: 10,
      fill: 'var(--color-count)',
      opacity: 0.7,
    }),
    [i18n, averagePerMinute],
  );

  // -- render --------------------------------------------------------------

  return (
    <motion.div
      initial={shouldAnimate ? 'hidden' : false}
      animate="visible"
      variants={containerVariants}
    >
      <PanelShell>
        <CardContent className="space-y-6">
          {/* ── Metric grid ─────────────────────────────────────── */}
          <motion.div
            variants={containerVariants}
            className={cn(STAT_GRID, 'gap-3')}
          >
            <StatTile
              icon={<MessageCircleMore className="h-4 w-4 text-blue-500" />}
              label={i18n._(msg`Total Messages`)}
              value={stats.total_danmus.toLocaleString(locale)}
              hint={splitHint}
              accent="bg-blue-500/10"
            />
            <StatTile
              icon={<Activity className="h-4 w-4 text-orange-500" />}
              label={i18n._(msg`Peak / min`)}
              value={peakPerMinute.toLocaleString(locale)}
              accent="bg-orange-500/10"
            />
            <StatTile
              icon={<Users className="h-4 w-4 text-purple-500" />}
              label={i18n._(msg`Avg / min`)}
              value={averagePerMinute.toLocaleString(locale)}
              accent="bg-purple-500/10"
            />
            <StatTile
              icon={<UsersRound className="h-4 w-4 text-emerald-500" />}
              label={i18n._(msg`Unique Chatters`)}
              value={
                stats.unique_talkers != null
                  ? stats.unique_talkers.toLocaleString(locale)
                  : '—'
              }
              accent="bg-emerald-500/10"
            />
          </motion.div>

          {/* ── Timeline chart ──────────────────────────────────── */}
          <motion.div variants={itemVariants} className="space-y-2">
            <p className="text-xs font-semibold uppercase tracking-wide text-muted-foreground flex items-center gap-1.5">
              <Clock className="h-3.5 w-3.5" />
              <Trans>Timeline</Trans>
            </p>
            <ChartContainer config={chartConfig} className="h-64 w-full">
              <AreaChart data={chartData} margin={AREA_MARGIN}>
                <defs>
                  <linearGradient id="fillDanmu" x1="0" y1="0" x2="0" y2="1">
                    <stop
                      offset="5%"
                      stopColor="var(--color-count)"
                      stopOpacity={0.35}
                    />
                    <stop
                      offset="95%"
                      stopColor="var(--color-count)"
                      stopOpacity={0.05}
                    />
                  </linearGradient>
                </defs>
                <CartesianGrid vertical={false} strokeDasharray="3 3" />
                <XAxis
                  dataKey="ts"
                  tickFormatter={formatTimeTick}
                  tickLine={false}
                  axisLine={false}
                  minTickGap={28}
                  tickMargin={8}
                />
                <YAxis
                  tickLine={false}
                  axisLine={false}
                  tickMargin={8}
                  width={48}
                />
                <ChartTooltip
                  cursor={CURSOR_STYLE}
                  content={timelineTooltipContent}
                />
                {averagePerMinute > 0 && (
                  <ReferenceLine
                    y={averagePerMinute}
                    stroke="var(--color-count)"
                    strokeDasharray="6 3"
                    strokeOpacity={0.5}
                    label={referenceLineLabel}
                  />
                )}
                <Area
                  type="monotone"
                  dataKey="count"
                  stroke="var(--color-count)"
                  fill="url(#fillDanmu)"
                  strokeWidth={2}
                  activeDot={ACTIVE_DOT}
                  isAnimationActive={shouldAnimate && !hasBrushed.current}
                  animationDuration={700}
                  animationEasing="ease-out"
                />
                {highlightMarkers.map(({ highlight, point }) => {
                  const seekable = Boolean(
                    onSeekToTimestamp &&
                    canSeekToTimestamp?.(highlight.peak_ts),
                  );
                  const dotColor = highlightDotColor(highlight.kind);
                  return (
                    <ReferenceDot
                      key={point.ts}
                      x={point.ts}
                      y={point.count}
                      r={5}
                      fill={dotColor}
                      ifOverflow="discard"
                      shape={(dotProps) => (
                        <HighlightDotShape
                          cx={dotProps.cx}
                          cy={dotProps.cy}
                          fill={dotColor}
                          r={5}
                          seekable={seekable}
                          onSelect={
                            seekable
                              ? () => onSeekToTimestamp?.(highlight.peak_ts)
                              : undefined
                          }
                        />
                      )}
                    />
                  );
                })}
                {chartData.length > 20 && (
                  <Brush
                    dataKey="ts"
                    tickFormatter={formatTimeTick}
                    height={24}
                    stroke="var(--color-count)"
                    travellerWidth={8}
                    fill="transparent"
                    onChange={onBrushChange}
                  />
                )}
              </AreaChart>
            </ChartContainer>
          </motion.div>

          {/* ── Top Catchphrases pill strip ─────────────────────── */}
          {stats.top_phrases.length > 0 && (
            <TopPhrasesStrip phrases={stats.top_phrases} />
          )}

          {/* ── Talkers & Highlights ────────────────────────────── */}
          <motion.div
            variants={containerVariants}
            className="grid grid-cols-1 gap-4 @2xl:grid-cols-2"
          >
            <RankBarChart
              icon={<Users className="h-3.5 w-3.5 text-purple-500" />}
              title={i18n._(msg`Top Talkers`)}
              emptyLabel={i18n._(msg`No talker data`)}
              config={talkersChartConfig}
              data={talkersChartData}
              dataKey="message_count"
              categoryKey="name"
              yAxisWidth={80}
              barSize={20}
              rowHeight={36}
              shouldAnimate={shouldAnimate}
              maxHeight={EXPANDED_TALKERS_MAX_HEIGHT}
              footer={
                stats.top_talkers.length > TOP_TALKERS_COLLAPSED && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="mt-2 h-7 w-full text-xs text-muted-foreground"
                    onClick={toggleShowAllTalkers}
                  >
                    {showAllTalkers ? (
                      <>
                        <ChevronUp className="mr-1 h-3.5 w-3.5" />
                        <Trans>Show less</Trans>
                      </>
                    ) : (
                      <>
                        <ChevronDown className="mr-1 h-3.5 w-3.5" />
                        <Trans>Show all {stats.top_talkers.length}</Trans>
                      </>
                    )}
                  </Button>
                )
              }
            />
            <HighlightsCard
              highlights={stats.highlights}
              sessionStartMs={sessionStartMs}
              onSeekToTimestamp={onSeekToTimestamp}
              canSeekToTimestamp={canSeekToTimestamp}
            />
          </motion.div>

          {/* ── Gift charts (only when the platform reported gifts) ── */}
          {hasGiftData && (
            <motion.div
              variants={containerVariants}
              className="grid grid-cols-1 gap-4 @2xl:grid-cols-2"
            >
              <RankBarChart
                icon={<Gift className="h-3.5 w-3.5 text-pink-500" />}
                title={i18n._(msg`Top Gifters`)}
                emptyLabel={i18n._(msg`No gift data`)}
                config={giftersChartConfig}
                data={giftersChartData}
                dataKey={giftersCoin ? 'spent' : 'message_count'}
                categoryKey="name"
                yAxisWidth={80}
                barSize={20}
                rowHeight={36}
                shouldAnimate={shouldAnimate}
              />
              <RankBarChart
                icon={<Gift className="h-3.5 w-3.5 text-amber-500" />}
                title={i18n._(msg`Top Gifts`)}
                emptyLabel={i18n._(msg`No gift data`)}
                config={giftsChartConfig}
                data={topGifts}
                dataKey="count"
                categoryKey="name"
                yAxisWidth={72}
                barSize={18}
                rowHeight={32}
                shouldAnimate={shouldAnimate}
              />
            </motion.div>
          )}
        </CardContent>
      </PanelShell>
    </motion.div>
  );
}

// ---------------------------------------------------------------------------
// TopPhrasesStrip – memo'd so it doesn't re-render during brush drags
// ---------------------------------------------------------------------------

const TopPhrasesStrip = memo(function TopPhrasesStrip({
  phrases,
}: {
  phrases: readonly DanmuPhraseCount[];
}) {
  const { i18n } = useLingui();
  const locale = i18n.locale;
  const [expanded, setExpanded] = useState(false);

  const visiblePhrases = expanded
    ? phrases
    : phrases.slice(0, TOP_PHRASES_COLLAPSED);
  const canExpand = phrases.length > TOP_PHRASES_COLLAPSED;

  return (
    <motion.div variants={itemVariants} className="space-y-2.5">
      <div className="flex items-center justify-between gap-2">
        <p className="text-xs font-semibold uppercase tracking-wide text-muted-foreground flex items-center gap-1.5">
          <Hash className="h-3.5 w-3.5 text-emerald-500" />
          <Trans>Top Catchphrases</Trans>
        </p>
        {canExpand && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="h-6 px-2 text-xs text-muted-foreground"
            onClick={() => setExpanded((prev) => !prev)}
          >
            {expanded ? (
              <>
                <ChevronUp className="mr-1 h-3.5 w-3.5" />
                <Trans>Show less</Trans>
              </>
            ) : (
              <>
                <ChevronDown className="mr-1 h-3.5 w-3.5" />
                <Trans context="phrases">Show all {phrases.length}</Trans>
              </>
            )}
          </Button>
        )}
      </div>
      <div className="flex flex-wrap gap-1.5">
        {visiblePhrases.map((phrase) => {
          const formattedCount = phrase.count.toLocaleString(locale);
          const countLabel =
            phrase.error > 0 ? `≈${formattedCount}` : formattedCount;
          return (
            <span
              key={phrase.text}
              className="inline-flex max-w-full min-w-0 items-center gap-1.5 rounded-full border border-border/60 bg-muted/40 px-2.5 py-1 text-xs"
              title={phrase.text}
            >
              <span className="truncate font-medium text-foreground">
                {phrase.text}
              </span>
              <span className="shrink-0 font-mono text-[11px] tabular-nums text-muted-foreground">
                {countLabel}
              </span>
            </span>
          );
        })}
      </div>
    </motion.div>
  );
});

// ---------------------------------------------------------------------------
// HighlightsCard – memo'd so it doesn't re-render during brush drags
// ---------------------------------------------------------------------------

interface HighlightsCardProps {
  highlights: readonly DanmuHighlight[];
  sessionStartMs: number | null;
  onSeekToTimestamp?: (timestampMs: number) => void;
  canSeekToTimestamp?: (timestampMs: number) => boolean;
}

const HighlightsCard = memo(function HighlightsCard({
  highlights,
  sessionStartMs,
  onSeekToTimestamp,
  canSeekToTimestamp,
}: HighlightsCardProps) {
  const { i18n } = useLingui();
  const locale = i18n.locale;
  const [sortBy, setSortBy] = useState<HighlightSort>('timeline');

  const sortedHighlights = useMemo(() => {
    const items = [...highlights];
    if (sortBy === 'intensity') {
      items.sort(compareHighlightStrength);
    } else {
      items.sort((a, b) => a.peak_ts - b.peak_ts || a.start_ts - b.start_ts);
    }
    return items;
  }, [highlights, sortBy]);

  return (
    <motion.div
      variants={itemVariants}
      className="min-w-0 rounded-xl border border-border/50 bg-background/30 p-4 hover:border-border transition-colors"
    >
      <div className="mb-3 flex items-center justify-between gap-2">
        <p className="text-xs font-semibold uppercase tracking-wide text-muted-foreground flex items-center gap-1.5 min-w-0">
          <Flame className="h-3.5 w-3.5 shrink-0 text-amber-500" />
          <span className="truncate">
            <Trans>Highlights</Trans>
          </span>
        </p>
        {highlights.length > 1 && (
          <div
            role="group"
            aria-label={i18n._(msg`Sort highlights`)}
            className="inline-flex shrink-0 items-center rounded-lg border border-border/60 bg-muted/40 p-0.5 text-[11px]"
          >
            <button
              type="button"
              aria-pressed={sortBy === 'timeline'}
              onClick={() => setSortBy('timeline')}
              className={cn(
                'rounded-md px-2 py-0.5 font-medium transition-colors cursor-pointer',
                sortBy === 'timeline'
                  ? 'bg-background text-foreground shadow-xs'
                  : 'text-muted-foreground hover:text-foreground',
              )}
            >
              <Trans context="highlight-sort">Timeline</Trans>
            </button>
            <button
              type="button"
              aria-pressed={sortBy === 'intensity'}
              onClick={() => setSortBy('intensity')}
              className={cn(
                'rounded-md px-2 py-0.5 font-medium transition-colors cursor-pointer',
                sortBy === 'intensity'
                  ? 'bg-background text-foreground shadow-xs'
                  : 'text-muted-foreground hover:text-foreground',
              )}
            >
              <Trans context="highlight-sort">Intensity</Trans>
            </button>
          </div>
        )}
      </div>

      {sortedHighlights.length === 0 ? (
        <p className="text-xs text-muted-foreground">
          <Trans>No highlights detected</Trans>
        </p>
      ) : (
        <div
          className="space-y-2 overflow-y-auto pr-1"
          style={{ maxHeight: HIGHLIGHTS_MAX_HEIGHT }}
        >
          {sortedHighlights.map((highlight) => {
            const seekable = Boolean(
              onSeekToTimestamp && canSeekToTimestamp?.(highlight.peak_ts),
            );
            const relativeTimecode =
              sessionStartMs !== null
                ? `+${formatTimecode(
                    Math.max(0, (highlight.peak_ts - sessionStartMs) / 1000),
                    { alwaysShowHours: true },
                  )}`
                : null;
            const wallClock = formatDate(locale, new Date(highlight.peak_ts), {
              hour: '2-digit',
              minute: '2-digit',
            });
            const peakRateFormatted =
              highlight.peak_rate_per_min.toLocaleString(locale);
            const multiplier =
              highlight.baseline_rate_per_min > 0 &&
              highlight.peak_rate_per_min > 0
                ? (
                    highlight.peak_rate_per_min /
                    highlight.baseline_rate_per_min
                  ).toFixed(1)
                : null;
            const showGiftBadge =
              (highlight.kind === 'gift' || highlight.kind === 'mixed') &&
              highlight.gift_count > 0;
            const timeLabel = relativeTimecode ?? wallClock;

            const body = (
              <div className="min-w-0 flex-1 space-y-1.5">
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
                  <span
                    className="h-2 w-2 shrink-0 rounded-full"
                    style={{
                      backgroundColor: highlightDotColor(highlight.kind),
                    }}
                  />
                  {relativeTimecode && (
                    <span className="font-mono font-semibold tabular-nums text-foreground">
                      {relativeTimecode}
                    </span>
                  )}
                  <span className="font-mono text-[11px] tabular-nums text-muted-foreground">
                    {wallClock}
                  </span>
                  {highlight.peak_rate_per_min > 0 && (
                    <span className="font-mono text-[11px] font-medium tabular-nums text-foreground/85">
                      {i18n._(msg`${peakRateFormatted}/min`)}
                    </span>
                  )}
                  {multiplier && (
                    <span className="rounded bg-amber-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold tabular-nums text-amber-700 dark:text-amber-300">
                      {multiplier}×
                    </span>
                  )}
                  {showGiftBadge && (
                    <span className="inline-flex items-center gap-1 rounded bg-pink-500/15 px-1.5 py-0.5 text-[10px] font-medium text-pink-700 dark:text-pink-300">
                      <Gift className="h-2.5 w-2.5 shrink-0" />
                      <Plural
                        value={highlight.gift_count}
                        one="# gift"
                        other="# gifts"
                      />
                    </span>
                  )}
                </div>

                {highlight.top_phrases.length > 0 ? (
                  <div className="flex flex-wrap gap-1 min-w-0">
                    {highlight.top_phrases.slice(0, 3).map((phrase) => (
                      <span
                        key={phrase.text}
                        className="inline-flex max-w-full min-w-0 items-center gap-1 rounded-md border border-border/50 bg-muted/40 px-1.5 py-0.5 text-[11px]"
                        title={phrase.text}
                      >
                        <span className="truncate text-foreground/90">
                          {phrase.text}
                        </span>
                        <span className="shrink-0 font-mono text-[10px] tabular-nums text-muted-foreground">
                          ×{phrase.count.toLocaleString(locale)}
                        </span>
                      </span>
                    ))}
                  </div>
                ) : highlight.sample_messages.length > 0 ? (
                  <div className="space-y-0.5 min-w-0">
                    {highlight.sample_messages
                      .slice(0, 2)
                      .map((sample, index) => (
                        <p
                          key={index}
                          className="truncate text-xs text-muted-foreground"
                          title={sample}
                        >
                          “{sample}”
                        </p>
                      ))}
                  </div>
                ) : null}
              </div>
            );

            const rowKey = `${highlight.start_ts}-${highlight.peak_ts}`;

            if (seekable) {
              return (
                <button
                  key={rowKey}
                  type="button"
                  aria-label={i18n._(msg`Play from ${timeLabel}`)}
                  onClick={() => onSeekToTimestamp?.(highlight.peak_ts)}
                  className="group/highlight flex w-full items-center gap-3 rounded-lg border border-border/50 bg-background/50 p-2.5 text-left transition-colors hover:border-border hover:bg-muted/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring cursor-pointer"
                >
                  {body}
                  <span
                    aria-hidden="true"
                    className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-primary/10 text-primary transition-colors group-hover/highlight:bg-primary group-hover/highlight:text-primary-foreground"
                  >
                    <Play className="h-3.5 w-3.5 fill-current translate-x-[0.5px]" />
                  </span>
                </button>
              );
            }

            return (
              <div
                key={rowKey}
                className="flex items-center gap-3 rounded-lg border border-border/40 bg-background/30 p-2.5"
              >
                {body}
                <Tooltip>
                  <TooltipTrigger asChild>
                    <span className="inline-flex shrink-0" tabIndex={0}>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        disabled
                        aria-label={i18n._(
                          msg`No local recording covers this moment`,
                        )}
                        className="h-7 w-7 rounded-full text-muted-foreground/50 pointer-events-none"
                      >
                        <Play className="h-3.5 w-3.5 translate-x-[0.5px]" />
                      </Button>
                    </span>
                  </TooltipTrigger>
                  <TooltipContent side="left">
                    <Trans>No local recording covers this moment</Trans>
                  </TooltipContent>
                </Tooltip>
              </div>
            );
          })}
        </div>
      )}
    </motion.div>
  );
});

// ---------------------------------------------------------------------------
// RankBarChart – memo'd so it doesn't re-render during brush drags
// ---------------------------------------------------------------------------

interface RankBarChartProps {
  icon: ReactNode;
  title: string;
  emptyLabel: string;
  config: ChartConfig;
  data: Record<string, unknown>[];
  dataKey: string;
  categoryKey: string;
  yAxisWidth: number;
  barSize: number;
  rowHeight: number;
  shouldAnimate: boolean;
  footer?: ReactNode;
  /** Scroll the chart past this height instead of growing the card. */
  maxHeight?: number;
}

const RankBarChart = memo(function RankBarChart({
  icon,
  title,
  emptyLabel,
  config,
  data,
  dataKey,
  categoryKey,
  yAxisWidth,
  barSize,
  rowHeight,
  shouldAnimate,
  footer,
  maxHeight,
}: RankBarChartProps) {
  const { i18n } = useLingui();
  const locale = i18n.locale;
  const tooltipContent = useMemo(() => rankTooltip(locale), [locale]);
  const fillVar = `var(--color-${dataKey})`;
  const height = data.length * rowHeight + 16;
  // One bar per row means an unbounded list becomes an unbounded SVG; the
  // backend returns up to 100 talkers, so tall lists scroll instead.
  const scrolls = maxHeight != null && height > maxHeight;
  const renderCategoryTick = useCallback(
    ({ x, y, payload }: YAxisTickContentProps) => {
      const label = String(payload.value ?? '');
      const width = yAxisWidth - RANK_TICK_MARGIN;

      // Axis width reserves space but does not constrain SVG text. Let the
      // browser ellipsize within that space without splitting emoji or wrapping.
      return (
        <foreignObject
          x={Number(x) - width}
          y={Number(y) - 10}
          width={width}
          height={20}
        >
          <div
            className="truncate text-right text-xs leading-5 text-muted-foreground"
            title={label}
          >
            {label}
          </div>
        </foreignObject>
      );
    },
    [yAxisWidth],
  );

  return (
    <motion.div
      variants={itemVariants}
      className="min-w-0 rounded-xl border border-border/50 bg-background/30 p-4 hover:border-border transition-colors"
    >
      <p className="mb-3 text-xs font-semibold uppercase tracking-wide text-muted-foreground flex items-center gap-1.5">
        {icon}
        {title}
        {data.length > 0 && (
          <span className="ml-auto font-normal normal-case tracking-normal">
            {config[dataKey]?.label}
          </span>
        )}
      </p>
      {data.length === 0 ? (
        <p className="text-xs text-muted-foreground">{emptyLabel}</p>
      ) : (
        <div
          className={cn(scrolls && 'overflow-y-auto pr-1')}
          style={scrolls ? { maxHeight } : undefined}
        >
          <ChartContainer config={config} className="w-full" style={{ height }}>
            <BarChart data={data} layout="vertical" margin={BAR_MARGIN}>
              <YAxis
                dataKey={categoryKey}
                type="category"
                tickLine={false}
                axisLine={false}
                tickMargin={RANK_TICK_MARGIN}
                tickSize={0}
                width={yAxisWidth}
                tick={renderCategoryTick}
              />
              <XAxis type="number" hide />
              <ChartTooltip cursor={false} content={tooltipContent} />
              <Bar
                dataKey={dataKey}
                fill={fillVar}
                radius={BAR_RADIUS_H}
                isAnimationActive={shouldAnimate}
                animationDuration={500}
                animationEasing="ease-out"
                barSize={barSize}
              />
            </BarChart>
          </ChartContainer>
        </div>
      )}
      {footer}
    </motion.div>
  );
});
