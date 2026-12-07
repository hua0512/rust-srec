import { useEffect, useRef, useState } from 'react';
import { animate } from 'motion';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';

export interface CountUpParts {
  value: string;
  unit?: string;
}

interface CountUpProps {
  value: number | bigint;
  formatter?: (value: number | bigint) => string;
  /** Optional split formatter rendering the numeric value and unit in separate spans. */
  formatParts?: (value: number | bigint) => CountUpParts;
  className?: string;
  valueClassName?: string;
  unitClassName?: string;
}

// Live figures arrive irregularly: progress is applied in batches, and some
// recordings report only once per finished chunk of the stream. Each change is
// tweened linearly over a running average of the gap between changes, stretched
// slightly so the tween is usually still running when the next value arrives.
// The bounds keep long gaps (a hidden tab, a stalled stream) from producing a
// tween that lags far behind.
const MIN_GAP_SECS = 0.25;
const MAX_GAP_SECS = 4;
const SNAP_RESET_GAP_SECS = 8;
const FIRST_TWEEN_SECS = 0.6;
const GAP_SMOOTHING = 0.3;
const TWEEN_STRETCH = 1.25;

function toFiniteNumber(value: number | bigint): number {
  const num = Number(value);
  return Number.isFinite(num) ? num : 0;
}

export function CountUp({
  value,
  formatter,
  formatParts,
  className,
  valueClassName,
  unitClassName,
}: CountUpProps) {
  const prefersReducedMotion = usePrefersReducedMotion();
  const valueNodeRef = useRef<HTMLSpanElement>(null);
  const unitNodeRef = useRef<HTMLSpanElement>(null);
  const prevValueString = useRef(value.toString());
  // Track the current animated value to support smooth interruptions.
  const currentAnimatedValue = useRef(toFiniteNumber(value));
  const lastChangeAtMs = useRef<number | undefined>(undefined);
  const averageGapSecs = useRef<number | undefined>(undefined);

  // Freeze mount-time text so React never overwrites the live DOM text node
  // with the new target value during render before the tween picks up from
  // `currentAnimatedValue` (which would cause a one-frame forward flash and
  // snap-back on every update).
  const [initialText] = useState(() =>
    formatter ? formatter(value) : value.toString(),
  );
  const [initialParts] = useState<CountUpParts | null>(() =>
    formatParts ? formatParts(value) : null,
  );

  // Callers commonly pass inline formatters whose identities change on every
  // parent render. Reading them from refs keeps the running tween out of the
  // effect's dependencies while still formatting with the latest function.
  const formatterRef = useRef(formatter);
  const formatPartsRef = useRef(formatParts);
  useEffect(() => {
    formatterRef.current = formatter;
    formatPartsRef.current = formatParts;
  }, [formatter, formatParts]);

  useEffect(() => {
    const valueNode = valueNodeRef.current;
    if (!valueNode) return;

    const target = toFiniteNumber(value);
    const valueString = value.toString();

    // Also re-enter when a prior cleanup stopped the tween mid-flight (e.g.
    // StrictEffects / HMR) before `currentAnimatedValue` reached `target`.
    if (
      valueString === prevValueString.current &&
      currentAnimatedValue.current === target
    ) {
      return;
    }

    const writeText = (latest: number) => {
      const partsFn = formatPartsRef.current;
      if (partsFn) {
        const parts = partsFn(latest);
        if (valueNodeRef.current) {
          valueNodeRef.current.textContent = parts.value;
        }
        if (unitNodeRef.current) {
          unitNodeRef.current.textContent = parts.unit ?? '';
        }
      } else if (valueNodeRef.current) {
        const format = formatterRef.current;
        valueNodeRef.current.textContent = format
          ? format(latest)
          : Math.round(latest).toString();
      }
    };

    prevValueString.current = valueString;

    // Browsers suspend `requestAnimationFrame` in hidden tabs, and users with
    // reduced motion prefer direct updates. Snap straight to `target` and
    // reset gap pacing so restoring the tab does not crawl from stale values.
    if (
      (typeof document !== 'undefined' && document.hidden) ||
      prefersReducedMotion
    ) {
      currentAnimatedValue.current = target;
      lastChangeAtMs.current = undefined;
      averageGapSecs.current = undefined;
      writeText(target);
      return;
    }

    const start = currentAnimatedValue.current;
    const now = performance.now();
    const previous = lastChangeAtMs.current;
    lastChangeAtMs.current = now;

    let duration = FIRST_TWEEN_SECS;
    if (previous !== undefined) {
      const rawGapSecs = (now - previous) / 1000;
      if (rawGapSecs >= SNAP_RESET_GAP_SECS) {
        // After a long pause (e.g. background tab), catch up crisply and reset
        // the gap estimate rather than stretching the stale gap.
        averageGapSecs.current = undefined;
        duration = FIRST_TWEEN_SECS;
      } else {
        const gap = Math.min(MAX_GAP_SECS, Math.max(MIN_GAP_SECS, rawGapSecs));
        const average =
          averageGapSecs.current === undefined
            ? gap
            : averageGapSecs.current +
              GAP_SMOOTHING * (gap - averageGapSecs.current);
        averageGapSecs.current = average;
        duration = average * TWEEN_STRETCH;
      }
    }

    const controls = animate(start, target, {
      duration,
      ease: 'linear',
      onUpdate: (latest) => {
        currentAnimatedValue.current = latest;
        writeText(latest);
      },
    });

    return () => controls.stop();
  }, [value, prefersReducedMotion]);

  if (formatParts && initialParts) {
    return (
      <span className={className}>
        <span ref={valueNodeRef} className={valueClassName}>
          {initialParts.value}
        </span>
        <span ref={unitNodeRef} className={unitClassName}>
          {initialParts.unit ?? ''}
        </span>
      </span>
    );
  }

  return (
    <span ref={valueNodeRef} className={className}>
      {initialText}
    </span>
  );
}
