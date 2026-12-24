import { memo } from 'react';
import type { Streamer } from '../../api/schemas/streamer';
import { DecoratedCard } from '../shared/decorated-card';
import { cn } from '../../lib/utils';
import { ProgressIndicator } from './progress-indicator';
import { StatusBadge } from './card/stream-status-badge';
import { useStreamerLiveState } from './card/use-live-state';
import { MonitoringMethodBadge } from './card/monitoring-method-badge';
import { DanmuOutageBadge } from './card/danmu-outage-badge';
import { StreamActionsMenu } from './card/stream-actions-menu';
import { LosslessCutBadge } from './card/lossless-cut-action';
import { StreamAvatarInfo } from './card/stream-avatar-info';
import { StreamerFixButton } from './card/streamer-problem';
import { useUploadStore } from '@/store/uploads';
import { Check } from 'lucide-react';
import { UploadIndicator } from './card/upload-indicator';

interface StreamerCardProps {
  streamer: Streamer;
  /** Title of the stream being recorded. */
  title?: string;
  onDelete: (id: string) => void;
  onToggle: (id: string, enabled: boolean) => void;
  selectionMode?: boolean;
  isSelected?: boolean;
  onSelectionChange?: (id: string, selected: boolean) => void;
}

export const StreamerCard = memo(
  ({
    streamer,
    title,
    onDelete,
    onToggle,
    selectionMode = false,
    isSelected = false,
    onSelectionChange,
  }: StreamerCardProps) => {
    const { activeDownloadId, isRecording, monitoring, status, problem } =
      useStreamerLiveState(streamer);

    // Live upload jobs for this streamer, pushed over the WS into the
    // uploads store (separate from the downloads store; see store/uploads.ts).
    const hasActiveUploads = useUploadStore(
      (state) => state.getActiveUploadsByStreamer(streamer.id).length > 0,
    );

    const toggleSelection = () => {
      if (selectionMode) {
        onSelectionChange?.(streamer.id, !isSelected);
      }
    };

    return (
      <DecoratedCard
        className={cn(
          'gap-3.5 p-5',
          problem && 'border-amber-500/45',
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

        <div
          className={cn(
            'flex min-w-0 items-center justify-between gap-2',
            selectionMode && 'pr-7',
          )}
        >
          <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
            <StatusBadge status={status} streamTitle={title} />
            <MonitoringMethodBadge streamer={streamer} />
            {/* A room often closes its chat when the stream ends, which is no
                outage of a recording. */}
            {isRecording && streamer.danmu_down_since && (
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
          // The status badge already explains a paused, recovering, stopped or
          // missing streamer's failures.
          showErrorCount={
            !monitoring.isTemporarilyPaused &&
            !monitoring.isRecovering &&
            !monitoring.stopState &&
            streamer.state !== 'NOT_FOUND'
          }
        />

        {problem && (
          <>
            <p className="text-sm text-pretty">{problem.reason}</p>
            {problem.fix && !selectionMode && (
              <div className="mt-auto">
                <StreamerFixButton streamerId={streamer.id} fix={problem.fix} />
              </div>
            )}
          </>
        )}

        {activeDownloadId !== undefined && (
          <div className="mt-auto min-w-0 border-t border-border/40 pt-3">
            <ProgressIndicator downloadId={activeDownloadId} />
          </div>
        )}
      </DecoratedCard>
    );
  },
);

StreamerCard.displayName = 'StreamerCard';
