import { useCallback, useMemo, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import {
  useAuthedWebSocket,
  type WebSocketStatus,
} from '@/hooks/use-authed-websocket';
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

export interface UseDirectDownloadsWsResult {
  status: WebSocketStatus;
  liveMetrics: Readonly<Record<string, DirectDownloadLiveMetrics>>;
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
  const [liveMetrics, setLiveMetrics] = useState<
    Record<string, DirectDownloadLiveMetrics>
  >({});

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
      switch (msg.type) {
        case 'snapshot': {
          const next: Record<string, DirectDownloadLiveMetrics> = {};
          for (const item of msg.active) {
            next[item.id] = toMetrics(item);
          }
          setLiveMetrics(next);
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
          setLiveMetrics((prev) => ({
            ...prev,
            [msg.id]: {
              bytes_downloaded: msg.bytes_downloaded,
              duration_secs: msg.duration_secs,
              media_duration_secs: msg.media_duration_secs,
              speed_bytes_per_sec: msg.speed_bytes_per_sec,
              segments_completed: msg.segments_completed,
            },
          }));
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
    [queryClient],
  );

  const onDisconnect = useCallback(() => {
    setLiveMetrics({});
  }, []);

  const { status } = useAuthedWebSocket({
    accessToken,
    path: '/direct-downloads/ws',
    debugLabel: 'DirectDownloadsWS',
    onMessage,
    onDisconnect,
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
