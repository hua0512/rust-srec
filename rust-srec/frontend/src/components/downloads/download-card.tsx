import { memo, useState } from 'react';
import { Link } from '@tanstack/react-router';
import {
  AlertCircle,
  Check,
  CheckCircle2,
  Clock,
  Copy,
  Download,
  ExternalLink,
  FileVideo,
  FolderOpen,
  HardDrive,
  KeyRound,
  Layers,
  Loader2,
  Play,
  Radio,
  RotateCcw,
  Square,
  Trash2,
  Video,
  Workflow,
  XCircle,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  CardContent,
  CardFooter,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import {
  CardIconTile,
  CardMenuButton,
  DecoratedCard,
} from '@/components/shared/decorated-card';
import { useCopyToClipboard } from '@/hooks/use-copy-to-clipboard';
import { formatBytes, formatDuration, formatSpeed } from '@/lib/format';
import { formatDate } from '@/lib/datetime';
import { isExternallyPlayable, isPlayable } from '@/lib/media';
import { isLocalDesktopBackend } from '@/desktop/desktop-auth';
import { cn } from '@/lib/utils';
import type {
  DirectDownload,
  DirectDownloadFile,
} from '@/api/schemas/direct-downloads';
import type { DirectDownloadLiveMetrics } from '@/hooks/use-direct-downloads-ws';

export interface DownloadCardProps {
  download: DirectDownload;
  liveMetrics?: DirectDownloadLiveMetrics;
  isCancelling?: boolean;
  onCancel: (download: DirectDownload) => void;
  onRetry: (download: DirectDownload) => void;
  onDelete: (download: DirectDownload) => void;
  onPlayFile: (download: DirectDownload, file: DirectDownloadFile) => void;
  onSaveFile: (download: DirectDownload, file: DirectDownloadFile) => void;
  onOpenExternalFile?: (
    download: DirectDownload,
    file: DirectDownloadFile,
  ) => void;
}

export const DownloadCard = memo(function DownloadCard({
  download,
  liveMetrics,
  isCancelling = false,
  onCancel,
  onRetry,
  onDelete,
  onPlayFile,
  onSaveFile,
  onOpenExternalFile,
}: DownloadCardProps) {
  const { i18n } = useLingui();
  const { copy, copied } = useCopyToClipboard();
  const [selectedFileIdx, setSelectedFileIdx] = useState(0);

  const isActive =
    download.status === 'PENDING' || download.status === 'DOWNLOADING';
  const canRetry =
    download.status === 'FAILED' || download.status === 'CANCELLED';
  const bytesDownloaded =
    liveMetrics?.bytes_downloaded ?? download.bytes_downloaded;
  const durationSecs = liveMetrics?.duration_secs ?? download.duration_secs;
  const speedBytesPerSec =
    liveMetrics?.speed_bytes_per_sec ?? download.speed_bytes_per_sec;
  const segmentsCompleted =
    liveMetrics?.segments_completed ?? download.segments_completed;

  const files = download.files;
  const activeFile =
    files[selectedFileIdx] ?? (files.length > 0 ? files[0] : undefined);
  const canPlayInline =
    activeFile !== undefined &&
    isPlayable({ format: 'VIDEO', file_path: activeFile.path });
  const canPlayExternal =
    activeFile !== undefined &&
    isLocalDesktopBackend() &&
    Boolean(onOpenExternalFile) &&
    isExternallyPlayable({ format: 'VIDEO', file_path: activeFile.path });

  const displayFormat = (
    download.detected_format ?? download.requested_format
  ).toUpperCase();

  const statusMeta = (() => {
    switch (download.status) {
      case 'PENDING':
        return {
          label: i18n._(msg`Pending`),
          badgeClass:
            'bg-amber-500/15 text-amber-600 dark:text-amber-400 border-amber-500/25',
          tileClass: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
          icon: Clock,
        };
      case 'DOWNLOADING':
        return {
          label: i18n._(msg`Downloading`),
          badgeClass:
            'bg-blue-500/15 text-blue-600 dark:text-blue-400 border-blue-500/25',
          tileClass: 'bg-blue-500/10 text-blue-600 dark:text-blue-400',
          icon: Loader2,
        };
      case 'COMPLETED':
        return {
          label: i18n._(msg`Completed`),
          badgeClass:
            'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400 border-emerald-500/25',
          tileClass: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
          icon: CheckCircle2,
        };
      case 'FAILED':
        return {
          label: i18n._(msg`Failed`),
          badgeClass:
            'bg-destructive/15 text-destructive border-destructive/25',
          tileClass: 'bg-destructive/10 text-destructive',
          icon: XCircle,
        };
      case 'CANCELLED':
        return {
          label: i18n._(msg`Cancelled`),
          badgeClass: 'bg-muted text-muted-foreground border-border',
          tileClass: 'bg-muted text-muted-foreground',
          icon: Square,
        };
    }
  })();

  const StatusIcon = statusMeta.icon;

  return (
    <DecoratedCard className="gap-3 py-4">
      <CardHeader className="relative z-10 flex flex-row items-start justify-between gap-3 px-4 py-0">
        <div className="flex min-w-0 flex-1 items-start gap-3">
          <CardIconTile
            icon={FileVideo}
            className={statusMeta.tileClass}
            iconClassName="h-5 w-5"
          />
          <div className="min-w-0 flex-1 space-y-1">
            <CardTitle className="truncate text-sm font-semibold leading-snug">
              {download.name}
            </CardTitle>
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge
                variant="outline"
                className={cn(
                  'h-5 gap-1 px-1.5 text-[10px] font-medium',
                  statusMeta.badgeClass,
                )}
              >
                <StatusIcon
                  className={cn(
                    'h-3 w-3',
                    download.status === 'DOWNLOADING' && 'animate-spin',
                  )}
                />
                {statusMeta.label}
              </Badge>
              <Badge
                variant="secondary"
                className="h-5 px-1.5 text-[10px] font-mono uppercase"
              >
                {displayFormat}
              </Badge>
              {download.is_live === true && (
                <Badge
                  variant="outline"
                  className="h-5 gap-1 px-1.5 text-[10px] border-rose-500/30 text-rose-600 dark:text-rose-400 bg-rose-500/10"
                >
                  <Radio className="h-2.5 w-2.5" />
                  <Trans>Live</Trans>
                </Badge>
              )}
              {download.is_live === false && (
                <Badge
                  variant="outline"
                  className="h-5 gap-1 px-1.5 text-[10px] text-muted-foreground"
                >
                  <Video className="h-2.5 w-2.5" />
                  <Trans>VOD</Trans>
                </Badge>
              )}
              {download.has_custom_headers && (
                <Tooltip delayDuration={200}>
                  <TooltipTrigger asChild>
                    <Badge
                      variant="outline"
                      className="h-5 gap-1 px-1.5 text-[10px] text-muted-foreground"
                    >
                      <KeyRound className="h-2.5 w-2.5" />
                      {download.header_names.length}
                    </Badge>
                  </TooltipTrigger>
                  <TooltipContent>
                    <p className="text-xs">
                      <Trans>
                        Custom headers: {download.header_names.join(', ')}
                      </Trans>
                    </p>
                  </TooltipContent>
                </Tooltip>
              )}
            </div>
          </div>
        </div>

        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <CardMenuButton />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem
              onClick={() =>
                void copy(download.url, i18n._(msg`URL copied to clipboard`))
              }
            >
              {copied ? (
                <Check className="mr-2 h-4 w-4 text-emerald-500" />
              ) : (
                <Copy className="mr-2 h-4 w-4" />
              )}
              <Trans>Copy URL</Trans>
            </DropdownMenuItem>
            {activeFile && (
              <DropdownMenuItem
                onClick={() =>
                  void copy(
                    activeFile.path,
                    i18n._(msg`File path copied to clipboard`),
                  )
                }
              >
                <FolderOpen className="mr-2 h-4 w-4" />
                <Trans>Copy File Path</Trans>
              </DropdownMenuItem>
            )}
            {download.pipeline_dag_id && (
              <DropdownMenuItem asChild>
                <Link
                  to="/pipeline/executions/$pipelineId"
                  params={{ pipelineId: download.pipeline_dag_id }}
                >
                  <Workflow className="mr-2 h-4 w-4" />
                  <Trans>View Workflow Jobs</Trans>
                </Link>
              </DropdownMenuItem>
            )}
            {canRetry && (
              <DropdownMenuItem onClick={() => onRetry(download)}>
                <RotateCcw className="mr-2 h-4 w-4" />
                <Trans>Retry</Trans>
              </DropdownMenuItem>
            )}
            {!isActive && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  className="text-destructive focus:text-destructive"
                  onClick={() => onDelete(download)}
                >
                  <Trash2 className="mr-2 h-4 w-4" />
                  <Trans>Delete</Trans>
                </DropdownMenuItem>
              </>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
      </CardHeader>

      <CardContent className="relative z-10 flex-1 space-y-2.5 px-4 py-0 text-xs">
        <p
          className="truncate font-mono text-[11px] text-muted-foreground"
          title={download.url}
        >
          {download.url}
        </p>

        {/* Live & cumulative metrics */}
        <div className="grid grid-cols-2 gap-x-3 gap-y-1.5 rounded-lg bg-muted/35 p-2.5 text-[11px]">
          <div className="flex items-center gap-1.5 text-muted-foreground">
            <HardDrive className="h-3.5 w-3.5 shrink-0" />
            <span className="font-medium text-foreground">
              {formatBytes(bytesDownloaded)}
            </span>
          </div>
          <div className="flex items-center gap-1.5 text-muted-foreground">
            <Clock className="h-3.5 w-3.5 shrink-0" />
            <span className="font-medium text-foreground">
              {formatDuration(durationSecs)}
            </span>
          </div>
          {download.status === 'DOWNLOADING' && (
            <div className="flex items-center gap-1.5 text-blue-600 dark:text-blue-400">
              <Download className="h-3.5 w-3.5 shrink-0" />
              <span className="font-medium">
                {formatSpeed(speedBytesPerSec)}
              </span>
            </div>
          )}
          {segmentsCompleted > 0 && (
            <div className="flex items-center gap-1.5 text-muted-foreground">
              <Layers className="h-3.5 w-3.5 shrink-0" />
              <span>
                <Trans>{segmentsCompleted} file(s)</Trans>
              </span>
            </div>
          )}
        </div>

        {/* Multi-file selector when segmented */}
        {files.length > 1 && (
          <div className="flex flex-wrap gap-1">
            {files.map((file, idx) => (
              <Button
                key={file.index}
                type="button"
                variant={idx === selectedFileIdx ? 'secondary' : 'ghost'}
                size="sm"
                className="h-6 px-2 text-[11px] font-mono max-w-full truncate"
                onClick={() => setSelectedFileIdx(idx)}
                title={file.filename}
              >
                #{idx + 1}
              </Button>
            ))}
          </div>
        )}

        {activeFile && (
          <p
            className="truncate text-[11px] text-muted-foreground"
            title={activeFile.path}
          >
            {activeFile.filename}
          </p>
        )}

        {download.error_message && (
          <div className="flex items-start gap-1.5 rounded-md border border-destructive/25 bg-destructive/5 p-2 text-[11px] text-destructive">
            <AlertCircle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
            <span className="line-clamp-3 break-words">
              {download.error_message}
            </span>
          </div>
        )}
      </CardContent>

      <CardFooter className="relative z-10 flex items-center justify-between gap-2 border-t border-border/40 px-4 pt-3 pb-0">
        <span className="text-[11px] text-muted-foreground">
          {formatDate(download.created_at, i18n.locale, {
            month: 'short',
            day: '2-digit',
            hour: '2-digit',
            minute: '2-digit',
          })}
        </span>

        <div className="flex items-center gap-1.5">
          {isActive && (
            <Button
              type="button"
              size="sm"
              variant="destructive"
              className="h-7 gap-1 px-2.5 text-xs"
              disabled={isCancelling}
              onClick={() => onCancel(download)}
            >
              {isCancelling ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <Square className="h-3 w-3" />
              )}
              <Trans>Stop</Trans>
            </Button>
          )}

          {canRetry && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              className="h-7 gap-1 px-2.5 text-xs"
              onClick={() => onRetry(download)}
            >
              <RotateCcw className="h-3 w-3" />
              <Trans>Retry</Trans>
            </Button>
          )}

          {activeFile && canPlayInline && (
            <Button
              type="button"
              size="sm"
              variant="secondary"
              className="h-7 gap-1 px-2.5 text-xs"
              onClick={() => onPlayFile(download, activeFile)}
            >
              <Play className="h-3 w-3" />
              <Trans>Play</Trans>
            </Button>
          )}

          {activeFile && canPlayExternal && onOpenExternalFile && (
            <Button
              type="button"
              size="icon"
              variant="ghost"
              className="h-7 w-7"
              onClick={() => onOpenExternalFile(download, activeFile)}
              title={i18n._(msg`Open in external player`)}
              aria-label={i18n._(msg`Open in external player`)}
            >
              <ExternalLink className="h-3.5 w-3.5" />
            </Button>
          )}

          {activeFile && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              className="h-7 gap-1 px-2.5 text-xs"
              onClick={() => onSaveFile(download, activeFile)}
            >
              {isLocalDesktopBackend() ? (
                <>
                  <FolderOpen className="h-3 w-3" />
                  <Trans>Show</Trans>
                </>
              ) : (
                <>
                  <Download className="h-3 w-3" />
                  <Trans>Save</Trans>
                </>
              )}
            </Button>
          )}
        </div>
      </CardFooter>
    </DecoratedCard>
  );
});
