import type { ReactNode } from 'react';
import { Link } from '@tanstack/react-router';
import { useQuery } from '@tanstack/react-query';
import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  CalendarClock,
  ChevronRight,
  Clock,
  Download as DownloadIcon,
  Gauge,
  Globe,
  Layers,
  Link as LinkIcon,
  Save,
  Zap,
  type LucideIcon,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { useShallow } from 'zustand/react/shallow';

import { queryKeys } from '@/api/query-keys';
import { Badge } from '@/components/ui/badge';
import { CountUp } from '@/components/ui/count-up';
import { useLiveDuration } from '@/hooks/use-live-duration';
import { formatDate, formatLocalizedDuration } from '@/lib/datetime';
import { formatBytesParts, formatSpeedParts } from '@/lib/format';
import { cn } from '@/lib/utils';
import { getSession } from '@/server/functions/sessions';
import {
  isPlaybackRatioWarmingUp,
  useDownloadStore,
  type Download,
} from '@/store/downloads';
import { Panel, PANEL_LINK } from './panel';

/** How often the title is read again, which streamers change while live. */
const RECORDING_POLL_MS = 30_000;

const FIXED_DECIMALS = { fixedDecimals: true } as const;

const formatLiveSpeedParts = (value: number | bigint) =>
  formatSpeedParts(Number(value), FIXED_DECIMALS);

const formatLiveSizeParts = (value: number | bigint) =>
  formatBytesParts(Number(value), FIXED_DECIMALS);

const formatLiveRatioParts = (value: number | bigint) => ({
  value: (Number(value) / 100).toFixed(2),
  unit: 'x',
});

const STATUS_LABELS: Record<string, MessageDescriptor> = {
  starting: msg`Starting`,
  downloading: msg`Downloading`,
  paused: msg`Paused`,
  completed: msg`Completed`,
  failed: msg`Failed`,
  cancelled: msg`Cancelled`,
};

const UNIT = 'ml-1 text-xs font-medium text-muted-foreground';

function Figure({
  icon: Icon,
  label,
  className,
  children,
}: {
  icon: LucideIcon;
  label: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div className="min-w-0">
      <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
        <Icon className="size-3 shrink-0" aria-hidden="true" />
        {label}
      </dt>
      <dd
        className={cn(
          'mt-1 truncate text-base leading-snug font-semibold tabular-nums',
          className,
        )}
      >
        {children}
      </dd>
    </div>
  );
}

function SourceRow({
  icon: Icon,
  label,
  value,
}: {
  icon: LucideIcon;
  label: ReactNode;
  value: string;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-x-4 gap-y-0.5 @lg:flex-row">
      <dt className="flex w-28 shrink-0 items-center gap-1.5 self-start text-xs leading-5 text-muted-foreground">
        <Icon className="size-3 shrink-0" aria-hidden="true" />
        {label}
      </dt>
      <dd className="line-clamp-2 min-w-0 font-mono text-xs leading-5 break-all text-foreground/80">
        {value}
      </dd>
    </div>
  );
}

function CurrentDownload({ download }: { download: Download }) {
  const { i18n } = useLingui();
  const { data: session } = useQuery({
    queryKey: queryKeys.sessions.detail(download.sessionId),
    queryFn: () => getSession({ data: download.sessionId }),
    refetchInterval: RECORDING_POLL_MS,
  });
  // Empty until the first progress report.
  const status = download.status || 'downloading';
  const durationSecs = useLiveDuration(
    download.downloadId,
    download.durationSecs,
    status === 'downloading',
  );
  const isRatioWarmingUp = isPlaybackRatioWarmingUp(download);

  return (
    <Panel
      className="border-red-500/20 bg-red-500/5"
      title={
        <>
          <DownloadIcon
            aria-hidden="true"
            className="size-4 shrink-0 animate-bounce text-red-500 motion-reduce:animate-none"
          />
          <Trans>Recording now</Trans>
          {/* A narrow panel has no room for it beside the link. */}
          <Badge
            variant="outline"
            className="hidden animate-pulse border-red-500/30 bg-red-500/10 text-red-600 motion-reduce:animate-none @sm:inline-flex dark:text-red-400"
          >
            {i18n._(STATUS_LABELS[status] ?? STATUS_LABELS.downloading)}
          </Badge>
        </>
      }
      action={
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: download.sessionId }}
          className={PANEL_LINK}
        >
          <Trans>Open recording</Trans>
          <ChevronRight className="size-3.5" aria-hidden="true" />
        </Link>
      }
    >
      {session?.title && (
        <p className="text-lg leading-snug font-semibold tracking-tight wrap-anywhere">
          {session.title}
        </p>
      )}
      <dl className="grid grid-cols-2 gap-x-4 gap-y-4 @lg:grid-cols-3 @3xl:grid-cols-6">
        <Figure
          icon={CalendarClock}
          label={<Trans context="start time">Started</Trans>}
        >
          {session
            ? formatDate(i18n.locale, session.start_time, {
                timeStyle: 'short',
              })
            : '-'}
        </Figure>
        <Figure icon={Clock} label={<Trans>Duration</Trans>}>
          {formatLocalizedDuration(durationSecs, i18n.locale, {
            showSeconds: true,
          })}
        </Figure>
        <Figure icon={Save} label={<Trans>Size</Trans>}>
          <CountUp
            value={Number(download.bytesDownloaded)}
            formatParts={formatLiveSizeParts}
            unitClassName={UNIT}
          />
        </Figure>
        <Figure icon={Zap} label={<Trans>Speed</Trans>}>
          <CountUp
            value={Number(download.speedBytesPerSec)}
            formatParts={formatLiveSpeedParts}
            unitClassName={UNIT}
          />
        </Figure>
        <Figure icon={Layers} label={<Trans>Segments</Trans>}>
          {download.segmentsCompleted}
        </Figure>
        <Figure
          icon={Gauge}
          label={<Trans>Ratio</Trans>}
          className={cn(
            isRatioWarmingUp
              ? 'text-muted-foreground'
              : download.playbackRatio < 0.9
                ? 'text-amber-600 dark:text-amber-400'
                : download.playbackRatio > 1.1 &&
                  'text-emerald-600 dark:text-emerald-400',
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
        </Figure>
      </dl>
      {(download.downloadUrl || download.cdnHost) && (
        <dl className="space-y-2 border-t border-red-500/15 pt-4">
          {download.cdnHost && (
            <SourceRow
              icon={Globe}
              label={<Trans>CDN</Trans>}
              value={download.cdnHost}
            />
          )}
          {download.downloadUrl && (
            <SourceRow
              icon={LinkIcon}
              label={<Trans>Stream URL</Trans>}
              value={download.downloadUrl}
            />
          )}
        </dl>
      )}
    </Panel>
  );
}

/**
 * The streamer's running downloads, if any. Reads them itself, so that progress
 * ticks re-render these figures rather than the page around them. It has to stay
 * mounted when the last one ends, to fade it out.
 */
export function CurrentRecording({ streamerId }: { streamerId: string }) {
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
        >
          <CurrentDownload download={download} />
        </motion.div>
      ))}
    </AnimatePresence>
  );
}
