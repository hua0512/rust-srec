import { memo, useEffect, useReducer } from 'react';
import { StreamerSchema } from '../../api/schemas';
import { z } from 'zod';
import { DecoratedCard } from '../shared/decorated-card';
import { cn } from '../../lib/utils';
import { useShallow } from 'zustand/react/shallow';
import { ProgressIndicator } from './progress-indicator';
import { StatusBadge } from './card/stream-status-badge';
import { useStreamerStatus } from './card/use-streamer-status';
import { MonitoringMethodBadge } from './card/monitoring-method-badge';
import { DanmuOutageBadge } from './card/danmu-outage-badge';
import { StreamActionsMenu } from './card/stream-actions-menu';
import { LosslessCutBadge } from './card/lossless-cut-action';
import { StreamAvatarInfo } from './card/stream-avatar-info';
import { useDownloadStore } from '@/store/downloads';
import { useUploadStore } from '@/store/uploads';
import { Check } from 'lucide-react';
import { UploadIndicator } from './card/upload-indicator';
import {
  hasStrongRecoverySignal,
  monitoringState,
} from './card/recovery-state';
import { useHydrated } from '@/hooks/use-hydrated';

interface StreamerCardProps {
  streamer: z.infer<typeof StreamerSchema>;
  onDelete: (id: string) => void;
  onToggle: (id: string, enabled: boolean) => void;
  selectionMode?: boolean;
  isSelected?: boolean;
  onSelectionChange?: (id: string, selected: boolean) => void;
}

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

export const StreamerCard = memo(
  ({
    streamer,
    onDelete,
    onToggle,
    selectionMode = false,
    isSelected = false,
    onSelectionChange,
  }: StreamerCardProps) => {
    // The card reads only what changes its layout: which download is shown
    // and whether it has made enough progress to count as recovered. The
    // figures that change on every progress tick are read by
    // ProgressIndicator, so a tick re-renders that alone.
    const activeDownloadId = useDownloadStore(
      (state) => state.getFirstDownloadByStreamer(streamer.id)?.downloadId,
    );
    const hasRecoverySignal = useDownloadStore((state) =>
      hasStrongRecoverySignal(state.getFirstDownloadByStreamer(streamer.id)),
    );

    // Surface "queued waiting for slot" state when the streamer is
    // live but no active download has started yet. Cleared by the
    // store on DownloadStarted/terminal events.
    const queuedEntry = useDownloadStore(
      useShallow((state) => state.getQueuedForStreamer(streamer.id)),
    );

    // Live upload jobs for this streamer, pushed over the WS into the
    // uploads store (separate from the downloads store; see store/uploads.ts).
    const hasActiveUploads = useUploadStore(
      (state) => state.getActiveUploadsByStreamer(streamer.id).length > 0,
    );

    const hydrated = useHydrated();
    const monitoring = monitoringState(
      streamer,
      hasRecoverySignal,
      hydrated ? new Date() : null,
    );
    useRenderAfter(monitoring.disabledUntil);

    const status = useStreamerStatus(
      streamer,
      monitoring,
      activeDownloadId !== undefined,
      queuedEntry,
    );

    const toggleSelection = () => {
      if (selectionMode) {
        onSelectionChange?.(streamer.id, !isSelected);
      }
    };

    return (
      <DecoratedCard
        className={cn(
          'p-5 gap-3.5 justify-between',
          selectionMode &&
            'cursor-pointer select-none [&_a]:pointer-events-none',
          isSelected && 'border-primary/50 outline-2 outline-primary',
          !streamer.enabled &&
            'opacity-60 grayscale-[0.8] hover:grayscale-0 hover:opacity-100',
        )}
        role={selectionMode ? 'checkbox' : undefined}
        aria-checked={selectionMode ? isSelected : undefined}
        tabIndex={selectionMode ? 0 : undefined}
        onClick={toggleSelection}
        onKeyDown={(event) => {
          if (selectionMode && (event.key === 'Enter' || event.key === ' ')) {
            event.preventDefault();
            toggleSelection();
          }
        }}
      >
        {selectionMode && (
          <div
            className={cn(
              'absolute right-3 top-3 z-20 flex h-6 w-6 items-center justify-center rounded-full border-2 shadow-sm transition-colors',
              isSelected
                ? 'border-primary bg-primary text-primary-foreground'
                : 'border-border bg-background/90 text-transparent',
            )}
          >
            <Check className="h-3.5 w-3.5" />
          </div>
        )}
        <div className="min-w-0 space-y-3">
          <div
            className={cn(
              'flex items-center justify-between gap-2 min-w-0',
              selectionMode && 'pr-7',
            )}
          >
            <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
              <StatusBadge status={status} />
              <MonitoringMethodBadge streamer={streamer} />
              {/* A room often closes its chat when the stream ends, which is no
                  outage of a recording. */}
              {activeDownloadId !== undefined && streamer.danmu_down_since && (
                <DanmuOutageBadge downSince={streamer.danmu_down_since} />
              )}
              {activeDownloadId !== undefined && (
                <LosslessCutBadge downloadId={activeDownloadId} />
              )}
              {hasActiveUploads && <UploadIndicator streamerId={streamer.id} />}
            </div>

            {!selectionMode && (
              <StreamActionsMenu
                downloadId={activeDownloadId}
                streamer={streamer}
                onDelete={onDelete}
                onToggle={onToggle}
              />
            )}
          </div>

          <StreamAvatarInfo
            streamer={streamer}
            // The status badge already explains a paused, recovering,
            // stopped or missing streamer's failures.
            showErrorCount={
              !monitoring.isTemporarilyPaused &&
              !monitoring.isRecovering &&
              !monitoring.stopState &&
              streamer.state !== 'NOT_FOUND'
            }
          />
        </div>

        {/* Download progress indicator */}
        {activeDownloadId !== undefined && (
          <div className="border-t border-border/40 pt-3 min-w-0">
            <ProgressIndicator downloadId={activeDownloadId} />
          </div>
        )}
      </DecoratedCard>
    );
  },
);

StreamerCard.displayName = 'StreamerCard';
