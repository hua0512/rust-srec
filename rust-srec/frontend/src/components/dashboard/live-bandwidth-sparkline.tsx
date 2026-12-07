import { memo, useEffect, useId, useRef, useState } from 'react';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { cn } from '@/lib/utils';
import { sumActiveDownloadSpeed, useDownloadStore } from '@/store/downloads';

export const SPARKLINE_VB_W = 300;
export const SPARKLINE_VB_H = 24;
const SPARKLINE_PAD_Y = 3.5;

/** Visible time span across the full sparkline width. */
export const SPARKLINE_WINDOW_MS = 12_000;
/** Fixed cadence for committed history knots (matches WS progress flush window). */
export const SPARKLINE_SAMPLE_INTERVAL_MS = 500;
/** Exponential smoothing time constant for the live speed tip. */
const SPARKLINE_SPEED_TAU_MS = 220;
/** Asymmetric Y-range smoothing: expand briskly for new peaks, relax gently after they scroll off. */
const SPARKLINE_RANGE_EXPAND_TAU_MS = 160;
const SPARKLINE_RANGE_CONTRACT_TAU_MS = 420;
/** Minimum dynamic range floor so tiny jitter on a steady stream does not blow up the Y axis. */
const SPARKLINE_MIN_SPAN_RATIO = 0.16;
const SPARKLINE_MIN_SPAN_BYTES = 1024;
/** Frame gaps longer than this (background tab, sleep, debugger pause) re-anchor instead of backfilling. */
export const SPARKLINE_MAX_FRAME_GAP_MS = 3_000;

export interface SparklineKnot {
  timeMs: number;
  value: number;
}

export interface SparklineState {
  knots: SparklineKnot[];
  targetSpeed: number;
  displaySpeed: number;
  displayLo: number;
  displayHi: number;
  lastFrameMs: number;
}

export interface SparklineGeometry {
  linePath: string;
  areaPath: string;
  /** Live tip Y coordinate in viewBox units [0, SPARKLINE_VB_H]. */
  dotY: number;
}

function sanitizeSpeed(speed: number): number {
  return Number.isFinite(speed) && speed > 0 ? speed : 0;
}

function damp(
  current: number,
  target: number,
  dtMs: number,
  tauMs: number,
): number {
  return current + (target - current) * (1 - Math.exp(-dtMs / tauMs));
}

function getNowMs(): number {
  return typeof performance !== 'undefined' ? performance.now() : Date.now();
}

function readActiveDownloadSpeed(): number {
  return sumActiveDownloadSpeed(useDownloadStore.getState().viewsById);
}

function formatDotTransform(dotY: number, plotHeight: number): string {
  const px = (dotY / SPARKLINE_VB_H) * plotHeight;
  return `translate3d(0, ${px.toFixed(2)}px, 0) translateY(-50%)`;
}

function computeTargetRange(
  knots: readonly SparklineKnot[],
  displaySpeed: number,
  nowMs: number,
): { lo: number; hi: number } {
  let minVal = displaySpeed;
  let maxVal = displaySpeed;
  const visibleSince = nowMs - SPARKLINE_WINDOW_MS;

  for (let i = knots.length - 1; i >= 0; i--) {
    const knot = knots[i];
    if (knot.value < minVal) minVal = knot.value;
    if (knot.value > maxVal) maxVal = knot.value;
    // Include the first knot at or just past the left edge so the curve
    // entering the viewport stays inside the Y scale.
    if (knot.timeMs <= visibleSince) break;
  }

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

export function createSparklineState(
  initialSpeed: number,
  nowMs: number,
): SparklineState {
  const speed = sanitizeSpeed(initialSpeed);
  const slotCount = Math.ceil(
    SPARKLINE_WINDOW_MS / SPARKLINE_SAMPLE_INTERVAL_MS,
  );
  // Seed one extra knot past the left edge so the left-edge Bezier segment
  // starts off-canvas and scrolling begins at constant horizontal velocity.
  const knots: SparklineKnot[] = [];
  for (let i = slotCount + 1; i >= 0; i--) {
    knots.push({
      timeMs: nowMs - i * SPARKLINE_SAMPLE_INTERVAL_MS,
      value: speed,
    });
  }
  const { lo, hi } = computeTargetRange(knots, speed, nowMs);
  return {
    knots,
    targetSpeed: speed,
    displaySpeed: speed,
    displayLo: lo,
    displayHi: hi,
    lastFrameMs: nowMs,
  };
}

export function advanceSparklineState(
  state: SparklineState,
  nowMs: number,
  instant = false,
): void {
  const prevFrameMs = state.lastFrameMs;
  const dtMs = nowMs - prevFrameMs;

  if (dtMs <= 0) return;

  // After a long pause (hidden tab, sleep, debugger pause), re-anchor cleanly
  // at the current speed instead of backfilling stale history.
  if (dtMs > SPARKLINE_MAX_FRAME_GAP_MS) {
    Object.assign(state, createSparklineState(state.targetSpeed, nowMs));
    return;
  }

  const prevDisplaySpeed = state.displaySpeed;
  state.displaySpeed = instant
    ? state.targetSpeed
    : damp(state.displaySpeed, state.targetSpeed, dtMs, SPARKLINE_SPEED_TAU_MS);

  // Commit evenly-spaced knots whenever elapsed time crosses sample boundaries.
  let lastKnotTime = state.knots[state.knots.length - 1].timeMs;
  while (nowMs - lastKnotTime >= SPARKLINE_SAMPLE_INTERVAL_MS) {
    const nextTime = lastKnotTime + SPARKLINE_SAMPLE_INTERVAL_MS;
    const t = Math.min(1, Math.max(0, (nextTime - prevFrameMs) / dtMs));
    const knotValue = instant
      ? state.displaySpeed
      : prevDisplaySpeed + (state.displaySpeed - prevDisplaySpeed) * t;
    state.knots.push({ timeMs: nextTime, value: knotValue });
    lastKnotTime = nextTime;
  }

  // Drop knots that have scrolled completely past the left clip boundary,
  // keeping at least one off-canvas anchor knot so eviction causes no visual pop.
  const retainCutoff =
    nowMs - SPARKLINE_WINDOW_MS - SPARKLINE_SAMPLE_INTERVAL_MS;
  while (state.knots.length > 2 && state.knots[1].timeMs <= retainCutoff) {
    state.knots.shift();
  }

  const { lo: targetLo, hi: targetHi } = computeTargetRange(
    state.knots,
    state.displaySpeed,
    nowMs,
  );

  if (instant) {
    state.displayLo = targetLo;
    state.displayHi = targetHi;
  } else {
    state.displayLo = damp(
      state.displayLo,
      targetLo,
      dtMs,
      targetLo < state.displayLo
        ? SPARKLINE_RANGE_EXPAND_TAU_MS
        : SPARKLINE_RANGE_CONTRACT_TAU_MS,
    );
    state.displayHi = damp(
      state.displayHi,
      targetHi,
      dtMs,
      targetHi > state.displayHi
        ? SPARKLINE_RANGE_EXPAND_TAU_MS
        : SPARKLINE_RANGE_CONTRACT_TAU_MS,
    );
  }

  state.lastFrameMs = nowMs;
}

export function buildSparklineGeometry(
  state: SparklineState,
  nowMs: number,
): SparklineGeometry {
  const usableH = SPARKLINE_VB_H - SPARKLINE_PAD_Y * 2;
  const span = Math.max(state.displayHi - state.displayLo, 1);

  const toX = (timeMs: number): number =>
    SPARKLINE_VB_W - ((nowMs - timeMs) / SPARKLINE_WINDOW_MS) * SPARKLINE_VB_W;

  const toY = (value: number): number => {
    const norm = Math.min(1, Math.max(0, (value - state.displayLo) / span));
    return SPARKLINE_VB_H - SPARKLINE_PAD_Y - norm * usableH;
  };

  const knots = state.knots;
  const lastKnot = knots[knots.length - 1];
  const dotY = toY(state.displaySpeed);
  const includeTip = nowMs - lastKnot.timeMs > 0.5;
  const count = knots.length + (includeTip ? 1 : 0);

  let prevX = toX(knots[0].timeMs);
  let prevYStr = toY(knots[0].value).toFixed(2);
  const firstX = prevX.toFixed(2);
  let linePath = `M${firstX},${prevYStr}`;

  for (let i = 1; i < count; i++) {
    const isLast = i === count - 1;
    const x = isLast ? SPARKLINE_VB_W : toX(knots[i].timeMs);
    const yStr = (isLast ? dotY : toY(knots[i].value)).toFixed(2);
    const cx = ((prevX + x) / 2).toFixed(2);
    linePath += ` C${cx},${prevYStr} ${cx},${yStr} ${x.toFixed(2)},${yStr}`;
    prevX = x;
    prevYStr = yStr;
  }

  const areaPath = `${linePath} L${prevX.toFixed(2)},${SPARKLINE_VB_H} L${firstX},${SPARKLINE_VB_H} Z`;
  return { linePath, areaPath, dotY };
}

function startSparklineLoop(
  reducedMotion: boolean,
  onTick: (nowMs: number) => void,
  getNextDiscreteTime: () => number,
): () => void {
  if (reducedMotion) {
    const id = setInterval(() => {
      if (!document.hidden) onTick(getNextDiscreteTime());
    }, SPARKLINE_SAMPLE_INTERVAL_MS);
    return () => clearInterval(id);
  }

  let rafId: number | undefined;
  const frame = (frameNowMs: number) => {
    rafId = undefined;
    if (document.hidden) return;
    onTick(frameNowMs);
    rafId = requestAnimationFrame(frame);
  };
  rafId = requestAnimationFrame(frame);
  return () => {
    if (rafId !== undefined) cancelAnimationFrame(rafId);
  };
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
  const reducedMotion = usePrefersReducedMotion();
  const plotRef = useRef<HTMLDivElement>(null);
  const areaPathRef = useRef<SVGPathElement>(null);
  const linePathRef = useRef<SVGPathElement>(null);
  const dotRef = useRef<HTMLSpanElement>(null);

  // Freeze initial attributes so prop-only re-renders (such as health tone
  // changes) never overwrite live SVG paths or dot transform owned by rAF.
  const [initialRender] = useState(() => {
    const now = getNowMs();
    const state = createSparklineState(readActiveDownloadSpeed(), now);
    const geometry = buildSparklineGeometry(state, now);
    return {
      geometry,
      dotStyle: {
        transform: formatDotTransform(geometry.dotY, SPARKLINE_VB_H),
      },
    };
  });

  useEffect(() => {
    const plotEl = plotRef.current;
    const areaPathEl = areaPathRef.current;
    const linePathEl = linePathRef.current;
    const dotEl = dotRef.current;
    if (!plotEl || !areaPathEl || !linePathEl || !dotEl) return;

    let state = createSparklineState(readActiveDownloadSpeed(), getNowMs());
    let plotHeight = plotEl.clientHeight || SPARKLINE_VB_H;
    let stopLoop: (() => void) | undefined;

    const paint = () => {
      const geometry = buildSparklineGeometry(state, state.lastFrameMs);
      areaPathEl.setAttribute('d', geometry.areaPath);
      linePathEl.setAttribute('d', geometry.linePath);
      dotEl.style.transform = formatDotTransform(geometry.dotY, plotHeight);
    };

    const start = () => {
      stopLoop?.();
      stopLoop = document.hidden
        ? undefined
        : startSparklineLoop(
            reducedMotion,
            (nowMs) => {
              advanceSparklineState(state, nowMs, reducedMotion);
              paint();
            },
            () => state.lastFrameMs + SPARKLINE_SAMPLE_INTERVAL_MS,
          );
    };

    const unsubscribe = useDownloadStore.subscribe((storeState, prevState) => {
      if (storeState.version === prevState.version) return;
      if (storeState.viewsById.size === 0) return;
      state.targetSpeed = sanitizeSpeed(
        sumActiveDownloadSpeed(storeState.viewsById),
      );
    });

    const onVisibilityChange = () => {
      if (document.hidden) {
        stopLoop?.();
        stopLoop = undefined;
      } else {
        state = createSparklineState(readActiveDownloadSpeed(), getNowMs());
        paint();
        start();
      }
    };

    const resizeObserver =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver((entries) => {
            const nextHeight = entries[0]?.contentRect.height;
            if (nextHeight && nextHeight > 0 && nextHeight !== plotHeight) {
              plotHeight = nextHeight;
              paint();
            }
          })
        : undefined;
    resizeObserver?.observe(plotEl);

    paint();
    start();
    document.addEventListener('visibilitychange', onVisibilityChange);

    return () => {
      stopLoop?.();
      unsubscribe();
      resizeObserver?.disconnect();
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, [reducedMotion]);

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
      <div
        ref={plotRef}
        className="h-6 w-[calc(100%-5px)] overflow-hidden [contain:layout_style_paint]"
      >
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
          <path
            ref={areaPathRef}
            d={initialRender.geometry.areaPath}
            fill={`url(#${gradientId})`}
          />
          <path
            ref={linePathRef}
            d={initialRender.geometry.linePath}
            fill="none"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            vectorEffect="non-scaling-stroke"
          />
        </svg>
      </div>
      <span
        ref={dotRef}
        className={cn(
          'pointer-events-none absolute right-0.5 top-0 size-1.5 rounded-full ring-3 ring-current/20 will-change-transform',
          dotClass,
        )}
        style={initialRender.dotStyle}
      />
    </div>
  );
}

/**
 * Isolated WebSocket subscriber rendering a smoothly scrolling aggregate
 * download throughput sparkline without per-frame React re-renders.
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
