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

const ROLL_SECS = 0.6;
// A roll redraws the page at the display's refresh rate. A figure that changes
// again within this time is live and jumps to each new value, so that the page
// is not kept drawing. Most recordings report twice a second, but some only
// once per finished chunk of the stream, which can take several seconds.
const LIVE_GAP_MS = 8000;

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
  const currentAnimatedValue = useRef(toFiniteNumber(value));
  const lastChangeAtMs = useRef(-Infinity);

  // Freeze mount-time text so React never overwrites the live DOM text node
  // with the new target value during render before the roll starts from
  // `currentAnimatedValue` (which would cause a one-frame forward flash and
  // snap-back).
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

    const now = performance.now();
    const isLive = now - lastChangeAtMs.current < LIVE_GAP_MS;
    lastChangeAtMs.current = now;

    // Browsers suspend `requestAnimationFrame` in hidden tabs, and users with
    // reduced motion prefer direct updates.
    if (isLive || document.hidden || prefersReducedMotion) {
      currentAnimatedValue.current = target;
      writeText(target);
      return;
    }

    const controls = animate(currentAnimatedValue.current, target, {
      duration: ROLL_SECS,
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
