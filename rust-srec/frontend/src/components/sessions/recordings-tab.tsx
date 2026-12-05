import { memo, useMemo } from 'react';
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  cardSurfaceVariants,
} from '@/components/ui/card';
import { cn } from '@/lib/utils';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { Trans } from '@lingui/react/macro';
import { plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { motion, AnimatePresence } from 'motion/react';
import { formatBytes, formatDuration } from '@/lib/format';
import {
  FileVideo,
  Download,
  ExternalLink,
  FolderOpen,
  Play,
  Video,
  MessageSquare,
  Timer,
  Scissors,
  Link2,
  Unlink,
  ArrowRight,
} from 'lucide-react';
import { isExternallyPlayable, isPlayable } from '@/lib/media';
import { ListPanelEmpty } from '@/components/shared/list-panel';
import { getMediaFileTypeMeta } from '@/lib/media-file-type';
import { MediaOutput } from '@/api/schemas/system';
import type { SessionSegment } from '@/api/schemas/session';
import {
  formatSplitReason,
  parseDiscontinuityDetails,
  SplitReasonDetails,
} from '@/lib/split-reason';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { formatDate, formatLocalizedDuration } from '@/lib/datetime';
import { isLocalDesktopBackend } from '@/desktop/desktop-auth';

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0;
}

function normalizeTimelinePath(path: string): string {
  const normalized = path.replaceAll('\\', '/');
  const normalizedLower = normalized.toLowerCase();

  if (normalizedLower.startsWith('//?/unc/')) {
    return `//${normalized.slice('//?/UNC/'.length)}`;
  }
  if (/^\/\/\?\/[a-z]:($|\/)/i.test(normalized)) {
    return normalized.slice('//?/'.length);
  }

  return normalized;
}

interface RecordingsTabProps {
  isLoading: boolean;
  outputs: MediaOutput[];
  segments?: SessionSegment[];
  isSegmentsLoading?: boolean;
  onDownload: (output: MediaOutput) => void;
  onPlay: (output: MediaOutput) => void;
  onOpenExternal?: (output: MediaOutput) => void;
}

export type SplitReasonRecord = {
  code?: string | null;
  details?: unknown;
};

export type TimelineBoundaryKind = 'break' | 'discontinuity' | 'lossless_split';

/** Intermediate shape used during grouping (mutable, optional fields). */
interface TimelineGroupBuilder {
  id: string;
  baseName: string;
  startTimeMs?: number;
  /** Authoritative segment completion timestamp from `SessionSegment.completed_at`. */
  segmentCompletedAtMs?: number;
  endTimeMs: number;
  durationSecs: number | null;
  sizeBytes: number;
  outputs: MediaOutput[];
  splitReason?: SplitReasonRecord;
}

/** Finalized group with all fields resolved — no optional timestamps. */
export interface TimelineGroup {
  id: string;
  baseName: string;
  startTimeMs: number;
  endTimeMs: number;
  durationSecs: number | null;
  sizeBytes: number;
  outputs: MediaOutput[];
  splitReason?: SplitReasonRecord;
  boundaryReasonBefore?: SplitReasonRecord;
  gapSecsBefore: number;
}

const MAX_STAGGER_DELAY = 0.5;

// --- Extracted child components ---

const SplitReasonBadge = memo(function SplitReasonBadge({
  splitReason,
  isSegmentsLoading,
}: {
  splitReason?: SplitReasonRecord;
  isSegmentsLoading?: boolean;
}) {
  const { i18n } = useLingui();
  if (isSegmentsLoading || !splitReason) return null;
  const formattedReason = formatSplitReason(i18n, splitReason);
  if (!formattedReason) return null;

  return (
    <Tooltip delayDuration={200}>
      <TooltipTrigger asChild>
        <Badge
          variant="outline"
          className="h-5 px-1.5 gap-1 text-[10px] max-w-24 sm:max-w-40 cursor-help font-normal"
        >
          <Scissors className="h-2.5 w-2.5 opacity-70 shrink-0" />
          <span className="truncate">{formattedReason}</span>
        </Badge>
      </TooltipTrigger>
      <TooltipContent
        side="bottom"
        sideOffset={6}
        className="max-w-[min(720px,calc(100vw-2rem))] px-3 py-2 bg-background text-foreground border shadow-xl z-[100]"
      >
        <div className="text-xs font-medium">
          <Trans>Split Reason: {formattedReason}</Trans>
        </div>
        <SplitReasonDetails
          i18n={i18n}
          code={splitReason.code ?? ''}
          details={splitReason.details}
        />
      </TooltipContent>
    </Tooltip>
  );
});

const OutputRow = memo(function OutputRow({
  output,
  onDownload,
  onPlay,
  onOpenExternal,
}: {
  output: MediaOutput;
  onDownload: (output: MediaOutput) => void;
  onPlay: (output: MediaOutput) => void;
  onOpenExternal?: (output: MediaOutput) => void;
}) {
  const { i18n } = useLingui();
  const fileName = output.file_path.split(/[/\\]/).pop();
  // Local desktop builds own the file on disk; remote desktop sessions download
  // from the remote server just like the web UI.
  const isLocalDesktop = isLocalDesktopBackend();
  // `format` is a media file type (VIDEO, DANMU_XML, ...), not an extension.
  const typeMeta = getMediaFileTypeMeta(output.format);
  const TypeIcon = typeMeta.icon;

  return (
    <div className="p-3 px-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3 hover:bg-muted/10 transition-colors">
      <div className="flex items-center gap-3 overflow-hidden min-w-0">
        <TypeIcon className="h-4 w-4 text-primary/50 shrink-0" />
        <div className="flex items-center gap-2 min-w-0">
          <Badge variant="outline" className="text-[9px] px-1 h-4 shrink-0">
            {i18n._(typeMeta.label)}
          </Badge>
          <p
            className="text-xs truncate font-mono text-foreground/80"
            title={fileName}
          >
            {fileName}
          </p>
        </div>
      </div>
      <div className="flex items-center gap-2 shrink-0">
        <Button
          variant="outline"
          size="sm"
          className="h-7 text-[10px]"
          onClick={() => onDownload(output)}
        >
          {isLocalDesktop ? (
            <>
              <FolderOpen className="mr-1.5 h-3 w-3" />{' '}
              <Trans>Show in folder</Trans>
            </>
          ) : (
            <>
              <Download className="mr-1.5 h-3 w-3" /> <Trans>Download</Trans>
            </>
          )}
        </Button>
        {output.format === 'DANMU_XML' && (
          <Button
            variant="secondary"
            size="sm"
            className="h-7 text-[10px]"
            onClick={(e) => {
              e.stopPropagation();
              onPlay(output);
            }}
          >
            <MessageSquare className="mr-1.5 h-3 w-3" />{' '}
            <Trans>View Danmu</Trans>
          </Button>
        )}
        {isExternallyPlayable(output) && onOpenExternal && (
          <Button
            variant="outline"
            size="sm"
            className="h-7 text-[10px]"
            onClick={(e) => {
              e.stopPropagation();
              onOpenExternal(output);
            }}
          >
            <ExternalLink className="mr-1.5 h-3 w-3" />{' '}
            <Trans>Open in player</Trans>
          </Button>
        )}
        {isPlayable(output) && (
          <Button
            variant="default"
            size="sm"
            className="h-7 text-[10px]"
            onClick={(e) => {
              e.stopPropagation();
              onPlay(output);
            }}
          >
            <Play className="mr-1.5 h-3 w-3" /> <Trans>Play</Trans>
          </Button>
        )}
      </div>
    </div>
  );
});

const TimelineNode = memo(function TimelineNode({
  group,
  index,
  isSegmentsLoading,
  onDownload,
  onPlay,
  onOpenExternal,
}: {
  group: TimelineGroup;
  index: number;
  isSegmentsLoading?: boolean;
  onDownload: (output: MediaOutput) => void;
  onPlay: (output: MediaOutput) => void;
  onOpenExternal?: (output: MediaOutput) => void;
}) {
  const { i18n } = useLingui();
  const delay = Math.min(index * 0.05, MAX_STAGGER_DELAY);
  const boundaryKind = classifyTimelineBoundary(
    group.boundaryReasonBefore,
    group.gapSecsBefore,
  );
  const discontinuityDetails =
    boundaryKind === 'discontinuity'
      ? parseDiscontinuityDetails(group.boundaryReasonBefore?.details)
      : null;

  return (
    <motion.div
      initial={{ opacity: 0, x: -10 }}
      animate={{ opacity: 1, x: 0 }}
      transition={{ delay }}
      className="relative"
    >
      {/* Timeline Dot */}
      <div className="absolute -left-[31px] top-4 h-3.5 w-3.5 rounded-full bg-primary/20 border-2 border-card ring-2 ring-primary/40 z-10" />

      {/* Break or Split indicator */}
      {index > 0 && (
        <div className="absolute -top-6 -left-[38px] flex items-center gap-2 bg-card rounded-md">
          {boundaryKind === 'break' ? (
            <Badge
              variant="destructive"
              className="h-5 px-1.5 gap-1 font-mono text-[10px]"
            >
              <Unlink className="h-3 w-3" />
              <Trans>Break</Trans>{' '}
              {group.gapSecsBefore > 0
                ? `(${formatDuration(group.gapSecsBefore)})`
                : ''}
            </Badge>
          ) : boundaryKind === 'discontinuity' ? (
            discontinuityDetails ? (
              <Tooltip delayDuration={200}>
                <TooltipTrigger asChild>
                  <Badge
                    variant="destructive"
                    className="h-5 px-1.5 gap-1 font-mono text-[10px] cursor-help"
                  >
                    <Unlink className="h-3 w-3" />
                    <Trans>Discontinuity</Trans>
                  </Badge>
                </TooltipTrigger>
                <TooltipContent
                  side="bottom"
                  sideOffset={6}
                  className="max-w-[min(720px,calc(100vw-2rem))] px-3 py-2 bg-background text-foreground border shadow-xl z-[100]"
                >
                  <div className="text-xs font-medium">
                    <Trans>Discontinuity</Trans>
                  </div>
                  <SplitReasonDetails
                    i18n={i18n}
                    code="discontinuity"
                    details={group.boundaryReasonBefore?.details}
                  />
                </TooltipContent>
              </Tooltip>
            ) : (
              <Badge
                variant="destructive"
                className="h-5 px-1.5 gap-1 font-mono text-[10px]"
              >
                <Unlink className="h-3 w-3" />
                <Trans>Discontinuity</Trans>
              </Badge>
            )
          ) : (
            <Badge
              variant="secondary"
              className="h-5 px-1.5 gap-1 text-[10px] text-primary bg-primary/10 border-primary/20"
            >
              <Link2 className="h-3 w-3" />
              <Trans>Lossless Split</Trans>
            </Badge>
          )}
          <SplitReasonBadge
            splitReason={
              boundaryKind === 'discontinuity'
                ? (discontinuityDetails?.formatChange ?? undefined)
                : group.boundaryReasonBefore
            }
            isSegmentsLoading={isSegmentsLoading}
          />
        </div>
      )}

      {/* Group Card */}
      <div
        className={cn(
          cardSurfaceVariants({ hover: 'lift' }),
          'w-full overflow-hidden hover:border-border/80',
        )}
      >
        <div className="bg-muted/30 px-4 py-3 border-b border-border/30 flex flex-col sm:flex-row sm:items-center justify-between gap-2">
          <div className="min-w-0">
            <h4
              className="font-semibold text-sm truncate"
              title={group.baseName}
            >
              {group.baseName}
            </h4>
            <div className="flex items-center gap-3 text-xs text-muted-foreground mt-1">
              <span className="font-mono flex items-center gap-1">
                {formatDate(i18n.locale, new Date(group.startTimeMs), {
                  hour: '2-digit',
                  minute: '2-digit',
                  second: '2-digit',
                })}
                {group.startTimeMs !== group.endTimeMs && (
                  <>
                    <ArrowRight className="h-3 w-3 opacity-50" />
                    {formatDate(i18n.locale, new Date(group.endTimeMs), {
                      hour: '2-digit',
                      minute: '2-digit',
                      second: '2-digit',
                    })}
                  </>
                )}
              </span>
              <span>•</span>
              <span>{formatBytes(group.sizeBytes)}</span>
              {group.durationSecs && group.durationSecs > 0 && (
                <>
                  <span>•</span>
                  <span className="flex items-center gap-1">
                    <Timer className="h-3 w-3 opacity-50" />
                    {formatLocalizedDuration(group.durationSecs, i18n.locale, {
                      showSeconds: true,
                    })}
                  </span>
                </>
              )}
            </div>
          </div>
        </div>

        {/* Files within Group */}
        <div className="divide-y divide-border/20">
          {group.outputs.map((out) => (
            <OutputRow
              key={out.id}
              output={out}
              onDownload={onDownload}
              onPlay={onPlay}
              onOpenExternal={onOpenExternal}
            />
          ))}
        </div>
      </div>
    </motion.div>
  );
});

// --- Main component ---

export function classifyTimelineBoundary(
  reason: SplitReasonRecord | undefined,
  gapSecs: number,
): TimelineBoundaryKind {
  if (gapSecs > 5) return 'break';
  if (reason?.code === 'discontinuity') return 'discontinuity';
  return 'lossless_split';
}

export function buildTimelineGroups(
  outputs: MediaOutput[],
  segments?: SessionSegment[],
): TimelineGroup[] {
  interface SegmentInfo {
    splitReason: SplitReasonRecord;
    durationSecs?: number;
    startedAtMs: number;
    completedAtMs?: number;
  }
  const segmentInfoByPath = new Map<string, SegmentInfo>();
  for (const s of segments || []) {
    if (!isNonEmptyString(s.file_path) || !s.created_at) continue;
    const normalizedPath = normalizeTimelinePath(s.file_path);
    const info: SegmentInfo = {
      splitReason: {
        code: s.split_reason_code,
        details: s.split_reason_details,
      },
      durationSecs: s.duration_secs || undefined,
      startedAtMs: new Date(s.created_at).getTime(),
      completedAtMs: s.completed_at
        ? new Date(s.completed_at).getTime()
        : undefined,
    };
    const fileName = normalizedPath.split('/').pop();
    for (const key of [normalizedPath, fileName]) {
      if (!isNonEmptyString(key) || segmentInfoByPath.has(key)) continue;
      segmentInfoByPath.set(key, info);
    }
  }

  const groupsMap = new Map<string, TimelineGroupBuilder>();
  for (const output of outputs) {
    const normalizedPath = normalizeTimelinePath(output.file_path);
    const lastDot = normalizedPath.lastIndexOf('.');
    const lastSlash = normalizedPath.lastIndexOf('/');
    const isExtension = lastDot > lastSlash;
    const basePath = isExtension
      ? normalizedPath.substring(0, lastDot)
      : normalizedPath;
    const baseName = basePath.split('/').pop() || 'Unknown';

    const fileName = normalizedPath.split('/').pop();
    const segInfo =
      segmentInfoByPath.get(normalizedPath) ??
      (isNonEmptyString(fileName)
        ? segmentInfoByPath.get(fileName)
        : undefined);

    let group = groupsMap.get(basePath);
    if (!group) {
      group = {
        id: basePath,
        baseName,
        endTimeMs: new Date(output.created_at).getTime(),
        durationSecs: null,
        sizeBytes: 0,
        outputs: [],
      };
      groupsMap.set(basePath, group);
    } else {
      const outTs = new Date(output.created_at).getTime();
      if (outTs > group.endTimeMs) {
        group.endTimeMs = outTs;
      }
    }

    if (
      segInfo?.startedAtMs &&
      (!group.startTimeMs || segInfo.startedAtMs < group.startTimeMs)
    ) {
      group.startTimeMs = segInfo.startedAtMs;
    }
    if (
      segInfo?.completedAtMs &&
      (!group.segmentCompletedAtMs ||
        segInfo.completedAtMs > group.segmentCompletedAtMs)
    ) {
      group.segmentCompletedAtMs = segInfo.completedAtMs;
    }

    const effectiveDur = segInfo?.durationSecs ?? output.duration_secs ?? null;
    if (
      effectiveDur &&
      (!group.durationSecs || effectiveDur > group.durationSecs)
    ) {
      group.durationSecs = effectiveDur;
    }

    group.sizeBytes += output.file_size_bytes;
    group.outputs.push(output);

    if (!group.splitReason && segInfo?.splitReason) {
      group.splitReason = segInfo.splitReason;
    }
  }

  const finalized: TimelineGroup[] = Array.from(groupsMap.values()).map(
    (group) => {
      // Post-processed outputs (such as thumbnails created after remuxing) carry
      // later `created_at` timestamps than the segment itself, so prefer the
      // segment's recorded completion time whenever available.
      const endTimeMs = group.segmentCompletedAtMs ?? group.endTimeMs;
      return {
        id: group.id,
        baseName: group.baseName,
        startTimeMs: group.startTimeMs ?? endTimeMs,
        endTimeMs,
        durationSecs: group.durationSecs,
        sizeBytes: group.sizeBytes,
        outputs: group.outputs,
        splitReason: group.splitReason,
        gapSecsBefore: 0,
      };
    },
  );

  finalized.sort((a, b) => a.startTimeMs - b.startTimeMs);

  for (let i = 1; i < finalized.length; i++) {
    const current = finalized[i];
    const previous = finalized[i - 1];
    current.gapSecsBefore = Math.max(
      0,
      (current.startTimeMs - previous.endTimeMs) / 1000,
    );
    current.boundaryReasonBefore = previous.splitReason;
  }

  return finalized;
}

export function RecordingsTab({
  isLoading,
  outputs,
  segments,
  isSegmentsLoading,
  onDownload,
  onPlay,
  onOpenExternal,
}: RecordingsTabProps) {
  const { i18n } = useLingui();
  const timelineGroups = useMemo(
    () => buildTimelineGroups(outputs, segments),
    [outputs, segments],
  );

  return (
    <motion.div
      initial={{ opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.2 }}
    >
      <Card>
        <CardHeader className="border-b border-border/40 pb-4 flex flex-row items-center justify-between">
          <CardTitle className="text-lg font-semibold flex items-center gap-2">
            <FileVideo className="h-5 w-5 text-primary/70" />
            <Trans>Media Timeline</Trans>
          </CardTitle>
          <Badge variant="secondary" className="font-mono text-xs">
            {t(
              i18n,
            )`${plural(timelineGroups.length, { one: '# Segment', other: '# Segments' })} (${plural(outputs.length, { one: '# File', other: '# Files' })})`}
          </Badge>
        </CardHeader>
        <CardContent className="p-0">
          {isLoading ? (
            <div className="p-6 space-y-4">
              <Skeleton className="h-24 w-full rounded-xl" />
              <Skeleton className="h-24 w-full rounded-xl" />
            </div>
          ) : outputs.length === 0 ? (
            <ListPanelEmpty
              icon={Video}
              title={<Trans>No media outputs generated yet.</Trans>}
            />
          ) : (
            <div className="p-4 sm:p-6">
              <div className="relative pl-6 ml-2 sm:ml-4 border-l-2 border-border/60 pb-4 space-y-8">
                <AnimatePresence mode="popLayout">
                  {timelineGroups.map((group, index) => (
                    <TimelineNode
                      key={group.id}
                      group={group}
                      index={index}
                      isSegmentsLoading={isSegmentsLoading}
                      onDownload={onDownload}
                      onPlay={onPlay}
                      onOpenExternal={onOpenExternal}
                    />
                  ))}
                </AnimatePresence>
              </div>
            </div>
          )}
        </CardContent>
      </Card>
    </motion.div>
  );
}
