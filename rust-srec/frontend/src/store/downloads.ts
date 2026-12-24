import { create } from 'zustand';

// Connection status type
export type ConnectionStatus =
  | 'disconnected'
  | 'connecting'
  | 'connected'
  | 'error';

// Plain object versions of proto types for store state
export interface DownloadMeta {
  manualSplit?: ManualSplitState;
  downloadId: string;
  streamerId: string;
  sessionId: string;
  engineType: string;
  startedAtMs: bigint;
  updatedAtMs: bigint;
  cdnHost: string;
  downloadUrl: string;
}

export interface ManualSplitState {
  supported: boolean;
  unavailableReason: string;
  requestId: bigint;
  revision: bigint;
  status: string;
  expiryReason: string;
}

export interface DownloadMetrics {
  downloadId: string;
  status: string;
  bytesDownloaded: bigint;
  durationSecs: number;
  speedBytesPerSec: bigint;
  segmentsCompleted: number;
  mediaDurationSecs: number;
  playbackRatio: number;
}

export interface DownloadState {
  meta: DownloadMeta;
  metrics: DownloadMetrics;
}

export interface Download {
  downloadId: string;

  // Meta
  streamerId: string;
  sessionId: string;
  engineType: string;
  startedAtMs: bigint;
  updatedAtMs: bigint;
  cdnHost: string;
  downloadUrl: string;

  // Metrics
  status: string;
  bytesDownloaded: bigint;
  durationSecs: number;
  speedBytesPerSec: bigint;
  segmentsCompleted: number;
  mediaDurationSecs: number;
  playbackRatio: number;
}

/**
 * Whether a download's `playbackRatio` of `0` means the rate estimator is
 * still warming up (startup or waiting for the first span of segments while
 * bytes are flowing) rather than a genuine stall.
 */
export function isPlaybackRatioWarmingUp(
  download: Pick<
    Download,
    'playbackRatio' | 'mediaDurationSecs' | 'speedBytesPerSec' | 'durationSecs'
  >,
): boolean {
  return (
    download.playbackRatio <= 0 &&
    (download.mediaDurationSecs <= 0 ||
      download.speedBytesPerSec > 0n ||
      download.durationSecs < 2)
  );
}

/** Sums aggregate throughput across all active downloads in bytes/sec. */
export function sumActiveDownloadSpeed(
  viewsById: ReadonlyMap<string, Pick<Download, 'speedBytesPerSec'>>,
): number {
  let totalSpeed = 0n;
  for (const view of viewsById.values()) {
    totalSpeed += view.speedBytesPerSec;
  }
  return Number(totalSpeed);
}

// Streamers parked on the concurrency queue: live but waiting for a
// download slot. Surfaced on the streamer card as a "Queued" badge.
export interface QueuedEntry {
  streamerId: string;
  sessionId: string;
  streamerName: string;
  engineType: string;
  queuedAtMs: bigint;
  isHighPriority: boolean;
}

function emptyMeta(downloadId: string): DownloadMeta {
  return {
    downloadId,
    streamerId: '',
    sessionId: '',
    engineType: '',
    startedAtMs: 0n,
    updatedAtMs: 0n,
    cdnHost: '',
    downloadUrl: '',
  };
}

function emptyMetrics(downloadId: string): DownloadMetrics {
  return {
    downloadId,
    status: '',
    bytesDownloaded: 0n,
    durationSecs: 0,
    speedBytesPerSec: 0n,
    segmentsCompleted: 0,
    mediaDurationSecs: 0,
    playbackRatio: 0,
  };
}

function toView(meta: DownloadMeta, metrics: DownloadMetrics): Download {
  const downloadId = meta.downloadId || metrics.downloadId;
  return {
    downloadId,
    streamerId: meta.streamerId,
    sessionId: meta.sessionId,
    engineType: meta.engineType,
    startedAtMs: meta.startedAtMs,
    updatedAtMs: meta.updatedAtMs,
    cdnHost: meta.cdnHost,
    downloadUrl: meta.downloadUrl,

    status: metrics.status,
    bytesDownloaded: metrics.bytesDownloaded,
    durationSecs: metrics.durationSecs,
    speedBytesPerSec: metrics.speedBytesPerSec,
    segmentsCompleted: metrics.segmentsCompleted,
    mediaDurationSecs: metrics.mediaDurationSecs,
    playbackRatio: metrics.playbackRatio,
  };
}

interface DownloadStoreState {
  manualSplitById: Map<string, ManualSplitState>;
  upsertManualSplit: (downloadId: string, split: ManualSplitState) => void;
  metaById: Map<string, DownloadMeta>;
  metricsById: Map<string, DownloadMetrics>;
  viewsById: Map<string, Download>;
  // Download IDs that have received a terminal event, keyed to the
  // wall-clock ms of that event. Used to ignore out-of-order metrics/meta
  // that arrive after termination. Cleared on snapshot/clearAll; entries
  // older than TERMINATED_TTL_MS are dropped by sweepTerminatedDownloads so
  // the map stays bounded across a long-lived connection.
  terminatedIds: Map<string, number>;
  // Streamers waiting for a download slot. Keyed by streamerId so the
  // card lookup is O(1). At most one entry per streamer (the queue
  // itself dedupes by session_id, and the streamer card only renders
  // one badge).
  queuedByStreamer: Map<string, QueuedEntry>;
  // Bumps on any mutation; can be selected to force rerenders.
  version: number;
  connectionStatus: ConnectionStatus;
  // Whether the server has listed its downloads, so that a streamer without
  // one here is known to have none.
  hasSnapshot: boolean;

  // Actions
  setSnapshot: (downloads: DownloadState[], queued: QueuedEntry[]) => void;
  upsertMeta: (meta: DownloadMeta) => void;
  upsertMetrics: (metrics: DownloadMetrics) => void;
  // Applies metrics in arrival order as one store update, so a burst of
  // progress ticks costs subscribers a single re-render.
  upsertMetricsBatch: (batch: DownloadMetrics[]) => void;
  removeDownload: (downloadId: string) => void;
  setQueued: (entry: QueuedEntry) => void;
  clearQueuedByStreamer: (streamerId: string) => void;
  setConnectionStatus: (status: ConnectionStatus) => void;
  clearAll: () => void;

  // Selectors
  getDownloadsByStreamer: (streamerId: string) => Download[];
  getFirstDownloadByStreamer: (streamerId: string) => Download | undefined;
  getQueuedForStreamer: (streamerId: string) => QueuedEntry | undefined;
}

export const useDownloadStore = create<DownloadStoreState>((set, get) => ({
  manualSplitById: new Map(),
  upsertManualSplit: (downloadId, split) =>
    set((state) => {
      if (state.terminatedIds.has(downloadId)) return state;
      const previous = state.manualSplitById.get(downloadId);
      if (previous && previous.revision >= split.revision) return state;
      state.manualSplitById.set(downloadId, split);
      return { version: state.version + 1 };
    }),
  metaById: new Map(),
  metricsById: new Map(),
  viewsById: new Map(),
  terminatedIds: new Map(),
  queuedByStreamer: new Map(),
  version: 0,
  connectionStatus: 'disconnected',
  hasSnapshot: false,

  setSnapshot: (downloads, queued) =>
    set((state) => {
      state.manualSplitById.clear();
      state.metaById.clear();
      state.metricsById.clear();
      state.viewsById.clear();
      state.terminatedIds.clear();
      state.queuedByStreamer.clear();
      for (const d of downloads) {
        const id = d.meta.downloadId || d.metrics.downloadId;
        if (d.meta.manualSplit)
          state.manualSplitById.set(id, d.meta.manualSplit);
        state.metaById.set(id, d.meta);
        state.metricsById.set(id, d.metrics);
        state.viewsById.set(id, toView(d.meta, d.metrics));
      }
      for (const q of queued) {
        state.queuedByStreamer.set(q.streamerId, q);
      }
      return {
        metaById: state.metaById,
        metricsById: state.metricsById,
        viewsById: state.viewsById,
        terminatedIds: state.terminatedIds,
        queuedByStreamer: state.queuedByStreamer,
        version: state.version + 1,
        hasSnapshot: true,
      };
    }),

  upsertMeta: (meta) =>
    set((state) => {
      const id = meta.downloadId;
      if (state.terminatedIds.has(id)) return state;

      const existing = state.metaById.get(id);

      // Coalesce out-of-order meta updates.
      // If server doesn't provide updatedAtMs (0), we can't order, but avoid
      // overriding versioned meta with unversioned updates.
      const incomingUpdatedAtMs = meta.updatedAtMs;
      const existingUpdatedAtMs = existing?.updatedAtMs ?? 0n;
      if (
        incomingUpdatedAtMs !== 0n &&
        existingUpdatedAtMs !== 0n &&
        incomingUpdatedAtMs < existingUpdatedAtMs
      ) {
        return state;
      }
      if (incomingUpdatedAtMs === 0n && existingUpdatedAtMs !== 0n) {
        return state;
      }

      const newMeta = { ...(existing ?? emptyMeta(id)), ...meta };
      state.metaById.set(id, newMeta);

      // Ensure metrics exists for join selectors.
      if (!state.metricsById.has(id)) {
        state.metricsById.set(id, emptyMetrics(id));
      }

      // Update view
      const metrics = state.metricsById.get(id)!;
      state.viewsById.set(id, toView(newMeta, metrics));

      // Receiving meta means the download has a real id and is no
      // longer queued; defensively clear the queued badge for this
      // streamer so a stale entry from a missed event doesn't linger.
      state.queuedByStreamer.delete(newMeta.streamerId);

      return {
        metaById: state.metaById,
        metricsById: state.metricsById,
        viewsById: state.viewsById,
        terminatedIds: state.terminatedIds,
        queuedByStreamer: state.queuedByStreamer,
        version: state.version + 1,
      };
    }),

  upsertMetrics: (metrics) => get().upsertMetricsBatch([metrics]),

  upsertMetricsBatch: (batch) =>
    set((state) => {
      let changed = false;
      for (const metrics of batch) {
        const id = metrics.downloadId;
        if (state.terminatedIds.has(id)) continue;

        const existing = state.metricsById.get(id);
        const newMetrics = { ...(existing ?? emptyMetrics(id)), ...metrics };
        state.metricsById.set(id, newMetrics);

        // Ensure meta exists for join selectors.
        if (!state.metaById.has(id)) {
          state.metaById.set(id, emptyMeta(id));
        }

        // Update view
        const meta = state.metaById.get(id)!;
        state.viewsById.set(id, toView(meta, newMetrics));
        changed = true;
      }
      if (!changed) return state;

      return {
        metaById: state.metaById,
        metricsById: state.metricsById,
        viewsById: state.viewsById,
        terminatedIds: state.terminatedIds,
        queuedByStreamer: state.queuedByStreamer,
        version: state.version + 1,
      };
    }),

  removeDownload: (downloadId) =>
    set((state) => {
      state.manualSplitById.delete(downloadId);
      state.terminatedIds.set(downloadId, Date.now());
      const had =
        state.metaById.delete(downloadId) ||
        state.metricsById.delete(downloadId);
      if (!had) return state;
      state.metricsById.delete(downloadId);
      state.viewsById.delete(downloadId);
      return {
        metaById: state.metaById,
        metricsById: state.metricsById,
        viewsById: state.viewsById,
        terminatedIds: state.terminatedIds,
        queuedByStreamer: state.queuedByStreamer,
        version: state.version + 1,
      };
    }),

  setQueued: (entry) =>
    set((state) => {
      state.queuedByStreamer.set(entry.streamerId, entry);
      return {
        metaById: state.metaById,
        metricsById: state.metricsById,
        viewsById: state.viewsById,
        terminatedIds: state.terminatedIds,
        queuedByStreamer: state.queuedByStreamer,
        version: state.version + 1,
      };
    }),

  clearQueuedByStreamer: (streamerId) =>
    set((state) => {
      if (!state.queuedByStreamer.delete(streamerId)) return state;
      return {
        metaById: state.metaById,
        metricsById: state.metricsById,
        viewsById: state.viewsById,
        terminatedIds: state.terminatedIds,
        queuedByStreamer: state.queuedByStreamer,
        version: state.version + 1,
      };
    }),

  setConnectionStatus: (status) => set({ connectionStatus: status }),

  clearAll: () =>
    set((state) => {
      state.manualSplitById.clear();
      state.metaById.clear();
      state.metricsById.clear();
      state.viewsById.clear();
      state.terminatedIds.clear();
      state.queuedByStreamer.clear();
      return {
        metaById: state.metaById,
        metricsById: state.metricsById,
        viewsById: state.viewsById,
        terminatedIds: state.terminatedIds,
        queuedByStreamer: state.queuedByStreamer,
        version: state.version + 1,
        connectionStatus: 'disconnected',
        hasSnapshot: false,
      };
    }),

  getDownloadsByStreamer: (streamerId) => {
    const viewsById = get().viewsById;
    const result: Download[] = [];
    for (const view of viewsById.values()) {
      if (view.streamerId === streamerId) {
        result.push(view);
      }
    }
    return result;
  },

  getFirstDownloadByStreamer: (streamerId) => {
    for (const view of get().viewsById.values()) {
      if (view.streamerId === streamerId) return view;
    }
    return undefined;
  },

  getQueuedForStreamer: (streamerId) => get().queuedByStreamer.get(streamerId),
}));

// A terminated marker only needs to outlive the server's event pipeline on
// out-of-order meta/metrics after a terminal event; minutes later any such
// update is long gone. Same retention/sweep pattern as store/uploads.ts.
export const TERMINATED_TTL_MS = 2 * 60 * 1000;
const TERMINATED_SWEEP_INTERVAL_MS = 30 * 1000;

// Exported so tests can drive the sweep directly with a synthetic clock.
// No version bump: nothing renders these ids.
export function sweepTerminatedDownloads(nowMs = Date.now()): void {
  const { terminatedIds } = useDownloadStore.getState();
  for (const [downloadId, terminatedAtMs] of terminatedIds) {
    if (nowMs - terminatedAtMs >= TERMINATED_TTL_MS) {
      terminatedIds.delete(downloadId);
    }
  }
}

// A hidden page holds its progress ticks until it is shown again (see
// WebSocketProvider). A late tick for an ended download can be among them, so
// the ended marker must outlive the hold or the flush would recreate the entry.
if (typeof window !== 'undefined') {
  setInterval(() => {
    if (!document.hidden) sweepTerminatedDownloads();
  }, TERMINATED_SWEEP_INTERVAL_MS);
}
