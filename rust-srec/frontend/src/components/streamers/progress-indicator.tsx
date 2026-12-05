import { Download as DownloadIcon, Clock } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { formatBytes, formatSpeed } from '../../lib/format';
import { cn } from '../../lib/utils';
import { formatLocalizedDuration } from '@/lib/datetime';
import { isPlaybackRatioWarmingUp, useDownloadStore } from '@/store/downloads';
import { Tooltip, TooltipContent, TooltipTrigger } from '../ui/tooltip';
import { StatusInfoTooltip } from '../shared/status-info-tooltip';

interface ProgressIndicatorProps {
  downloadId: string;
}

export function ProgressIndicator({ downloadId }: ProgressIndicatorProps) {
  const { i18n } = useLingui();
  const progress = useDownloadStore((state) => state.viewsById.get(downloadId));
  if (!progress) return null;
  const isWarmingUp = isPlaybackRatioWarmingUp(progress);
  const isHealthy = isWarmingUp || progress.playbackRatio >= 0.9;
  const cdnHost = progress.cdnHost || '';
  const tooltipTheme = isHealthy ? 'blue' : 'orange';
  const speedText = formatSpeed(Number(progress.speedBytesPerSec), {
    fixedDecimals: true,
  });
  const sizeText = formatBytes(Number(progress.bytesDownloaded), {
    fixedDecimals: true,
  });
  const durationText = formatLocalizedDuration(
    progress.durationSecs,
    i18n.locale,
  );

  const trigger = (
    <span className="flex w-full min-w-0 items-center justify-between gap-2 whitespace-nowrap text-xs tabular-nums">
      <span className="flex min-w-0 items-center gap-1.5">
        <span
          className={cn(
            'inline-flex shrink-0 items-center gap-1',
            isHealthy
              ? 'text-green-600 dark:text-green-400'
              : 'text-orange-600 dark:text-orange-400',
          )}
        >
          <DownloadIcon className="h-3 w-3 shrink-0" />
          {speedText}
        </span>
        <span aria-hidden="true" className="text-muted-foreground/50">
          ·
        </span>
        <span className="shrink-0 text-muted-foreground">{sizeText}</span>
      </span>
      <span className="flex min-w-0 items-center gap-1 text-muted-foreground">
        <Clock className="h-3 w-3 shrink-0" />
        <span className="truncate">{durationText}</span>
      </span>
    </span>
  );

  return (
    <Tooltip delayDuration={100}>
      <TooltipTrigger asChild>
        <button
          type="button"
          className={cn(
            // Reset native button styling to avoid unexpected padding/line-height differences.
            'appearance-none p-0 border-0 bg-transparent text-left rounded-md',
            'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background',
            'flex w-full overflow-hidden',
          )}
          aria-label={i18n._(msg`Show download details`)}
        >
          {trigger}
        </button>
      </TooltipTrigger>
      <TooltipContent
        side="top"
        className="p-0 bg-background text-foreground border border-border/50 shadow-xl backdrop-blur-md overflow-hidden rounded-xl"
        arrowClassName="bg-background fill-background"
      >
        <StatusInfoTooltip
          icon={<DownloadIcon className="w-4 h-4" />}
          title={<Trans>Download</Trans>}
          subtitle={
            <div className="tabular-nums">
              {speedText} · {sizeText}
            </div>
          }
          theme={tooltipTheme}
        >
          <div className="grid grid-cols-2 gap-2 text-xs">
            <div className="text-muted-foreground">
              <Trans>Duration</Trans>
            </div>
            <div className="text-foreground/90 tabular-nums">
              {durationText}
            </div>
            <div className="text-muted-foreground">
              <Trans>Ratio</Trans>
            </div>
            <div className="font-mono text-foreground/90 tabular-nums">
              {!isWarmingUp ? progress.playbackRatio.toFixed(2) + 'x' : '-'}
            </div>
            <div className="text-muted-foreground">
              <Trans>CDN</Trans>
            </div>
            <div className="font-mono text-foreground/90 break-all">
              {cdnHost || '-'}
            </div>
            {progress.downloadUrl && (
              <>
                <div className="text-muted-foreground">
                  <Trans>URL</Trans>
                </div>
                <div
                  className="font-mono text-foreground/90 break-all max-w-50 truncate"
                  title={progress.downloadUrl}
                >
                  {progress.downloadUrl}
                </div>
              </>
            )}
          </div>
        </StatusInfoTooltip>
      </TooltipContent>
    </Tooltip>
  );
}
