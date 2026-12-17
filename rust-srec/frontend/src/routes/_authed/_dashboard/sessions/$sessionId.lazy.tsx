import React, {
  useCallback,
  useMemo,
  useState,
  useEffect,
  useRef,
  Suspense,
} from 'react';
import { createLazyFileRoute } from '@tanstack/react-router';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import {
  getSession,
  getSessionDanmuStatistics,
  listSessionSegments,
} from '@/server/functions/sessions';
import {
  listPipelines,
  listPipelineOutputs,
} from '@/server/functions/pipeline';
import { Badge } from '@/components/ui/badge';
import { Skeleton } from '@/components/ui/skeleton';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Tabs, TabsList, TabsTrigger, TabsContent } from '@/components/ui/tabs';

import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Flame } from 'lucide-react';
import { toast } from 'sonner';
import { formatDate } from '@/lib/datetime';
import { formatTimecode } from '@/lib/format';
import { getMediaDownloadUrl, getMediaUrl, isSameOriginUrl } from '@/lib/url';
import { cn } from '@/lib/utils';
import { isLocalDesktopBackend } from '@/desktop/desktop-auth';
import { openDesktopExternalUrl } from '@/desktop/desktop-settings';
import { isDesktopBuild } from '@/utils/desktop';
import {
  isTauriRuntime,
  openRecordingInPlayer,
  revealItemInDir,
} from '@/utils/tauri';
import { findDanmuOutput, resolvePlayerMediaType } from '@/lib/media';
import { resolvePlaybackTarget } from '@/lib/session-playback';
import { errorMessage, isNotFoundError } from '@/lib/api-error';
import type { MediaOutput } from '@/api/schemas/system';
import type { SessionSegment } from '@/api/schemas/session';
import { SessionHeader } from '@/components/sessions/session-header';
import { OverviewTab } from '@/components/sessions/overview-tab';
import { RecordingsTab } from '@/components/sessions/recordings-tab';
import { JobsTab } from '@/components/sessions/jobs-tab';
import { SessionPipelineNotes } from '@/components/sessions/session-pipeline-notes';
import { DanmuViewer } from '@/components/danmu/danmu-viewer';
import type { PlayerSeekRequest } from '@/components/player/use-player-playback';

import { TimelineTab } from '@/components/sessions/timeline-tab';
import {
  AmbientBackground,
  DetailLoadError,
} from '@/components/shared/detail-page';

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/sessions/$sessionId',
)({
  component: SessionDetailPage,
});

const PlayerCard = React.lazy(() =>
  import('@/components/player/player-card').then((module) => ({
    default: module.PlayerCard,
  })),
);

const SESSION_TIMELINE_PAGE_SIZE = 100;

/** How often a session that is still recording is re-read. */
const LIVE_SESSION_POLL_MS = 30_000;

/**
 * How often a recording session's segments and outputs are re-read. Each
 * finished segment is announced over the live-updates socket, which re-reads
 * them within half a minute, so this only covers a socket that was down at
 * the time.
 */
const LIVE_SESSION_FALLBACK_POLL_MS = 120_000;

// Stable fallbacks so the timeline memo doesn't rebuild while a query has no data.
const NO_OUTPUTS: Awaited<ReturnType<typeof listAllSessionOutputs>> = [];
const NO_SEGMENTS: Awaited<ReturnType<typeof listAllSessionSegments>> = [];

/**
 * Ask the browser to save `href` without leaving the page. `filename` only
 * applies to a same-origin URL; elsewhere the response's own
 * `Content-Disposition` names the file.
 */
function saveAs(href: string, filename: string) {
  const anchor = document.createElement('a');
  anchor.href = href;
  anchor.download = filename;
  anchor.rel = 'noopener';
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
}

async function listAllSessionOutputs(
  sessionId: string,
): Promise<MediaOutput[]> {
  const outputs: MediaOutput[] = [];
  let offset = 0;
  let total = 0;

  do {
    const page = await listPipelineOutputs({
      data: {
        session_id: sessionId,
        limit: SESSION_TIMELINE_PAGE_SIZE,
        offset,
      },
    });
    outputs.push(...page.items);
    total = page.total;
    offset += page.items.length;
    if (page.items.length === 0) break;
  } while (offset < total);

  return outputs;
}

async function listAllSessionSegments(
  sessionId: string,
): Promise<SessionSegment[]> {
  const segments: SessionSegment[] = [];
  let offset = 0;

  while (true) {
    const page = await listSessionSegments({
      data: {
        session_id: sessionId,
        limit: SESSION_TIMELINE_PAGE_SIZE,
        offset,
      },
    });
    segments.push(...page.items);
    if (page.items.length < page.limit) break;
    offset += page.items.length;
  }

  return segments;
}

function SessionDetailPage() {
  const { sessionId } = Route.useParams();
  const { user } = Route.useRouteContext();
  const [playingTarget, setPlayingTarget] = useState<{
    output: MediaOutput;
    initialSeekSecs?: number;
    seekRequest?: PlayerSeekRequest | null;
    activeHighlightPeakTs?: number;
  } | null>(null);
  const seekRequestIdRef = useRef(0);
  const playingOutput = playingTarget?.output ?? null;
  const handlePlay = useCallback(
    (output: MediaOutput) => setPlayingTarget({ output }),
    [],
  );

  const {
    data: session,
    isLoading: isSessionLoading,
    isError,
    error,
  } = useQuery({
    queryKey: queryKeys.sessions.detail(sessionId),
    queryFn: () => getSession({ data: sessionId }),
    // A recording session gains duration, size and finally its end time
    // while it is open; the page follows it until it ends.
    refetchInterval: (query) =>
      query.state.data && !query.state.data.end_time
        ? LIVE_SESSION_POLL_MS
        : false,
  });

  // While the session is still live, the backend upserts an in-progress
  // statistics snapshot every 60s (CollectionRunner's persist tick), so poll
  // at the same cadence. Also recovers from the initial 404 emitted before
  // the first snapshot lands.
  const isSessionLive = Boolean(session) && !session?.end_time;
  const queryClient = useQueryClient();
  const danmuStatsQuery = useQuery({
    queryKey: queryKeys.sessions.danmuStatistics(sessionId),
    queryFn: () => getSessionDanmuStatistics({ data: sessionId }),
    enabled: Boolean(sessionId),
    staleTime: 30000,
    retry: 1,
    refetchInterval: isSessionLive ? 60_000 : false,
  });

  const isDanmuStatsUnavailable = isNotFoundError(danmuStatsQuery.error);

  const { data: outputsData, isLoading: isOutputsLoading } = useQuery({
    queryKey: queryKeys.pipeline.outputs.forSession(sessionId),
    queryFn: () => listAllSessionOutputs(sessionId),
    refetchInterval: isSessionLive ? LIVE_SESSION_FALLBACK_POLL_MS : false,
  });

  const { data: segmentsData, isLoading: isSegmentsLoading } = useQuery({
    queryKey: queryKeys.sessions.segments(sessionId),
    queryFn: () => listAllSessionSegments(sessionId),
    enabled: Boolean(sessionId),
    refetchInterval: isSessionLive ? LIVE_SESSION_FALLBACK_POLL_MS : false,
  });

  // Turning the polls off does not fetch again, so the last reads predate the
  // session's final segment, outputs and statistics. Read them once more when
  // a session watched while live ends.
  const sawLiveSessionRef = useRef(false);
  useEffect(() => {
    if (isSessionLive) {
      sawLiveSessionRef.current = true;
      return;
    }
    if (!session || !sawLiveSessionRef.current) return;
    sawLiveSessionRef.current = false;
    for (const queryKey of [
      queryKeys.sessions.segments(sessionId),
      queryKeys.sessions.danmuStatistics(sessionId),
      queryKeys.pipeline.outputs.forSession(sessionId),
    ]) {
      void queryClient.invalidateQueries({ queryKey });
    }
  }, [isSessionLive, session, sessionId, queryClient]);

  const { data: dagsData, isLoading: isDagsLoading } = useQuery({
    queryKey: queryKeys.pipeline.dags.list({ session_id: sessionId }),
    queryFn: () => listPipelines({ data: { session_id: sessionId } }),
    // Follows unfinished workflows closely. New ones keep appearing while the
    // session records and after it ends (the session's final workflows start
    // only once the others finish), so the list is also re-read slowly.
    refetchInterval: (query) =>
      query.state.data?.dags.some(
        (dag) => dag.status === 'PENDING' || dag.status === 'PROCESSING',
      )
        ? 5_000
        : 30_000,
  });

  const outputs = outputsData ?? NO_OUTPUTS;
  const playingDanmu =
    playingOutput && playingOutput.format === 'VIDEO'
      ? findDanmuOutput(playingOutput, outputs)
      : undefined;
  const playingDanmuUrl = playingDanmu
    ? getMediaUrl(
        `/api/media/${playingDanmu.id}/content`,
        user?.token?.access_token,
      ) || undefined
    : undefined;
  const dags = dagsData?.dags || [];
  const segments = segmentsData ?? NO_SEGMENTS;

  const { i18n } = useLingui();
  const accessToken = user?.token?.access_token;

  // With the built-in local backend the recording is already on this machine,
  // so it is pointed at in the file manager rather than copied anywhere.
  //
  // On the web the browser does the transfer: `getMediaDownloadUrl` yields a URL
  // the anchor below streams straight to disk, and the media token travels in
  // its query string — the backend accepts it there, so no Authorization header
  // is involved.
  // Stable across renders so the memoised rows of a long recordings list are
  // not all redrawn whenever the page polls.
  const handleDownload = useCallback(
    (output: MediaOutput) => {
      const filename = output.file_path.split(/[/\\]/).pop() || 'video';

      if (isLocalDesktopBackend()) {
        revealItemInDir(output.file_path).catch((error: unknown) => {
          const message =
            error instanceof Error ? error.message : String(error);
          toast.error(i18n._(msg`Could not show the file: ${message}`));
        });
        return;
      }

      const url = getMediaDownloadUrl(output.id, accessToken);
      if (!url) {
        toast.error(i18n._(msg`Invalid download URL`));
        return;
      }

      // A remote server is cross-origin to the desktop webview, where the
      // navigation below would replace the app window, so the system browser
      // downloads the file instead.
      if (isDesktopBuild() && isTauriRuntime()) {
        openDesktopExternalUrl(url).catch((error: unknown) => {
          toast.error(
            errorMessage(error, i18n._(msg`Failed to open the download link`)),
          );
        });
        return;
      }

      if (isSameOriginUrl(url)) {
        saveAs(url, filename);
        toast.success(i18n._(msg`Download started`));
        return;
      }

      // Cross-origin the anchor's `download` attribute is ignored, so the click
      // is a top-level navigation: the attachment header makes the browser save
      // the reply, but an error reply (expired token, file gone) would replace
      // the page with its JSON body. A HEAD request settles that first.
      toast.promise(
        async () => {
          const response = await fetch(url, { method: 'HEAD' });
          if (!response.ok) {
            throw new Error(`${response.status} ${response.statusText}`);
          }
          saveAs(url, filename);
        },
        {
          loading: i18n._(msg`Preparing download...`),
          success: i18n._(msg`Download started`),
          error: (error: Error) =>
            i18n._(msg`Download failed: ${error.message}`),
        },
      );
    },
    [i18n, accessToken],
  );

  const handleOpenExternal = useCallback(
    (output: MediaOutput) => {
      openRecordingInPlayer(output.id).catch((error: unknown) => {
        const message = error instanceof Error ? error.message : String(error);
        toast.error(i18n._(msg`Could not open the file: ${message}`));
      });
    },
    [i18n],
  );

  const sessionStartMs = useMemo(() => {
    const fromSession = session?.start_time
      ? Date.parse(session.start_time)
      : NaN;
    if (Number.isFinite(fromSession)) return fromSession;
    const fromStats = danmuStatsQuery.data?.start_time
      ? Date.parse(danmuStatsQuery.data.start_time)
      : NaN;
    return Number.isFinite(fromStats) ? fromStats : null;
  }, [session?.start_time, danmuStatsQuery.data?.start_time]);

  const seekableHighlights = useMemo(() => {
    const highlights = danmuStatsQuery.data?.highlights;
    if (!session || !highlights || highlights.length === 0) return [];
    return [...highlights]
      .sort((a, b) => a.peak_ts - b.peak_ts || a.start_ts - b.start_ts)
      .filter(
        (highlight) =>
          resolvePlaybackTarget(
            highlight.peak_ts,
            session,
            outputs,
            segments,
          ) !== null,
      );
  }, [danmuStatsQuery.data?.highlights, session, outputs, segments]);

  const canSeekToTimestamp = useCallback(
    (timestampMs: number) =>
      session
        ? resolvePlaybackTarget(timestampMs, session, outputs, segments) !==
          null
        : false,
    [session, outputs, segments],
  );

  const handleSeekToTimestamp = useCallback(
    (timestampMs: number) => {
      if (!session) return;
      const target = resolvePlaybackTarget(
        timestampMs,
        session,
        outputs,
        segments,
      );
      if (!target) return;
      const nextSeekId = seekRequestIdRef.current + 1;
      seekRequestIdRef.current = nextSeekId;
      setPlayingTarget((current) => {
        if (current && current.output.id === target.output.id) {
          return {
            output: current.output,
            initialSeekSecs: current.initialSeekSecs,
            seekRequest: { timeSecs: target.seekSecs, id: nextSeekId },
            activeHighlightPeakTs: timestampMs,
          };
        }
        return {
          output: target.output,
          initialSeekSecs: target.seekSecs,
          seekRequest: null,
          activeHighlightPeakTs: timestampMs,
        };
      });
    },
    [session, outputs, segments],
  );

  if (isSessionLoading) {
    return (
      // Mirrors the overview tab, whose columns follow its own width.
      <div className="@container min-h-screen w-full px-4 py-6 pb-32 md:px-12 lg:px-16 xl:px-24 space-y-8 bg-background">
        <div className="flex flex-col md:flex-row items-center gap-6">
          <Skeleton className="h-16 w-16 rounded-xl" />
          <div className="space-y-2">
            <Skeleton className="h-8 w-64" />
            <Skeleton className="h-4 w-32" />
          </div>
        </div>
        <Skeleton className="h-12 w-full max-w-md rounded-full" />
        <Skeleton className="h-40 rounded-xl md:rounded-2xl" />
        <div className="grid grid-cols-1 @4xl:grid-cols-3 gap-8">
          <Skeleton className="aspect-video w-full @4xl:col-span-2 rounded-xl md:rounded-2xl" />
          <Skeleton className="h-100 rounded-xl md:rounded-2xl" />
        </div>
      </div>
    );
  }

  if (isError || !session) {
    return (
      <DetailLoadError
        title={<Trans>Error Loading Session</Trans>}
        error={error}
        notFound={<Trans>Session not found</Trans>}
        back={{ to: '/sessions', label: <Trans>Back to Sessions</Trans> }}
      />
    );
  }

  const isDanmuXml = playingOutput?.format === 'DANMU_XML';
  const showHighlightStrip = Boolean(
    playingOutput && !isDanmuXml && seekableHighlights.length > 0,
  );

  return (
    <div className="relative min-h-screen bg-background overflow-hidden selection:bg-primary/20">
      <AmbientBackground />

      <div className="relative z-10 w-full px-4 py-6 pb-32 md:px-12 lg:px-16 xl:px-24">
        <SessionHeader session={session} />
        <SessionPipelineNotes notes={session.pipeline_notes} />

        <Tabs defaultValue="overview" className="space-y-6 md:space-y-8">
          <div className="flex items-center justify-between -mx-4 px-4 md:mx-0 md:px-0 overflow-x-auto scrollbar-hide">
            <TabsList className="bg-secondary/50 backdrop-blur-sm border border-border/10 p-1 h-11 md:h-12 rounded-full gap-1 md:gap-2 min-w-max flex-nowrap">
              <TabsTrigger
                value="overview"
                className="rounded-full px-4 md:px-6 h-8 md:h-9 transition-all data-[state=active]:bg-background data-[state=active]:text-primary data-[state=active]:shadow-sm hover:text-foreground/80"
              >
                <Trans>Overview</Trans>
              </TabsTrigger>
              <TabsTrigger
                value="timeline"
                className="rounded-full px-4 md:px-6 h-8 md:h-9 transition-all data-[state=active]:bg-background data-[state=active]:text-primary data-[state=active]:shadow-sm hover:text-foreground/80 gap-2"
              >
                <Trans>Timeline</Trans>
                <Badge
                  variant="secondary"
                  className="rounded-full px-1.5 h-5 text-[10px] min-w-5 justify-center bg-muted/50 data-[state=active]:bg-primary/10 data-[state=active]:text-primary"
                >
                  {(session.titles?.length ?? 0) +
                    (session.events?.length ?? 0)}
                </Badge>
              </TabsTrigger>
              <TabsTrigger
                value="recordings"
                className="rounded-full px-4 md:px-6 h-8 md:h-9 transition-all data-[state=active]:bg-background data-[state=active]:text-primary data-[state=active]:shadow-sm hover:text-foreground/80 gap-2"
              >
                <Trans>Recordings</Trans>
                <Badge
                  variant="secondary"
                  className="rounded-full px-1.5 h-5 text-[10px] min-w-5 justify-center bg-muted/50 data-[state=active]:bg-primary/10 data-[state=active]:text-primary"
                >
                  {outputs.length}
                </Badge>
              </TabsTrigger>
              <TabsTrigger
                value="jobs"
                className="rounded-full px-4 md:px-6 h-8 md:h-9 transition-all data-[state=active]:bg-background data-[state=active]:text-primary data-[state=active]:shadow-sm hover:text-foreground/80 gap-2"
              >
                <Trans>Jobs</Trans>
                <Badge
                  variant="secondary"
                  className="rounded-full px-1.5 h-5 text-[10px] min-w-5 justify-center bg-muted/50 data-[state=active]:bg-primary/10 data-[state=active]:text-primary"
                >
                  {dags.length}
                </Badge>
              </TabsTrigger>
            </TabsList>
          </div>

          <TabsContent
            value="overview"
            className="mt-6 focus-visible:outline-none"
          >
            <OverviewTab
              session={session}
              outputs={outputs}
              onPlay={handlePlay}
              onSeekToTimestamp={handleSeekToTimestamp}
              canSeekToTimestamp={canSeekToTimestamp}
              token={user?.token?.access_token}
              danmuStats={danmuStatsQuery.data}
              isDanmuStatsLoading={danmuStatsQuery.isLoading}
              isDanmuStatsError={danmuStatsQuery.isError}
              isDanmuStatsUnavailable={isDanmuStatsUnavailable}
              onRetryDanmuStats={() => {
                void danmuStatsQuery.refetch();
              }}
            />
          </TabsContent>

          <TabsContent
            value="timeline"
            className="mt-6 focus-visible:outline-none"
          >
            <TimelineTab session={session} />
          </TabsContent>

          <TabsContent
            value="recordings"
            className="mt-6 focus-visible:outline-none"
          >
            <RecordingsTab
              isLoading={isOutputsLoading || isSegmentsLoading}
              outputs={outputs}
              segments={segments}
              isSegmentsLoading={isSegmentsLoading}
              onDownload={handleDownload}
              onPlay={handlePlay}
              onOpenExternal={
                isLocalDesktopBackend() ? handleOpenExternal : undefined
              }
            />
          </TabsContent>

          <TabsContent value="jobs" className="mt-6 focus-visible:outline-none">
            <JobsTab isLoading={isDagsLoading} dags={dags} />
          </TabsContent>
        </Tabs>
      </div>

      <Dialog
        open={!!playingTarget}
        onOpenChange={(open) => !open && setPlayingTarget(null)}
      >
        <DialogContent
          showCloseButton={isDanmuXml}
          className={
            isDanmuXml
              ? 'w-[95vw] sm:max-w-5xl p-0 overflow-hidden bg-transparent border-0 shadow-none focus:outline-none'
              : showHighlightStrip
                ? 'w-[95vw] max-w-[95vw] sm:max-w-[min(94vw,72rem,calc((92dvh-6.75rem)*16/9))] max-h-[92dvh] p-0 gap-0 overflow-x-hidden overflow-y-auto bg-card border-border/50'
                : 'w-[95vw] max-w-[95vw] sm:max-w-[min(94vw,72rem,calc((92dvh-3.75rem)*16/9))] max-h-[92dvh] p-0 gap-0 overflow-x-hidden overflow-y-auto bg-card border-border/50'
          }
        >
          <DialogHeader className="sr-only">
            <DialogTitle>
              <Trans>Media Player</Trans>
            </DialogTitle>
            <DialogDescription>
              {playingOutput?.file_path.split(/[/\\]/).pop()}
            </DialogDescription>
          </DialogHeader>
          <div
            className={
              isDanmuXml
                ? 'w-full flex items-center justify-center'
                : 'flex min-w-0 w-full flex-col'
            }
          >
            {playingOutput &&
              (isDanmuXml ? (
                <DanmuViewer
                  url={
                    getMediaUrl(
                      `/api/media/${playingOutput.id}/content`,
                      user?.token?.access_token,
                    ) || ''
                  }
                  title={
                    playingOutput.file_path.split(/[/\\]/).pop() ??
                    playingOutput.file_path
                  }
                />
              ) : (
                <>
                  <Suspense
                    fallback={
                      <div className="aspect-video w-full flex items-center justify-center bg-black">
                        <div className="h-8 w-8 animate-spin rounded-full border-2 border-primary border-t-transparent" />
                      </div>
                    }
                  >
                    <PlayerCard
                      key={playingOutput.id}
                      url={
                        getMediaUrl(
                          `/api/media/${playingOutput.id}/content`,
                          user?.token?.access_token,
                        ) || ''
                      }
                      title={
                        playingOutput.file_path.split(/[/\\]/).pop() ??
                        playingOutput.file_path
                      }
                      mediaType={resolvePlayerMediaType(
                        undefined,
                        playingOutput.file_path,
                      )}
                      isLive={false}
                      mediaDurationSecs={playingOutput.duration_secs}
                      mediaFileSizeBytes={playingOutput.file_size_bytes}
                      initialSeekSecs={playingTarget?.initialSeekSecs}
                      seekRequest={playingTarget?.seekRequest}
                      danmuUrl={playingDanmuUrl}
                      onRemove={() => setPlayingTarget(null)}
                      className="w-full h-auto border-0 rounded-none bg-card shadow-none"
                      contentClassName="min-h-0 flex-none aspect-video w-full"
                    />
                  </Suspense>
                  {showHighlightStrip && (
                    <div className="flex items-center gap-2 border-t border-border/50 bg-card px-3 py-2">
                      <span className="inline-flex shrink-0 items-center gap-1.5 text-xs font-medium text-muted-foreground">
                        <Flame className="h-3.5 w-3.5 text-amber-500" />
                        <Trans>Highlights</Trans>
                      </span>
                      <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto scrollbar-hide">
                        {seekableHighlights.map((highlight) => {
                          const timeLabel =
                            sessionStartMs !== null
                              ? `+${formatTimecode(
                                  Math.max(
                                    0,
                                    (highlight.peak_ts - sessionStartMs) / 1000,
                                  ),
                                  { alwaysShowHours: true },
                                )}`
                              : formatDate(
                                  i18n.locale,
                                  new Date(highlight.peak_ts),
                                  {
                                    hour: '2-digit',
                                    minute: '2-digit',
                                  },
                                );
                          const preview =
                            highlight.top_phrases.length > 0
                              ? highlight.top_phrases
                                  .slice(0, 2)
                                  .map((phrase) => phrase.text)
                                  .join(' · ')
                              : highlight.sample_messages[0];
                          const isActive =
                            playingTarget?.activeHighlightPeakTs ===
                            highlight.peak_ts;
                          return (
                            <button
                              key={`${highlight.start_ts}-${highlight.peak_ts}`}
                              type="button"
                              onClick={() =>
                                handleSeekToTimestamp(highlight.peak_ts)
                              }
                              aria-current={isActive ? 'true' : undefined}
                              aria-label={i18n._(msg`Play from ${timeLabel}`)}
                              title={
                                preview
                                  ? `${timeLabel} · ${preview}`
                                  : timeLabel
                              }
                              className={cn(
                                'inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                                isActive
                                  ? 'border-primary/60 bg-primary/15 text-foreground'
                                  : 'border-border/60 bg-muted/40 text-foreground/85 hover:border-border hover:bg-muted',
                              )}
                            >
                              <span
                                className="h-1.5 w-1.5 shrink-0 rounded-full"
                                style={{
                                  backgroundColor:
                                    highlight.kind === 'chat'
                                      ? 'var(--chart-3)'
                                      : 'var(--chart-4)',
                                }}
                              />
                              <span className="font-mono font-medium tabular-nums">
                                {timeLabel}
                              </span>
                              {preview && (
                                <span
                                  className={cn(
                                    'max-w-[10rem] truncate',
                                    isActive
                                      ? 'text-foreground/90'
                                      : 'text-muted-foreground',
                                  )}
                                >
                                  {preview}
                                </span>
                              )}
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </>
              ))}
          </div>
        </DialogContent>
      </Dialog>
    </div>
  );
}
