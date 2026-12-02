import { memo, useState } from 'react';
import { Link } from '@tanstack/react-router';
import {
  AlertCircle,
  Check,
  ChevronDown,
  Clock,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  KeyRound,
  Layers,
  Loader2,
  Play,
  RotateCcw,
  Square,
  Trash2,
  Workflow,
  X,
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
  CardMenuButton,
  DecoratedCard,
} from '@/components/shared/decorated-card';
import { DotSeparated } from '@/components/shared/list-panel';
import { routeName } from '@/components/proxies/proxy-route-label';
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
import type { SavedProxy } from '@/api/schemas/proxies';
import type { DirectDownloadLiveMetrics } from '@/hooks/use-direct-downloads-ws';

export interface DownloadCardProps {
  download: DirectDownload;
  liveMetrics?: DirectDownloadLiveMetrics;
  savedProxies?: SavedProxy[];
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

function formatEngineLabel(download: DirectDownload): string {
  const base =
    download.engine_type === 'FFMPEG'
      ? 'FFmpeg'
      : download.engine_type === 'MESIO'
        ? 'Mesio'
        : (download.engine_type ?? 'Mesio');
  if (download.output_format) {
    return `${base} → ${download.output_format.toUpperCase()}`;
  }
  return base;
}

export const DownloadCard = memo(function DownloadCard({
  download,
  liveMetrics,
  savedProxies,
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
  const [segmentsOpen, setSegmentsOpen] = useState(false);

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
  const primaryFile = files[0];
  const localDesktop = isLocalDesktopBackend();

  const canPlayPrimaryInline =
    primaryFile !== undefined &&
    isPlayable({ format: 'VIDEO', file_path: primaryFile.path });
  const canPlayPrimaryExternal =
    primaryFile !== undefined &&
    localDesktop &&
    Boolean(onOpenExternalFile) &&
    isExternallyPlayable({ format: 'VIDEO', file_path: primaryFile.path });

  const displayFormat = (
    download.detected_format ?? download.requested_format
  ).toUpperCase();

  const proxyLabel =
    download.proxy_route.kind === 'inherit'
      ? null
      : routeName(i18n, download.proxy_route, savedProxies);

  const subtitleParts = [
    { content: displayFormat, className: 'font-mono uppercase' },
    ...(download.is_live === true
      ? [{ content: i18n._(msg`Live`) }]
      : download.is_live === false
        ? [{ content: i18n._(msg`VOD`) }]
        : []),
    { content: formatEngineLabel(download) },
    ...(proxyLabel ? [{ content: proxyLabel }] : []),
  ];

  const statusMeta = (() => {
    switch (download.status) {
      case 'PENDING':
        return {
          label: i18n._(msg`Pending`),
          badgeClass: 'bg-muted text-muted-foreground',
          ringClass: 'bg-amber-500/15 text-amber-600 dark:text-amber-400',
          icon: Clock,
        };
      case 'DOWNLOADING':
        return {
          label: i18n._(msg`Downloading`),
          badgeClass: 'bg-primary text-primary-foreground',
          ringClass: 'bg-primary/15 text-primary',
          icon: Download,
        };
      case 'COMPLETED':
        return {
          label: i18n._(msg`Completed`),
          badgeClass: 'bg-muted text-foreground',
          ringClass: 'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400',
          icon: Check,
        };
      case 'FAILED':
        return {
          label: i18n._(msg`Failed`),
          badgeClass: 'bg-destructive/15 text-destructive',
          ringClass: 'bg-destructive/15 text-destructive',
          icon: X,
        };
      case 'CANCELLED':
        return {
          label: i18n._(msg`Cancelled`),
          badgeClass: 'bg-muted text-muted-foreground',
          ringClass: 'bg-muted text-muted-foreground',
          icon: Square,
        };
    }
  })();

  const StatusIcon = statusMeta.icon;
  const hasMetadataPills =
    files.length > 1 ||
    Boolean(download.pipeline_dag_id) ||
    download.has_custom_headers ||
    (download.status === 'DOWNLOADING' && segmentsCompleted > 0);

  return (
    <DecoratedCard className="gap-0 rounded-2xl py-0">
      <CardHeader className="relative z-10 flex flex-row items-start gap-3 px-4 pt-4 pb-2.5 space-y-0">
        <span
          aria-hidden="true"
          className={cn(
            'flex h-9 w-9 shrink-0 items-center justify-center rounded-full',
            statusMeta.ringClass,
          )}
        >
          <StatusIcon className="h-4 w-4" />
        </span>

        <div className="min-w-0 flex-1 space-y-0.5">
          <CardTitle
            className="truncate text-sm font-semibold leading-snug tracking-tight"
            title={download.name}
          >
            {download.name}
          </CardTitle>
          <p className="truncate text-[11px] text-muted-foreground">
            <DotSeparated parts={subtitleParts} />
          </p>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <span
            className={cn(
              'inline-flex h-5.5 items-center gap-1.5 rounded-full px-2.5 text-[11px] font-semibold whitespace-nowrap',
              statusMeta.badgeClass,
            )}
          >
            {download.status === 'DOWNLOADING' && download.is_live === true && (
              <span
                className="h-1.5 w-1.5 rounded-full bg-current animate-pulse"
                aria-hidden="true"
              />
            )}
            {statusMeta.label}
          </span>

          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <CardMenuButton className="-mr-1.5 h-7 w-7" />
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
              {primaryFile && (
                <DropdownMenuItem
                  onClick={() =>
                    void copy(
                      primaryFile.path,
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
        </div>
      </CardHeader>

      <CardContent className="relative z-10 flex-1 space-y-2.5 px-4 pt-0 pb-3.5 text-xs">
        <p
          className="truncate font-mono text-[11px] text-muted-foreground/80"
          title={download.url}
        >
          {download.url}
        </p>

        {/* Single-line telemetry strip (matches StreamerCard ProgressIndicator) */}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs tabular-nums text-muted-foreground">
          {download.status === 'DOWNLOADING' && (
            <span className="inline-flex items-center gap-1 font-semibold text-emerald-600 dark:text-emerald-400">
              <Download className="h-3 w-3 shrink-0" />
              {formatSpeed(speedBytesPerSec)}
            </span>
          )}
          <span className="font-medium text-foreground">
            {download.status === 'PENDING' && bytesDownloaded === 0 ? (
              <Trans>Waiting for slot</Trans>
            ) : (
              formatBytes(bytesDownloaded)
            )}
          </span>
          {durationSecs > 0 && (
            <span className="inline-flex items-center gap-1">
              <Clock className="h-3 w-3 shrink-0 opacity-70" />
              {formatDuration(durationSecs)}
            </span>
          )}
        </div>

        {/* Hairline live transfer indicator while actively downloading */}
        {download.status === 'DOWNLOADING' && (
          <div
            className="relative h-1 w-full overflow-hidden rounded-full bg-muted"
            aria-hidden="true"
          >
            <div className="rs-download-flow absolute inset-y-0 left-0 w-2/5 rounded-full bg-gradient-to-r from-transparent via-primary to-transparent" />
          </div>
        )}

        {/* Single output filename when not segmented */}
        {files.length === 1 && primaryFile && (
          <p
            className="truncate font-mono text-[11px] text-muted-foreground"
            title={primaryFile.path}
          >
            {primaryFile.filename}
          </p>
        )}

        {/* Metadata pills (segments disclosure, workflow link, custom headers) */}
        {hasMetadataPills && (
          <div className="flex flex-wrap items-center gap-1.5">
            {files.length > 1 && (
              <button
                type="button"
                aria-expanded={segmentsOpen}
                onClick={() => setSegmentsOpen((open) => !open)}
                className="inline-flex items-center gap-1 rounded-md border border-border/60 bg-muted/40 px-2 py-0.5 text-[11px] font-medium text-foreground transition-colors hover:border-primary/40 hover:text-primary"
              >
                <Layers className="h-3 w-3 text-muted-foreground" />
                <Trans>{files.length} files</Trans>
                <ChevronDown
                  className={cn(
                    'h-3 w-3 text-muted-foreground transition-transform duration-200',
                    segmentsOpen && 'rotate-180',
                  )}
                />
              </button>
            )}

            {files.length <= 1 &&
              download.status === 'DOWNLOADING' &&
              segmentsCompleted > 0 && (
                <span className="inline-flex items-center gap-1 rounded-md border border-border/60 bg-muted/40 px-2 py-0.5 text-[11px] font-medium text-muted-foreground">
                  <Layers className="h-3 w-3" />
                  <Trans>{segmentsCompleted} file(s)</Trans>
                </span>
              )}

            {download.pipeline_dag_id && (
              <Link
                to="/pipeline/executions/$pipelineId"
                params={{ pipelineId: download.pipeline_dag_id }}
                className="inline-flex items-center gap-1 rounded-md border border-primary/25 bg-primary/10 px-2 py-0.5 text-[11px] font-medium text-primary transition-colors hover:bg-primary/15"
              >
                <Workflow className="h-3 w-3" />
                <Trans>View Workflow Jobs</Trans>
              </Link>
            )}

            {download.has_custom_headers && (
              <Tooltip delayDuration={200}>
                <TooltipTrigger asChild>
                  <span className="inline-flex cursor-help items-center gap-1 rounded-md border border-border/60 bg-muted/40 px-2 py-0.5 text-[11px] font-medium text-muted-foreground">
                    <KeyRound className="h-3 w-3" />
                    <Trans>Headers ({download.header_names.length})</Trans>
                  </span>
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
        )}

        {/* Expandable segment list when download produced multiple files */}
        {files.length > 1 && segmentsOpen && (
          <div className="overflow-hidden rounded-xl border border-border/60 bg-background/70 divide-y divide-border/50">
            {files.map((file, idx) => {
              const playableInline = isPlayable({
                format: 'VIDEO',
                file_path: file.path,
              });
              const playableExternal =
                localDesktop &&
                Boolean(onOpenExternalFile) &&
                isExternallyPlayable({ format: 'VIDEO', file_path: file.path });
              return (
                <div
                  key={file.index}
                  className="flex items-center justify-between gap-2 px-2.5 py-1.5 text-[11px]"
                >
                  <div className="flex min-w-0 flex-1 items-center gap-1.5">
                    <span className="shrink-0 font-mono font-semibold text-muted-foreground">
                      #{idx + 1}
                    </span>
                    <span
                      className="truncate font-mono text-foreground"
                      title={file.path}
                    >
                      {file.filename}
                    </span>
                  </div>
                  <div className="flex shrink-0 items-center gap-1">
                    {playableInline && (
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        className="h-6 px-1.5 text-[11px]"
                        onClick={() => onPlayFile(download, file)}
                      >
                        <Trans>Play</Trans>
                      </Button>
                    )}
                    {playableExternal && onOpenExternalFile && (
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="h-6 w-6"
                        onClick={() => onOpenExternalFile(download, file)}
                        title={i18n._(msg`Open in external player`)}
                        aria-label={i18n._(msg`Open in external player`)}
                      >
                        <ExternalLink className="h-3 w-3" />
                      </Button>
                    )}
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-6 px-1.5 text-[11px]"
                      onClick={() => onSaveFile(download, file)}
                    >
                      {localDesktop ? <Trans>Show</Trans> : <Trans>Save</Trans>}
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {download.error_message && (
          <div className="flex items-start gap-2 rounded-xl border border-destructive/20 bg-destructive/8 px-2.5 py-2 text-[11px] text-destructive">
            <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span
              className="line-clamp-2 break-words leading-relaxed"
              title={download.error_message}
            >
              {download.error_message}
            </span>
          </div>
        )}
      </CardContent>

      <CardFooter className="relative z-10 mt-auto flex items-center justify-between gap-2 border-t border-border/35 bg-muted/15 px-4 py-2.5">
        <span className="text-[11px] tabular-nums text-muted-foreground/80">
          {formatDate(i18n.locale, download.created_at, {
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
              variant="ghost"
              className="h-7 gap-1 rounded-lg bg-destructive/10 px-2.5 text-xs text-destructive hover:bg-destructive/20 hover:text-destructive"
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
              className="h-7 gap-1 rounded-lg px-2.5 text-xs"
              onClick={() => onRetry(download)}
            >
              <RotateCcw className="h-3 w-3" />
              <Trans>Retry</Trans>
            </Button>
          )}

          {primaryFile && canPlayPrimaryInline && (
            <Button
              type="button"
              size="sm"
              variant="secondary"
              className="h-7 gap-1 rounded-lg px-2.5 text-xs"
              onClick={() => onPlayFile(download, primaryFile)}
            >
              <Play className="h-3 w-3" />
              <Trans>Play</Trans>
            </Button>
          )}

          {primaryFile && canPlayPrimaryExternal && onOpenExternalFile && (
            <Button
              type="button"
              size="icon"
              variant="ghost"
              className="h-7 w-7 rounded-lg"
              onClick={() => onOpenExternalFile(download, primaryFile)}
              title={i18n._(msg`Open in external player`)}
              aria-label={i18n._(msg`Open in external player`)}
            >
              <ExternalLink className="h-3.5 w-3.5" />
            </Button>
          )}

          {primaryFile && (
            <Button
              type="button"
              size="icon"
              variant="ghost"
              className="h-7 w-7 rounded-lg text-muted-foreground hover:text-foreground"
              onClick={() => onSaveFile(download, primaryFile)}
              title={
                localDesktop
                  ? i18n._(msg`Show in folder`)
                  : i18n._(msg`Save file`)
              }
              aria-label={
                localDesktop
                  ? i18n._(msg`Show in folder`)
                  : i18n._(msg`Save file`)
              }
            >
              {localDesktop ? (
                <FolderOpen className="h-3.5 w-3.5" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
            </Button>
          )}

          {!isActive && (
            <Button
              type="button"
              size="icon"
              variant="ghost"
              className="h-7 w-7 rounded-lg text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
              onClick={() => onDelete(download)}
              title={i18n._(msg`Delete`)}
              aria-label={i18n._(msg`Delete`)}
            >
              <Trash2 className="h-3.5 w-3.5" />
            </Button>
          )}
        </div>
      </CardFooter>
    </DecoratedCard>
  );
});
