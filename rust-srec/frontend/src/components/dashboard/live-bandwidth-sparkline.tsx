import { memo, useEffect, useId, useState } from 'react';
import { cn } from '@/lib/utils';
import { sumActiveDownloadSpeed, useDownloadStore } from '@/store/downloads';

const SPARKLINE_VB_W = 300;
export const SPARKLINE_VB_H = 24;
const SPARKLINE_PAD_Y = 3.5;

/**
 * Time between samples, which matches the WS progress flush window. The graph
 * moves only when it takes one: moving it on every frame redraws the page at
 * the display's refresh rate for as long as something records.
 */
export const SPARKLINE_SAMPLE_INTERVAL_MS = 500;
/** 12 seconds of history across the full width, both ends included. */
export const SPARKLINE_SAMPLE_COUNT = 25;
/** Minimum dynamic range floor so tiny jitter on a steady stream does not blow up the Y axis. */
const SPARKLINE_MIN_SPAN_RATIO = 0.16;
const SPARKLINE_MIN_SPAN_BYTES = 1024;

function computeRange(samples: readonly number[]): { lo: number; hi: number } {
  const minVal = Math.min(...samples);
  const maxVal = Math.max(...samples);
  const spread = maxVal - minVal;
  let lo = Math.max(0, minVal - spread * 0.25);
  let hi = maxVal + spread * 0.18;
  const minSpan = Math.max(
    maxVal * SPARKLINE_MIN_SPAN_RATIO,
    SPARKLINE_MIN_SPAN_BYTES,
  );
  const currentSpan = hi - lo;
  if (currentSpan < minSpan) {
    const extra = (minSpan - currentSpan) / 2;
    lo -= extra;
    hi += extra;
  }

  return { lo, hi };
}

/** Draws `samples` (at least two, oldest first) as a curve from edge to edge. */
export function buildSparklineGeometry(samples: readonly number[]): {
  linePath: string;
  areaPath: string;
  /** Y of the newest sample in viewBox units [0, SPARKLINE_VB_H]. */
  tipY: number;
} {
  const usableH = SPARKLINE_VB_H - SPARKLINE_PAD_Y * 2;
  const stepX = SPARKLINE_VB_W / (samples.length - 1);
  const { lo, hi } = computeRange(samples);
  const toY = (value: number): number =>
    SPARKLINE_VB_H - SPARKLINE_PAD_Y - ((value - lo) / (hi - lo)) * usableH;

  let prevY = toY(samples[0]).toFixed(2);
  let linePath = `M0,${prevY}`;
  for (let i = 1; i < samples.length; i++) {
    const x = (i * stepX).toFixed(2);
    const cx = ((i - 0.5) * stepX).toFixed(2);
    const y = toY(samples[i]).toFixed(2);
    linePath += ` C${cx},${prevY} ${cx},${y} ${x},${y}`;
    prevY = y;
  }

  return {
    linePath,
    areaPath: `${linePath} L${SPARKLINE_VB_W},${SPARKLINE_VB_H} L0,${SPARKLINE_VB_H} Z`,
    tipY: toY(samples[samples.length - 1]),
  };
}

function readActiveDownloadSpeed(): number {
  return sumActiveDownloadSpeed(useDownloadStore.getState().viewsById);
}

function flatHistory(): number[] {
  return Array<number>(SPARKLINE_SAMPLE_COUNT).fill(readActiveDownloadSpeed());
}

function ActiveBandwidthSparkline({
  toneClass,
  dotClass,
  className,
}: {
  toneClass: string;
  dotClass: string;
  className?: string;
}) {
  const gradientId = useId();
  const [samples, setSamples] = useState(flatHistory);

  useEffect(() => {
    const id = setInterval(() => {
      if (document.hidden) return;
      const speed = readActiveDownloadSpeed();
      setSamples((prev) => [...prev.slice(1), speed]);
    }, SPARKLINE_SAMPLE_INTERVAL_MS);
    // Nothing is sampled while the page is hidden, so the history from before
    // would pass for the last few seconds.
    const onVisibilityChange = () => {
      if (!document.hidden) setSamples(flatHistory());
    };
    document.addEventListener('visibilitychange', onVisibilityChange);

    return () => {
      clearInterval(id);
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, []);

  const { linePath, areaPath, tipY } = buildSparklineGeometry(samples);

  return (
    <div
      className={cn(
        'h-6 flex items-center w-full relative',
        toneClass,
        className,
      )}
      aria-hidden="true"
    >
      {/* Keep the SVG 5px shy of the right edge so x = SPARKLINE_VB_W aligns
          with the center of the right-0.5 size-1.5 dot at every card width. */}
      <div className="h-6 w-[calc(100%-5px)] overflow-hidden [contain:layout_style_paint]">
        <svg
          viewBox={`0 0 ${SPARKLINE_VB_W} ${SPARKLINE_VB_H}`}
          className="block h-full w-full"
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
      </div>
      <span
        className={cn(
          'pointer-events-none absolute right-0.5 size-1.5 -translate-y-1/2 rounded-full ring-3 ring-current/20',
          dotClass,
        )}
        style={{ top: `${(tipY / SPARKLINE_VB_H) * 100}%` }}
      />
    </div>
  );
}

/**
 * Isolated WebSocket subscriber rendering an aggregate download throughput
 * sparkline without re-rendering the card around it.
 */
export const LiveBandwidthSparkline = memo(
  ({
    active,
    toneClass,
    dotClass,
    className,
  }: {
    active: boolean;
    toneClass: string;
    dotClass: string;
    className?: string;
  }) => {
    if (!active) {
      return (
        <div
          className={cn('h-6 flex items-center w-full', className)}
          aria-hidden="true"
        >
          <div className="h-px w-full rounded-full bg-border" />
        </div>
      );
    }

    return (
      <ActiveBandwidthSparkline
        toneClass={toneClass}
        dotClass={dotClass}
        className={className}
      />
    );
  },
);

LiveBandwidthSparkline.displayName = 'LiveBandwidthSparkline';
