import { useCallback, useEffect, useRef } from 'react';

/**
 * How long progress ticks are held before they are applied. Every active
 * transfer reports about once a second or more often, each at its own moment,
 * so applying them one by one re-renders and re-lays-out the page once per
 * message. Collecting them into one update per window keeps each figure at its
 * own cadence while the page updates only a couple of times a second.
 */
export const PROGRESS_FLUSH_MS = 500;

/**
 * Times when held progress ticks are applied. The caller keeps the pending
 * ticks and passes `apply`, which hands them on; `schedule` after each tick
 * applies them once per window, and `flush` applies them now, before an event
 * that must not overtake them.
 *
 * A hidden page (a background tab, or the desktop window minimised to the
 * tray, often for hours) shows nothing, so its ticks wait for the page to
 * become visible instead of re-rendering every progress card.
 */
export function useProgressFlush(apply: () => void) {
  const applyRef = useRef(apply);
  useEffect(() => {
    applyRef.current = apply;
  });
  const timerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const cancel = useCallback(() => {
    clearTimeout(timerRef.current);
    timerRef.current = undefined;
  }, []);

  const flush = useCallback(() => {
    cancel();
    applyRef.current();
  }, [cancel]);

  const schedule = useCallback(() => {
    if (timerRef.current === undefined && !document.hidden) {
      timerRef.current = setTimeout(flush, PROGRESS_FLUSH_MS);
    }
  }, [flush]);

  useEffect(() => {
    const onVisibilityChange = () => {
      if (!document.hidden) flush();
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      document.removeEventListener('visibilitychange', onVisibilityChange);
      cancel();
    };
  }, [flush, cancel]);

  return { schedule, flush, cancel };
}
