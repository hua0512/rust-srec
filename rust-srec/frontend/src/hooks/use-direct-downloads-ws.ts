import { useCallback, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import {
  useAuthedWebSocket,
  type WebSocketStatus,
} from '@/hooks/use-authed-websocket';
import { useProgressFlush } from '@/hooks/use-progress-flush';
import {
  DirectDownloadWsMessageSchema,
  type DirectDownload,
} from '@/api/schemas/direct-downloads';
import { invalidateDirectDownloadQueries } from '@/api/direct-downloads';

export interface DirectDownloadLiveMetrics {
  bytes_downloaded: number;
  duration_secs: number;
  media_duration_secs: number;
  speed_bytes_per_sec: number;
  segments_completed: number;
}

type LiveMetrics = Readonly<Record<string, DirectDownloadLiveMetrics>>;

const NO_METRICS: LiveMetrics = {};

export interface UseDirectDownloadsWsResult {
  status: WebSocketStatus;
  /** Figures of the active downloads; empty while the socket is down. */
  liveMetrics: LiveMetrics;
  activeSpeedBytesPerSec: number;
}

function toMetrics(item: DirectDownload): DirectDownloadLiveMetrics {
  return {
    bytes_downloaded: item.bytes_downloaded,
    duration_secs: item.duration_secs,
    media_duration_secs: item.media_duration_secs,
    speed_bytes_per_sec: item.speed_bytes_per_sec,
    segments_completed: item.segments_completed,
  };
}

/**
 * Streams real-time direct download progress and lifecycle events over
 * `/api/direct-downloads/ws`, keeping high-frequency progress metrics in local
 * state while invalidating React Query caches on status/lifecycle transitions.
 */
export function useDirectDownloadsWs(
  accessToken: string | undefined,
): UseDirectDownloadsWsResult {
  const queryClient = useQueryClient();
  const [liveMetrics, setLiveMetrics] = useState(NO_METRICS);

  // Progress ticks waiting for the next flush, the latest per download. Each
  // carries every figure, so a newer one replaces an older one.
  const pendingRef = useRef(new Map<string, DirectDownloadLiveMetrics>());
  const { schedule, flush, cancel } = useProgressFlush(() => {
    if (pendingRef.current.size === 0) return;
    const ticks = Object.fromEntries(pendingRef.current);
    pendingRef.current.clear();
    setLiveMetrics((prev) => ({ ...prev, ...ticks }));
  });

  const onMessage = useCallback(
    (event: MessageEvent) => {
      if (typeof event.data !== 'string') return;
      let parsedJson: unknown;
      try {
        parsedJson = JSON.parse(event.data);
      } catch {
        return;
      }

      const parsed = DirectDownloadWsMessageSchema.safeParse(parsedJson);
      if (!parsed.success) return;

      const msg = parsed.data;
      // Any other event first applies the ticks received before it, so events
      // take effect in the order the server sent them.
      if (msg.type !== 'progress') flush();
      switch (msg.type) {
        case 'snapshot': {
          setLiveMetrics(
            Object.fromEntries(
              msg.active.map((item) => [item.id, toMetrics(item)]),
            ),
          );
          // Reconcile transitions that occurred before the socket connected or while disconnected.
          void invalidateDirectDownloadQueries(queryClient);
          break;
        }
        case 'created': {
          setLiveMetrics((prev) => ({
            ...prev,
            [msg.item.id]: toMetrics(msg.item),
          }));
          void invalidateDirectDownloadQueries(queryClient);
          break;
        }
        case 'updated': {
          const isActive =
            msg.item.status === 'PENDING' || msg.item.status === 'DOWNLOADING';
          setLiveMetrics((prev) => {
            if (!isActive) {
              if (!(msg.item.id in prev)) return prev;
              const { [msg.item.id]: _, ...rest } = prev;
              return rest;
            }
            return {
              ...prev,
              [msg.item.id]: toMetrics(msg.item),
            };
          });
          void invalidateDirectDownloadQueries(queryClient);
          break;
        }
        case 'progress': {
          pendingRef.current.set(msg.id, {
            bytes_downloaded: msg.bytes_downloaded,
            duration_secs: msg.duration_secs,
            media_duration_secs: msg.media_duration_secs,
            speed_bytes_per_sec: msg.speed_bytes_per_sec,
            segments_completed: msg.segments_completed,
          });
          schedule();
          break;
        }
        case 'deleted': {
          setLiveMetrics((prev) => {
            if (!(msg.id in prev)) return prev;
            const { [msg.id]: _, ...rest } = prev;
            return rest;
          });
          void invalidateDirectDownloadQueries(queryClient);
          break;
        }
      }
    },
    [queryClient, flush, schedule],
  );

  // Without the socket the page polls, and figures kept from before the drop
  // would hide the polled ones. A new connection opens with a full snapshot.
  const dropMetrics = useCallback(() => {
    cancel();
    pendingRef.current.clear();
    setLiveMetrics(NO_METRICS);
  }, [cancel]);

  const { status } = useAuthedWebSocket({
    accessToken,
    path: '/direct-downloads/ws',
    debugLabel: 'DirectDownloadsWS',
    onMessage,
    onDisconnect: dropMetrics,
    onUnexpectedClose: () => {
      dropMetrics();
      void invalidateDirectDownloadQueries(queryClient);
    },
  });

  const activeSpeedBytesPerSec = useMemo(
    () =>
      Object.values(liveMetrics).reduce(
        (sum, item) => sum + item.speed_bytes_per_sec,
        0,
      ),
    [liveMetrics],
  );

  return { status, liveMetrics, activeSpeedBytesPerSec };
}
