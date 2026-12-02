import { useEffect, useRef, useState } from 'react';

// Cap local clock extrapolation when the backend stops reporting (e.g. a
// dropped WebSocket or stalled recording) so the timer does not run away.
const MAX_EXTRAPOLATION_SECS = 10;
const MIN_TICK_DELAY_MS = 50;

interface Anchor {
  downloadId: string;
  baseSecs: number;
  receivedAtMs: number;
}

interface DisplayedState {
  downloadId: string;
  secs: number;
}

function estimateFloatSecs(anchor: Anchor, nowMs: number): number {
  if (anchor.baseSecs <= 0) return 0;
  const extraSecs = Math.min(
    MAX_EXTRAPOLATION_SECS,
    Math.max(0, (nowMs - anchor.receivedAtMs) / 1000),
  );
  return anchor.baseSecs + extraSecs;
}

/**
 * Smoothly advances an active download's displayed duration one whole second at
 * a time between server progress ticks, phase-aligned to whole-second
 * boundaries so local ticks do not beat against WebSocket updates. Pauses while
 * the browser tab is hidden and stays monotonic within the same download.
 */
export function useLiveDuration(
  downloadId: string,
  serverDurationSecs: number,
  active: boolean,
): number {
  const safeServerSecs =
    Number.isFinite(serverDurationSecs) && serverDurationSecs > 0
      ? serverDurationSecs
      : 0;

  const anchorRef = useRef<Anchor>({
    downloadId,
    baseSecs: safeServerSecs,
    receivedAtMs: performance.now(),
  });
  const [displayed, setDisplayed] = useState<DisplayedState>(() => ({
    downloadId,
    secs: Math.floor(safeServerSecs),
  }));

  // Re-anchor whenever the download changes or the backend reports a new
  // duration. Keep displayed whole seconds monotonic within the same download
  // unless the server reset the duration meaningfully.
  useEffect(() => {
    const now = performance.now();
    const prev = anchorRef.current;
    const isSameDownload = prev.downloadId === downloadId;
    const serverReset = !isSameDownload || safeServerSecs < prev.baseSecs - 5;

    anchorRef.current = {
      downloadId,
      baseSecs: safeServerSecs,
      receivedAtMs: now,
    };

    const nextWhole = Math.floor(safeServerSecs);
    setDisplayed((current) => {
      const nextSecs =
        serverReset || current.downloadId !== downloadId
          ? nextWhole
          : Math.max(current.secs, nextWhole);
      if (current.downloadId === downloadId && current.secs === nextSecs) {
        return current;
      }
      return { downloadId, secs: nextSecs };
    });
  }, [downloadId, safeServerSecs]);

  const hasServerDuration = safeServerSecs > 0;

  useEffect(() => {
    if (!active || !hasServerDuration) return;

    let timer: ReturnType<typeof setTimeout> | undefined;

    const scheduleNext = () => {
      if (timer !== undefined) clearTimeout(timer);
      if (typeof document !== 'undefined' && document.hidden) return;

      const now = performance.now();
      const elapsedSinceAnchor = (now - anchorRef.current.receivedAtMs) / 1000;
      if (elapsedSinceAnchor >= MAX_EXTRAPOLATION_SECS) return;

      const currentFloat = estimateFloatSecs(anchorRef.current, now);
      const frac = currentFloat - Math.floor(currentFloat);
      const delayMs = Math.max(MIN_TICK_DELAY_MS, Math.ceil((1 - frac) * 1000));
      timer = setTimeout(tick, delayMs);
    };

    const tick = () => {
      if (typeof document !== 'undefined' && document.hidden) return;
      const estimated = Math.floor(
        estimateFloatSecs(anchorRef.current, performance.now()),
      );
      setDisplayed((current) => {
        const nextSecs =
          current.downloadId === downloadId
            ? Math.max(current.secs, estimated)
            : estimated;
        if (current.downloadId === downloadId && current.secs === nextSecs) {
          return current;
        }
        return { downloadId, secs: nextSecs };
      });
      scheduleNext();
    };

    scheduleNext();

    const onVisibilityChange = () => {
      if (!document.hidden) tick();
    };
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', onVisibilityChange);
    }

    return () => {
      if (timer !== undefined) clearTimeout(timer);
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', onVisibilityChange);
      }
    };
  }, [active, downloadId, hasServerDuration, safeServerSecs]);

  // Avoid a 1-render flash of the prior download's duration if `downloadId`
  // switches on a reused hook instance.
  return displayed.downloadId === downloadId
    ? displayed.secs
    : Math.floor(safeServerSecs);
}
