import { useCallback, useEffect, useMemo, useRef, ReactNode } from 'react';
import { useRouteContext } from '@tanstack/react-router';
import {
  useQuery,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query';
import { fromBinary } from '@bufbuild/protobuf';
import { queryKeys } from '@/api/query-keys';
import { sessionPollInterval, sessionQueryOptions } from '@/api/session';
import { useDownloadStore, type DownloadMetrics } from '@/store/downloads';
import { useUploadStore } from '@/store/uploads';
import type {
  JobStartedInput,
  UploadFailedInput,
  UploadProgressInput,
  UploadStartedInput,
} from '@/store/uploads';
import type {
  JobStarted as WireJobStarted,
  StreamerCheckRecorded as WireCheckRecorded,
  StreamerCredentialBlock as WireCredentialBlock,
  StreamerDanmuLink as WireDanmuLink,
  UploadProgress as WireUploadProgress,
  UploadStarted as WireUploadStarted,
  UploadTerminal as WireUploadTerminal,
} from '@/api/proto/gen/download_progress_pb.js';
import {
  WsMessageSchema,
  EventType,
  JobPhase as WireJobPhase,
  UploadTerminalStatus,
} from '@/api/proto/gen/download_progress_pb.js';
import { useAuthedWebSocket } from '@/hooks/use-authed-websocket';
import { WebSocketContext } from './WebSocketContext';
import {
  StreamerCheckHistoryEntrySchema,
  type StreamerCheckHistoryEntry,
} from '@/api/schemas/check-history';
import { UnavailableReasonSchema } from '@/api/schemas/credential-profiles';
import type { JobPhase } from '@/api/schemas/session';
import type {
  CredentialBlock,
  Streamer,
  UnrecordableInfo,
} from '@/api/schemas/streamer';
import { invalidateCredentialAttention } from '@/api/credential-profiles';
import { invalidateBigoNotificationStatus } from '@/api/platform-configs';

/**
 * How long progress ticks are held before they reach the stores. Every active
 * download and upload reports about once a second, each at its own moment, so
 * applying them one by one re-renders and re-lays-out the page once per
 * message. Collecting them into one update per window keeps each figure at its
 * one-second cadence while the page updates only a couple of times a second.
 */
export const PROGRESS_FLUSH_MS = 500;

/** Longest a finished segment waits before its session's lists are re-read. */
const SEGMENT_REFRESH_MS = 30_000;

export async function handleUploadTerminal(
  queryClient: QueryClient,
  terminal: Pick<
    WireUploadTerminal,
    | 'jobId'
    | 'streamerId'
    | 'status'
    | 'error'
    | 'filesSucceeded'
    | 'filesFailed'
  >,
  actions: {
    removeUpload: (jobId: string) => void;
    failUpload: (failed: UploadFailedInput) => void;
  },
) {
  if (terminal.status === UploadTerminalStatus.FAILED) {
    actions.failUpload({
      jobId: terminal.jobId,
      streamerId: terminal.streamerId,
      error: terminal.error,
      filesSucceeded: terminal.filesSucceeded,
      filesFailed: terminal.filesFailed,
    });
  } else {
    actions.removeUpload(terminal.jobId);
  }
  await queryClient.invalidateQueries({
    queryKey: queryKeys.pipeline.jobs.uploads(terminal.jobId),
  });
}

function patchStreamerCaches(
  queryClient: QueryClient,
  streamerId: string,
  patch: (streamer: Streamer) => Streamer,
) {
  for (const [queryKey, data] of queryClient.getQueriesData<unknown>({
    queryKey: queryKeys.streamers.lists(),
  })) {
    const items = (data as { items?: unknown } | undefined)?.items;
    if (!Array.isArray(items)) {
      continue;
    }
    let changed = false;
    const nextItems = (items as Streamer[]).map((item) => {
      if (item?.id !== streamerId) return item;
      const next = patch(item);
      if (next !== item) changed = true;
      return next;
    });
    if (!changed) {
      continue;
    }
    queryClient.setQueryData(queryKey, {
      ...(data as object),
      items: nextItems,
    });
  }
  const detailKey = queryKeys.streamers.detail(streamerId);
  const detail = queryClient.getQueryData<Streamer>(detailKey);
  if (detail) {
    const next = patch(detail);
    if (next !== detail) {
      queryClient.setQueryData(detailKey, next);
    }
  }
}

function sameCredentialBlock(
  a: CredentialBlock | null | undefined,
  b: CredentialBlock | null,
): boolean {
  if (!a && !b) return true;
  if (!a || !b) return false;
  return (
    a.reason === b.reason &&
    a.platform_id === b.platform_id &&
    a.since === b.since
  );
}

function sameUnrecordable(
  a: UnrecordableInfo | null | undefined,
  b: UnrecordableInfo | null,
): boolean {
  if (!a && !b) return true;
  if (!a || !b) return false;
  return a.reason === b.reason && (a.until ?? null) === (b.until ?? null);
}

/**
 * Applies a streamer's credential block change to every cached copy of the
 * streamer: the list pages, the dashboard and the streamer's own page. The
 * REST responses carry the current block; this keeps cards current between
 * their polls.
 */
export function applyCredentialBlock(
  queryClient: QueryClient,
  wire: Pick<
    WireCredentialBlock,
    'streamerId' | 'blocked' | 'reason' | 'platformId' | 'sinceMs'
  >,
) {
  const block: CredentialBlock | null = wire.blocked
    ? {
        reason: UnavailableReasonSchema.parse(wire.reason),
        platform_id: wire.platformId,
        since: new Date(Number(wire.sinceMs)).toISOString(),
      }
    : null;
  patchStreamerCaches(queryClient, wire.streamerId, (streamer) =>
    sameCredentialBlock(streamer.credential_blocked, block)
      ? streamer
      : { ...streamer, credential_blocked: block },
  );
}

/** Applies a change of a recording's chat link to every cached copy of the streamer. */
export function applyDanmuLink(
  queryClient: QueryClient,
  wire: Pick<WireDanmuLink, 'streamerId' | 'downSinceMs'>,
) {
  const downSince =
    wire.downSinceMs === undefined
      ? null
      : new Date(Number(wire.downSinceMs)).toISOString();
  patchStreamerCaches(queryClient, wire.streamerId, (streamer) =>
    (streamer.danmu_down_since ?? null) === downSince
      ? streamer
      : { ...streamer, danmu_down_since: downSince },
  );
}

/**
 * Keeps cached streamer cards in sync with the latest check-history
 * unrecordable diagnostic. Transient errors preserve the last known diagnostic
 * while plain offline, live, filtered, and fatal outcomes clear it.
 */
export function applyUnrecordableFromCheck(
  queryClient: QueryClient,
  streamerId: string,
  entry: Pick<
    StreamerCheckHistoryEntry,
    'outcome' | 'unrecordable_reason' | 'unrecordable_until'
  >,
) {
  if (entry.outcome === 'transient_error') {
    return;
  }
  const unrecordable: UnrecordableInfo | null =
    entry.outcome === 'offline' && entry.unrecordable_reason
      ? {
          reason: entry.unrecordable_reason,
          until: entry.unrecordable_until ?? null,
        }
      : null;
  patchStreamerCaches(queryClient, streamerId, (streamer) => {
    if (!streamer.enabled && unrecordable !== null) {
      return streamer;
    }
    if (sameUnrecordable(streamer.unrecordable, unrecordable)) {
      return streamer;
    }
    return { ...streamer, unrecordable };
  });
}

/**
 * Translates a check-history frame into the REST entry shape, so the cached
 * entries stay homogeneous whichever path delivered them. The proto marks an
 * absent value with an empty string, the REST shape with `null`. Malformed
 * stream JSON degrades to `null`, as the REST handler does, rather than
 * dropping the bar; a frame that still fails the schema returns `null`.
 */
export function checkHistoryEntryFromWire(
  wire: WireCheckRecorded,
): StreamerCheckHistoryEntry | null {
  const parseJson = (raw: string): unknown => {
    if (!raw) return null;
    try {
      return JSON.parse(raw);
    } catch {
      return null;
    }
  };
  const parsed = StreamerCheckHistoryEntrySchema.safeParse({
    checked_at: new Date(Number(wire.checkedAtMs)).toISOString(),
    duration_ms: wire.durationMs,
    outcome: wire.outcome,
    fatal_kind: wire.fatalKind || null,
    filter_reason: wire.filterReason || null,
    error_message: wire.errorMessage || null,
    streams_extracted: wire.streamsExtracted,
    stream_selected: parseJson(wire.streamSelectedJson),
    streams_extracted_detail: parseJson(wire.streamsExtractedJson),
    title: wire.title || null,
    category: wire.category || null,
    viewer_count: wire.viewerCount === 0n ? null : Number(wire.viewerCount),
    source: wire.source,
    unrecordable_reason: wire.unrecordableReason || null,
    unrecordable_until:
      wire.unrecordableUntilMs === 0n
        ? null
        : new Date(Number(wire.unrecordableUntilMs)).toISOString(),
  });
  if (!parsed.success) {
    console.warn(
      '[WS] Discarded malformed StreamerCheckRecorded',
      parsed.error.message,
    );
    return null;
  }
  return parsed.data;
}

export function WebSocketProvider({ children }: { children: ReactNode }) {
  // Auth state
  const { user: routeUser } = useRouteContext({ from: '/_authed' });
  const { data: sessionData } = useQuery({
    ...sessionQueryOptions,
    enabled: typeof window !== 'undefined',
    initialData: routeUser ?? null,
    // An open socket keeps the credentials it was opened with, and the backend
    // closes it once those expire, so renewing the token does not touch the
    // socket. A token is only wanted again when a dropped socket has to be
    // reopened; this poll is what supplies a usable one for that, and a
    // renewal that lands while a reconnect is waiting out its backoff is taken
    // up straight away. It is timed to land inside the renewal window and
    // keeps running in a hidden tab, whose sockets expire all the same.
    refetchInterval: (query) => sessionPollInterval(query.state.data),
    refetchIntervalInBackground: true,
  });
  const accessToken = sessionData?.token?.access_token;

  // Download store actions
  const setSnapshot = useDownloadStore((state) => state.setSnapshot);
  const upsertMeta = useDownloadStore((state) => state.upsertMeta);
  const upsertMetricsBatch = useDownloadStore(
    (state) => state.upsertMetricsBatch,
  );
  const removeDownload = useDownloadStore((state) => state.removeDownload);
  const setQueued = useDownloadStore((state) => state.setQueued);
  const clearQueuedByStreamer = useDownloadStore(
    (state) => state.clearQueuedByStreamer,
  );
  const setConnectionStatus = useDownloadStore(
    (state) => state.setConnectionStatus,
  );
  const connectionStatus = useDownloadStore((state) => state.connectionStatus);
  const clearAll = useDownloadStore((state) => state.clearAll);

  // Upload store actions (separate store so upload progress ticks don't
  // re-render download-store subscribers; see store/uploads.ts).
  const setUploadSnapshot = useUploadStore((state) => state.setSnapshot);
  const upsertUploadStarted = useUploadStore((state) => state.upsertStarted);
  const upsertUploadProgressBatch = useUploadStore(
    (state) => state.upsertProgressBatch,
  );
  const removeUpload = useUploadStore((state) => state.remove);
  const failUpload = useUploadStore((state) => state.fail);
  const setPendingUploads = useUploadStore((state) => state.setPendingCount);
  const clearAllUploads = useUploadStore((state) => state.clearAll);

  // Every open check-history strip of a streamer, whatever its slot count,
  // is patched in place on each WS event.
  const queryClient = useQueryClient();

  // Progress ticks waiting for the next flush, the latest per download or
  // job. Each tick carries every progress field, so a newer one fully
  // replaces an older one and keeping only the latest applies the same state
  // while the pending set stays bounded by the number of active entries.
  const pendingMetricsRef = useRef(new Map<string, DownloadMetrics>());
  const pendingUploadProgressRef = useRef(
    new Map<string, UploadProgressInput>(),
  );
  const pendingJobProgressRef = useRef(new Map<string, UploadProgressInput>());
  const flushTimerRef = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );

  const flushProgress = useCallback(() => {
    if (flushTimerRef.current !== undefined) {
      clearTimeout(flushTimerRef.current);
      flushTimerRef.current = undefined;
    }
    const metrics = [...pendingMetricsRef.current.values()];
    const uploads = [...pendingUploadProgressRef.current.values()];
    const jobs = [...pendingJobProgressRef.current.values()];
    pendingMetricsRef.current.clear();
    pendingUploadProgressRef.current.clear();
    pendingJobProgressRef.current.clear();
    if (metrics.length > 0) upsertMetricsBatch(metrics);
    if (uploads.length > 0) upsertUploadProgressBatch(uploads);
    if (jobs.length > 0) useUploadStore.getState().upsertJobProgressBatch(jobs);
  }, [upsertMetricsBatch, upsertUploadProgressBatch]);

  // A hidden page (a background tab, or the desktop window minimised to the
  // tray, often for hours) shows nothing, so its ticks wait for the page to
  // become visible instead of re-rendering every progress card twice a
  // second. Other events still apply the held ticks first.
  const scheduleProgressFlush = useCallback(() => {
    if (flushTimerRef.current === undefined && !document.hidden) {
      flushTimerRef.current = setTimeout(flushProgress, PROGRESS_FLUSH_MS);
    }
  }, [flushProgress]);

  useEffect(() => {
    const onVisibilityChange = () => {
      if (!document.hidden) flushProgress();
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () =>
      document.removeEventListener('visibilitychange', onVisibilityChange);
  }, [flushProgress]);

  const dropPendingProgress = useCallback(() => {
    if (flushTimerRef.current !== undefined) {
      clearTimeout(flushTimerRef.current);
      flushTimerRef.current = undefined;
    }
    pendingMetricsRef.current.clear();
    pendingUploadProgressRef.current.clear();
    pendingJobProgressRef.current.clear();
  }, []);

  useEffect(() => dropPendingProgress, [dropPendingProgress]);

  // Sessions with a finished segment whose page lists are due a re-read.
  const segmentRefreshTimersRef = useRef(
    new Map<string, ReturnType<typeof setTimeout>>(),
  );

  /**
   * Re-reads a session's segments and outputs after one of its segments
   * finished; the segment is stored before the event is sent. Each re-read
   * lists every segment, so bursts are collapsed into one read per
   * SEGMENT_REFRESH_MS. A hidden tab only marks them stale, and its next
   * focus reads them.
   */
  const scheduleSegmentRefresh = useCallback(
    (sessionId: string) => {
      const timers = segmentRefreshTimersRef.current;
      if (timers.has(sessionId)) return;
      timers.set(
        sessionId,
        setTimeout(() => {
          timers.delete(sessionId);
          const refetchType = document.hidden ? 'none' : 'active';
          for (const queryKey of [
            queryKeys.sessions.segments(sessionId),
            queryKeys.pipeline.outputs.forSession(sessionId),
          ]) {
            void queryClient.invalidateQueries({ queryKey, refetchType });
          }
        }, SEGMENT_REFRESH_MS),
      );
    },
    [queryClient],
  );

  useEffect(() => {
    const timers = segmentRefreshTimersRef.current;
    return () => {
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
    };
  }, []);

  const handleMessage = useCallback(
    (event: MessageEvent) => {
      try {
        const data = new Uint8Array(event.data as ArrayBuffer);
        const message = fromBinary(WsMessageSchema, data);
        // console.debug('[WS] Received message:', message.eventType);

        // Only progress ticks are held back. Any other event first applies
        // the ticks received before it, so the stores still see every event
        // in the order the server sent them.
        if (
          message.eventType !== EventType.DOWNLOAD_METRICS &&
          message.eventType !== EventType.UPLOAD_PROGRESS &&
          message.eventType !== EventType.JOB_PROGRESS
        ) {
          flushProgress();
        }

        switch (message.eventType) {
          case EventType.DOWNLOAD_SPLIT:
            if (
              message.payload.case === 'downloadSplit' &&
              message.payload.value.state
            ) {
              useDownloadStore
                .getState()
                .upsertManualSplit(
                  message.payload.value.downloadId,
                  message.payload.value.state,
                );
            }
            break;
          case EventType.SNAPSHOT:
            if (message.payload.case === 'snapshot') {
              type SnapshotItem = Parameters<typeof setSnapshot>[0][number];

              const downloads: Parameters<typeof setSnapshot>[0] =
                message.payload.value.downloads
                  .map((d): SnapshotItem | null => {
                    const downloadId =
                      d.meta?.downloadId || d.metrics?.downloadId;
                    if (!downloadId) return null;
                    return {
                      meta: d.meta ?? {
                        downloadId,
                        streamerId: '',
                        sessionId: '',
                        engineType: '',
                        startedAtMs: 0n,
                        updatedAtMs: 0n,
                        cdnHost: '',
                        downloadUrl: '',
                      },
                      metrics: d.metrics ?? {
                        downloadId,
                        status: '',
                        bytesDownloaded: 0n,
                        durationSecs: 0,
                        speedBytesPerSec: 0n,
                        segmentsCompleted: 0,
                        mediaDurationSecs: 0,
                        playbackRatio: 0,
                      },
                    };
                  })
                  .filter((d): d is SnapshotItem => d !== null);

              const queued: Parameters<typeof setSnapshot>[1] =
                message.payload.value.queued.map((q) => ({
                  streamerId: q.streamerId,
                  sessionId: q.sessionId,
                  streamerName: q.streamerName,
                  engineType: q.engineType,
                  queuedAtMs: q.queuedAtMs,
                  isHighPriority: q.isHighPriority,
                }));

              setSnapshot(downloads, queued);

              // Uploads and jobs slices: in-flight jobs, so a (re)connecting
              // client recovers indicators for jobs that started before
              // this connection.
              const uploadStarted: UploadStartedInput[] = [];
              const jobStarted: JobStartedInput[] = [];
              const progress: UploadProgressInput[] = [];
              for (const u of message.payload.value.uploads) {
                if (!u.started) continue;
                uploadStarted.push(wireUploadStarted(u.started));
                if (u.progress) progress.push(wireUploadProgress(u.progress));
              }
              for (const j of message.payload.value.jobs) {
                if (!j.started) continue;
                jobStarted.push(wireJobStarted(j.started));
                if (j.progress) progress.push(wireUploadProgress(j.progress));
              }
              setUploadSnapshot(
                uploadStarted,
                progress,
                message.payload.value.pendingUploads,
                jobStarted,
              );
            }
            break;

          case EventType.UPLOAD_STARTED:
            if (message.payload.case === 'uploadStarted') {
              upsertUploadStarted(wireUploadStarted(message.payload.value));
            }
            break;

          case EventType.UPLOAD_PROGRESS:
            if (message.payload.case === 'uploadProgress') {
              const progress = wireUploadProgress(message.payload.value);
              pendingUploadProgressRef.current.set(progress.jobId, progress);
              scheduleProgressFlush();
            }
            break;

          case EventType.UPLOAD_TERMINAL:
            // The backend publishes this only after durable per-file results
            // have been written, so it is the authoritative refetch point.
            if (message.payload.case === 'uploadTerminal') {
              void handleUploadTerminal(queryClient, message.payload.value, {
                removeUpload,
                failUpload,
              });
            }
            break;

          case EventType.UPLOAD_QUEUE:
            if (message.payload.case === 'uploadQueue') {
              setPendingUploads(message.payload.value.pending);
            }
            break;

          case EventType.JOB_STARTED:
            if (message.payload.case === 'jobStarted') {
              useUploadStore
                .getState()
                .upsertJobStarted(wireJobStarted(message.payload.value));
            }
            break;

          case EventType.JOB_PROGRESS:
            if (message.payload.case === 'jobProgress') {
              const progress = wireUploadProgress(message.payload.value);
              pendingJobProgressRef.current.set(progress.jobId, progress);
              scheduleProgressFlush();
            }
            break;

          case EventType.JOB_ENDED:
            if (message.payload.case === 'jobEnded') {
              const { jobId, startedAtMs } = message.payload.value;
              useUploadStore.getState().remove(jobId, startedAtMs);
            }
            break;

          case EventType.DOWNLOAD_QUEUED:
            if (message.payload.case === 'downloadQueued') {
              const v = message.payload.value;
              setQueued({
                streamerId: v.streamerId,
                sessionId: v.sessionId,
                streamerName: v.streamerName,
                engineType: v.engineType,
                queuedAtMs: v.queuedAtMs,
                isHighPriority: v.isHighPriority,
              });
            }
            break;

          case EventType.DOWNLOAD_DEQUEUED:
            // Pipeline aborted before starting a download (cancelled,
            // shutdown, OutOfSchedule/freshness re-check, etc.). Clear the
            // queued badge so the card returns to its underlying
            // streamer state.
            if (message.payload.case === 'downloadDequeued') {
              clearQueuedByStreamer(message.payload.value.streamerId);
            }
            break;

          case EventType.SEGMENT_COMPLETED:
            if (
              message.payload.case === 'segmentCompleted' &&
              message.payload.value.sessionId
            ) {
              scheduleSegmentRefresh(message.payload.value.sessionId);
            }
            break;

          case EventType.DOWNLOAD_META:
            if (message.payload.case === 'downloadMeta') {
              upsertMeta(message.payload.value);
            }
            break;

          case EventType.DOWNLOAD_METRICS:
            if (message.payload.case === 'downloadMetrics') {
              const metrics = message.payload.value;
              pendingMetricsRef.current.set(metrics.downloadId, metrics);
              scheduleProgressFlush();
            }
            break;

          case EventType.DOWNLOAD_COMPLETED:
            if (message.payload.case === 'downloadCompleted') {
              // Terminal event - remove from active list.
              clearQueuedByStreamer(message.payload.value.streamerId);
              removeDownload(message.payload.value.downloadId);
            }
            break;

          case EventType.DOWNLOAD_FAILED:
            if (message.payload.case === 'downloadFailed') {
              // Terminal event - remove from active list.
              clearQueuedByStreamer(message.payload.value.streamerId);
              removeDownload(message.payload.value.downloadId);
            }
            break;

          case EventType.DOWNLOAD_CANCELLED:
            if (message.payload.case === 'downloadCancelled') {
              // Terminal event - remove from active list.
              clearQueuedByStreamer(message.payload.value.streamerId);
              removeDownload(message.payload.value.downloadId);
            }
            break;

          case EventType.DOWNLOAD_REJECTED:
            // Pipeline aborted before acquiring a slot (CB open or
            // output-root blocked). Clear any "queued" badge that may
            // still be present so the streamer card doesn't wedge.
            if (message.payload.case === 'downloadRejected') {
              clearQueuedByStreamer(message.payload.value.streamerId);
            }
            break;
          case EventType.ERROR:
            // Not currently surfaced in the UI; decoding still works.
            break;

          case EventType.STREAMER_CREDENTIAL_BLOCK:
            if (message.payload.case === 'streamerCredentialBlock') {
              applyCredentialBlock(queryClient, message.payload.value);
            }
            break;

          case EventType.STREAMER_DANMU_LINK:
            if (message.payload.case === 'streamerDanmuLink') {
              applyDanmuLink(queryClient, message.payload.value);
            }
            break;

          case EventType.CREDENTIAL_ATTENTION_CHANGED:
            void invalidateCredentialAttention(queryClient);
            break;

          case EventType.BIGO_NOTIFICATIONS_CHANGED:
            void invalidateBigoNotificationStatus(queryClient);
            break;

          case EventType.STREAMER_CHECK_RECORDED:
            if (message.payload.case === 'streamerCheckRecorded') {
              const wire = message.payload.value;
              const entry = checkHistoryEntryFromWire(wire);
              if (entry) {
                appendCheckHistoryEntry(queryClient, wire.streamerId, entry);
                applyUnrecordableFromCheck(queryClient, wire.streamerId, entry);
              }
            }
            break;
        }
      } catch (error) {
        console.error('Failed to decode WebSocket message:', error);
      }
    },
    [
      setSnapshot,
      upsertMeta,
      removeDownload,
      setQueued,
      clearQueuedByStreamer,
      setUploadSnapshot,
      upsertUploadStarted,
      removeUpload,
      failUpload,
      setPendingUploads,
      queryClient,
      flushProgress,
      scheduleProgressFlush,
      scheduleSegmentRefresh,
    ],
  );

  // Whether this session's socket has opened before, so a reconnect can be
  // told apart from the first connect.
  const hasConnectedRef = useRef(false);

  /**
   * Ends the session's live view: signed out, or the provider unmounting. This
   * is the only path that empties the stores. A reconnect must not come through
   * here — the server replays a full snapshot on every connect, so emptying
   * them first would blank the cards for the length of the handshake for no
   * reason.
   */
  const handleDisconnect = useCallback(() => {
    hasConnectedRef.current = false;
    dropPendingProgress();
    clearAll();
    // Uploads live in their own store and have to be emptied separately.
    clearAllUploads();
  }, [clearAll, clearAllUploads, dropPendingProgress]);

  useAuthedWebSocket({
    accessToken,
    onMessage: handleMessage,
    // A fresh socket starts unfiltered and opens with a full snapshot, so
    // nothing has to be sent to receive every streamer's events.
    onOpen: () => {
      // Attention and Bigo notification changes while disconnected were
      // never announced.
      void invalidateCredentialAttention(queryClient);
      void invalidateBigoNotificationStatus(queryClient);
      if (hasConnectedRef.current) {
        // Checks recorded and streamer state changes while the socket was
        // down were never announced either.
        void queryClient.invalidateQueries({
          queryKey: queryKeys.streamers.all,
        });
      }
      hasConnectedRef.current = true;
    },
    onStatusChange: setConnectionStatus,
    onDisconnect: handleDisconnect,
    // A drop at token expiry would otherwise retry with the expired token
    // until the next scheduled check. A check inside the renewal window
    // renews the token; a session that is still fresh is not re-fetched.
    onUnexpectedClose: () => {
      void queryClient.fetchQuery(sessionQueryOptions).catch(() => {});
    },
  });

  const isConnected = connectionStatus === 'connected';
  const contextValue = useMemo(() => ({ isConnected }), [isConnected]);

  return (
    <WebSocketContext.Provider value={contextValue}>
      {children}
    </WebSocketContext.Provider>
  );
}

/** Wire → store shape for UPLOAD_STARTED (proto3 empty string = absent is
 *  preserved as-is; the store keys/filters on it directly). */
function wireUploadStarted(wire: WireUploadStarted): UploadStartedInput {
  return {
    jobId: wire.jobId,
    streamerId: wire.streamerId,
    streamerName: wire.streamerName,
    streamerAvatar: wire.streamerAvatar,
    sessionId: wire.sessionId,
    uploader: wire.uploader,
    filesTotal: wire.filesTotal,
    startedAtMs: wire.startedAtMs,
  };
}

function wireJobStarted(wire: WireJobStarted): JobStartedInput {
  return {
    jobId: wire.jobId,
    streamerId: wire.streamerId,
    streamerName: wire.streamerName,
    streamerAvatar: wire.streamerAvatar,
    jobType: wire.jobType,
    startedAtMs: wire.startedAtMs,
  };
}

/** Wire → store shape for UPLOAD_PROGRESS and JOB_PROGRESS. Numeric fields
 *  are proto3 `optional`, so absence survives the trip and the UI can
 *  distinguish "unknown" from zero. */
function wireUploadProgress(wire: WireUploadProgress): UploadProgressInput {
  return {
    jobId: wire.jobId,
    streamerId: wire.streamerId,
    percent: wire.percent,
    bytesDone: wire.bytesDone,
    bytesTotal: wire.bytesTotal,
    speedBytesPerSec: wire.speedBytesPerSec,
    etaSecs: wire.etaSecs,
    progressFilesDone: wire.filesDone,
    progressFilesTotal: wire.filesTotal,
    outTimeMs: wire.outTimeMs,
    durationMs: wire.durationMs,
    speedX: wire.speedX,
    phase: wireJobPhase(wire.phase),
    currentFile: wire.currentFile,
    attempt: wire.attempt,
    maxAttempts: wire.maxAttempts,
  };
}

/** A phase this client does not know reads as plain work. */
function wireJobPhase(phase: WireJobPhase | undefined): JobPhase | undefined {
  switch (phase) {
    case WireJobPhase.FINALIZING:
      return 'finalizing';
    case WireJobPhase.RETRYING:
      return 'retrying';
    case WireJobPhase.PREPARING:
      return 'preparing';
    default:
      return undefined;
  }
}

/** Cap kept in sync with the backend's `KEEP_PER_STREAMER` repository
 *  constant. Cache entries longer than this are useless to the strip and
 *  just bloat memory; we trim the head on every WS-driven append. */
const CHECK_HISTORY_CACHE_CAP = 200;

/** Append a freshly-broadcast row to every cached `check-history` query for
 *  this streamer. Multiple slot counts (e.g. a tab with the strip and a
 *  popout with a longer view) end up as separate cache entries; mutating
 *  every match means all open views stay live without each component
 *  having to manage its own subscription. */
function appendCheckHistoryEntry(
  queryClient: QueryClient,
  streamerId: string,
  entry: StreamerCheckHistoryEntry,
) {
  type CacheShape = { items: StreamerCheckHistoryEntry[] };
  queryClient.setQueriesData<CacheShape>(
    { queryKey: queryKeys.streamers.checkHistories(streamerId) },
    (prev) => {
      // No cache yet (the strip hasn't mounted) — let the initial fetch
      // populate it; the same row will be in the REST response anyway.
      if (!prev) return prev;
      // De-dupe: a refetch may race with a WS event and land the same row
      // twice. Key on (checked_at, outcome) — the writer guarantees one
      // row per poll, so the timestamp is unique.
      const dupeKey = `${entry.checked_at}|${entry.outcome}`;
      const seen = prev.items.some(
        (i) => `${i.checked_at}|${i.outcome}` === dupeKey,
      );
      if (seen) return prev;
      const next = [...prev.items, entry];
      // Server returns oldest-first; trim the oldest if we're over cap.
      if (next.length > CHECK_HISTORY_CACHE_CAP) {
        next.splice(0, next.length - CHECK_HISTORY_CACHE_CAP);
      }
      return { items: next };
    },
  );
}
