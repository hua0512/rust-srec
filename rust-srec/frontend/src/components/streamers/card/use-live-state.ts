import { useEffect, useReducer } from 'react';
import { useShallow } from 'zustand/react/shallow';

import type { Streamer } from '@/api/schemas/streamer';
import { useHydrated } from '@/hooks/use-hydrated';
import { useDownloadStore } from '@/store/downloads';
import { hasStrongRecoverySignal, monitoringState } from './recovery-state';
import { streamerProblem } from './streamer-problem';
import { useStreamerStatus } from './use-streamer-status';

/** Renders the caller again when `time` has passed. */
function useRenderAfter(time: Date | null) {
  const [, render] = useReducer((renders: number) => renders + 1, 0);
  const at = time?.getTime();
  useEffect(() => {
    if (at === undefined || !(at > Date.now())) return;
    // A little late, because timers may fire just before their time.
    const timer = setTimeout(render, at - Date.now() + 100);
    return () => clearTimeout(timer);
  }, [at]);
}

/**
 * What a streamer is doing now: its stored state, corrected by the downloads
 * the live connection reports.
 *
 * Reads only which download runs and whether it has made enough progress to
 * count as recovered. Components that show the figures of a download read them
 * from the store, so that a progress tick re-renders those alone.
 */
export function useStreamerLiveState(streamer: Streamer) {
  const activeDownloadId = useDownloadStore(
    (state) => state.getFirstDownloadByStreamer(streamer.id)?.downloadId,
  );
  const hasRecoverySignal = useDownloadStore((state) =>
    hasStrongRecoverySignal(state.getFirstDownloadByStreamer(streamer.id)),
  );
  // Set while the streamer is live but waits for a free download slot. The
  // store clears it once the download starts or is given up.
  const queuedEntry = useDownloadStore(
    useShallow((state) => state.getQueuedForStreamer(streamer.id)),
  );

  const knowsDownloads = useDownloadStore((state) => state.hasSnapshot);

  const hydrated = useHydrated();
  const monitoring = monitoringState(
    streamer,
    hasRecoverySignal,
    hydrated ? new Date() : null,
  );
  useRenderAfter(monitoring.disabledUntil);

  const problem = streamerProblem(streamer, monitoring);
  // Until the live connection has listed the downloads, the group tells: the
  // server puts a streamer with a problem under live only while it records them.
  const isRecording =
    activeDownloadId !== undefined ||
    (!knowsDownloads && problem !== null && streamer.group === 'live');
  const status = useStreamerStatus(
    streamer,
    monitoring,
    isRecording,
    queuedEntry,
  );

  return {
    activeDownloadId,
    isRecording,
    isQueued: queuedEntry !== undefined,
    /** False until the live connection has listed the running downloads. */
    knowsDownloads,
    monitoring,
    status,
    problem: isRecording ? null : problem,
  };
}

export type StreamerLiveState = ReturnType<typeof useStreamerLiveState>;
