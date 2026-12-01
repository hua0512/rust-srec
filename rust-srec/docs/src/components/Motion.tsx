import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from 'react';

const useIsomorphicLayoutEffect =
  typeof window !== 'undefined' ? useLayoutEffect : useEffect;

export interface IndicatorRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function useSlidingIndicator<T extends HTMLElement = HTMLDivElement>(
  activeKey: string | number,
) {
  const containerRef = useRef<T>(null);
  const [indicator, setIndicator] = useState<IndicatorRect | null>(null);
  const [animated, setAnimated] = useState(false);
  const hasMeasuredRef = useRef(false);

  useIsomorphicLayoutEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    let rafId = 0;

    const measure = () => {
      const activeEl =
        container.querySelector<HTMLElement>('[data-tab-active="true"]') ??
        container.querySelector<HTMLElement>('[aria-selected="true"]');

      if (!activeEl || activeEl.offsetWidth === 0 || activeEl.offsetHeight === 0) {
        return;
      }

      const cRect = container.getBoundingClientRect();
      const aRect = activeEl.getBoundingClientRect();
      const next: IndicatorRect = {
        x: Math.round((aRect.left - cRect.left - container.clientLeft + container.scrollLeft) * 10) / 10,
        y: Math.round((aRect.top - cRect.top - container.clientTop + container.scrollTop) * 10) / 10,
        w: Math.round(aRect.width * 10) / 10,
        h: Math.round(aRect.height * 10) / 10,
      };

      setIndicator((prev) =>
        prev &&
        prev.x === next.x &&
        prev.y === next.y &&
        prev.w === next.w &&
        prev.h === next.h
          ? prev
          : next,
      );

      if (!hasMeasuredRef.current) {
        hasMeasuredRef.current = true;
        rafId = window.requestAnimationFrame(() => setAnimated(true));
      }
    };

    measure();

    let ro: ResizeObserver | undefined;
    if (typeof ResizeObserver !== 'undefined') {
      ro = new ResizeObserver(measure);
      ro.observe(container);
    }

    let cancelled = false;
    void document.fonts?.ready?.then(() => {
      if (!cancelled) measure();
    });

    return () => {
      cancelled = true;
      if (rafId) window.cancelAnimationFrame(rafId);
      ro?.disconnect();
    };
  }, [activeKey]);

  return {
    containerRef,
    indicator,
    ready: indicator !== null,
    animated,
  };
}

export function SlidingIndicator({
  indicator,
  animated,
  className = '',
}: {
  indicator: IndicatorRect | null;
  animated: boolean;
  className?: string;
}) {
  if (!indicator) return null;

  return (
    <span
      aria-hidden="true"
      className={`rs-tab-indicator pointer-events-none absolute top-0 left-0 z-0 bg-[var(--surface)] shadow-2xs ring-1 ring-[var(--border)] ${
        animated ? 'rs-tab-indicator-animated' : ''
      } ${className}`}
      style={{
        width: `${indicator.w}px`,
        height: `${indicator.h}px`,
        transform: `translate3d(${indicator.x}px, ${indicator.y}px, 0)`,
      }}
    />
  );
}

export function Reveal({
  children,
  className = '',
  delay = 0,
}: {
  children: ReactNode;
  className?: string;
  delay?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<'idle' | 'hidden' | 'visible'>('idle');

  useEffect(() => {
    const el = ref.current;
    if (!el) return;

    if (
      typeof IntersectionObserver === 'undefined' ||
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    ) {
      return;
    }

    const rect = el.getBoundingClientRect();
    if (rect.top < window.innerHeight * 0.96) {
      return;
    }

    setState('hidden');
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setState('visible');
          observer.disconnect();
        }
      },
      { threshold: 0.08, rootMargin: '0px 0px -40px 0px' },
    );
    observer.observe(el);

    return () => observer.disconnect();
  }, []);

  return (
    <div
      ref={ref}
      data-reveal={state}
      className={`rs-reveal ${className}`}
      style={delay ? ({ '--reveal-delay': `${delay}ms` } as CSSProperties) : undefined}
    >
      {children}
    </div>
  );
}
