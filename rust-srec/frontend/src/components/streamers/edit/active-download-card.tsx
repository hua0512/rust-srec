import { memo, type ReactNode } from 'react';
import {
  Download,
  Zap,
  Save,
  Clock,
  Layers,
  Gauge,
  Globe,
  Link,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { CountUp } from '@/components/ui/count-up';
import { motion, AnimatePresence } from 'motion/react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { cn } from '@/lib/utils';
import { formatBytesParts, formatSpeedParts } from '@/lib/format';
import { formatLocalizedDuration } from '@/lib/datetime';
import { useLiveDuration } from '@/hooks/use-live-duration';
import { useShallow } from 'zustand/react/shallow';
import {
  isPlaybackRatioWarmingUp,
  useDownloadStore,
  type Download as ActiveDownload,
} from '@/store/downloads';

interface ActiveDownloadCardProps {
  streamerId: string;
}

const FIXED_DECIMALS = { fixedDecimals: true } as const;

const formatLiveSpeedParts = (value: number | bigint) =>
  formatSpeedParts(Number(value), FIXED_DECIMALS);

const formatLiveSizeParts = (value: number | bigint) =>
  formatBytesParts(Number(value), FIXED_DECIMALS);

const formatLiveRatioParts = (value: number | bigint) => ({
  value: (Number(value) / 100).toFixed(2),
  unit: 'x',
});

interface MetricCellProps {
  icon: ReactNode;
  label: ReactNode;
  valueClassName?: string;
  children: ReactNode;
}

function MetricCell({
  icon,
  label,
  valueClassName,
  children,
}: MetricCellProps) {
  return (
    <div className="min-w-0 space-y-1">
      <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
        {icon}
        <span className="truncate">{label}</span>
      </div>
      <div
        className={cn(
          'truncate text-base font-semibold leading-snug tabular-nums',
          valueClassName,
        )}
      >
        {children}
      </div>
    </div>
  );
}

const ActiveDownloadBody = memo(function ActiveDownloadBody({
  download,
}: {
  download: ActiveDownload;
}) {
  const { i18n } = useLingui();
  const isActivelyDownloading =
    !download.status || download.status.toLowerCase() === 'downloading';
  const liveDurationSecs = useLiveDuration(
    download.downloadId,
    download.durationSecs,
    isActivelyDownloading,
  );
  const isRatioWarmingUp = isPlaybackRatioWarmingUp(download);

  return (
    <>
      <div className="flex items-center justify-between gap-2 text-sm font-semibold text-red-500">
        <div className="flex min-w-0 items-center gap-2">
          <Download className="h-4 w-4 shrink-0 animate-bounce" />
          <span className="truncate">
            <Trans>Active Download</Trans>
          </span>
        </div>
        <Badge
          variant="outline"
          className="shrink-0 animate-pulse border-red-500/30 bg-red-500/10 text-red-500"
        >
          {download.status || <Trans>Downloading</Trans>}
        </Badge>
      </div>

      <div className="grid grid-cols-2 gap-x-3 gap-y-4 pt-1">
        {download.downloadUrl && (
          <div className="col-span-2 min-w-0 space-y-1 overflow-hidden">
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Link className="h-3 w-3 shrink-0" /> <Trans>Stream URL</Trans>
            </div>
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  className="block w-full cursor-help truncate border-0 bg-transparent p-0 text-left font-mono text-xs text-foreground/80 transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-1 rounded-xs"
                >
                  {download.downloadUrl}
                </button>
              </TooltipTrigger>
              <TooltipContent
                side="bottom"
                className="max-w-125 break-all font-mono text-[10px]"
              >
                {download.downloadUrl}
              </TooltipContent>
            </Tooltip>
          </div>
        )}
        {download.cdnHost && (
          <div className="col-span-2 min-w-0 space-y-1 overflow-hidden">
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Globe className="h-3 w-3 shrink-0" /> <Trans>CDN</Trans>
            </div>
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  className="block w-full cursor-help truncate border-0 bg-transparent p-0 text-left font-mono text-xs font-medium text-foreground/80 transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-1 rounded-xs"
                >
                  {download.cdnHost}
                </button>
              </TooltipTrigger>
              <TooltipContent
                side="bottom"
                className="max-w-100 break-all font-mono text-[10px]"
              >
                {download.cdnHost}
              </TooltipContent>
            </Tooltip>
          </div>
        )}

        <MetricCell
          icon={<Zap className="h-3 w-3 shrink-0" />}
          label={<Trans>Speed</Trans>}
        >
          <CountUp
            value={Number(download.speedBytesPerSec)}
            formatParts={formatLiveSpeedParts}
            unitClassName="ml-1 text-xs font-medium text-muted-foreground"
          />
        </MetricCell>

        <MetricCell
          icon={<Save className="h-3 w-3 shrink-0" />}
          label={<Trans>Size</Trans>}
        >
          <CountUp
            value={Number(download.bytesDownloaded)}
            formatParts={formatLiveSizeParts}
            unitClassName="ml-1 text-xs font-medium text-muted-foreground"
          />
        </MetricCell>

        <MetricCell
          icon={<Clock className="h-3 w-3 shrink-0" />}
          label={<Trans>Duration</Trans>}
        >
          {formatLocalizedDuration(liveDurationSecs, i18n.locale, {
            showSeconds: true,
          })}
        </MetricCell>

        <MetricCell
          icon={<Layers className="h-3 w-3 shrink-0" />}
          label={<Trans>Segments</Trans>}
        >
          {download.segmentsCompleted}
        </MetricCell>

        <MetricCell
          icon={<Gauge className="h-3 w-3 shrink-0" />}
          label={<Trans>Ratio</Trans>}
          valueClassName={cn(
            isRatioWarmingUp
              ? 'text-muted-foreground'
              : download.playbackRatio < 0.9
                ? 'text-yellow-500'
                : download.playbackRatio > 1.1
                  ? 'text-emerald-500'
                  : '',
          )}
        >
          {isRatioWarmingUp ? (
            '-'
          ) : (
            <CountUp
              value={download.playbackRatio * 100}
              formatParts={formatLiveRatioParts}
              unitClassName="ml-0.5 text-xs font-medium opacity-75"
            />
          )}
        </MetricCell>
      </div>
    </>
  );
});

// Reads the downloads itself so that progress ticks re-render this card
// rather than the editor page around it.
export const ActiveDownloadCard = memo(function ActiveDownloadCard({
  streamerId,
}: ActiveDownloadCardProps) {
  const downloads = useDownloadStore(
    useShallow((state) => state.getDownloadsByStreamer(streamerId)),
  );
  return (
    <AnimatePresence mode="popLayout">
      {downloads.map((download) => (
        <motion.div
          key={download.downloadId}
          initial={{ opacity: 0, y: 20, scale: 0.95 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={{ opacity: 0, scale: 0.95, transition: { duration: 0.2 } }}
          className="space-y-4 rounded-xl border border-red-500/20 bg-red-500/5 p-5 shadow-sm"
        >
          <ActiveDownloadBody download={download} />
        </motion.div>
      ))}
    </AnimatePresence>
  );
});
