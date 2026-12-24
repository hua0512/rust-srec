import { createLazyFileRoute, useNavigate } from '@tanstack/react-router';
import React, {
  useState,
  useEffect,
  useRef,
  Suspense,
  useCallback,
} from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import {
  createDirectDownload,
  parseUrl,
  parseUrlBatch,
} from '@/server/functions';
import { renewPlayback } from '@/server/functions/parse';
import { invalidateDirectDownloadQueries } from '@/api/direct-downloads';
import type { DirectStreamFormat, ParseUrlResponse } from '@/api/schemas';
import { errorMessage } from '@/lib/api-error';
import { mergeHeadersCaseInsensitive } from '@/lib/direct-download-headers';
import { normalizeStreamerUrl } from '@/lib/url';
import { resolveStreamUrl } from '@/components/player/resolve-stream';
import { UrlInputForm } from '@/components/player/url-input-form';
import { Button } from '@/components/ui/button';
import {
  StreamInfoCard,
  type StreamOption,
} from '@/components/player/stream-info-card';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Maximize2, Minimize2, Video, Plus, Loader2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg, plural } from '@lingui/core/macro';
import { toast } from 'sonner';
import { motion, AnimatePresence } from 'motion/react';
import { cn } from '@/lib/utils';
import type { BatchFailure } from '@/components/shared/batch-failure-list';
import { AmbientBackground } from '@/components/shared/detail-page';
import { CreateFab } from '@/components/shared/page-actions';
import {
  selectInitialStream,
  renewalNeedsNewParse,
  selectRefreshedStream,
} from '@/components/player/stream-source';

/** A managed parse's playback, or the media info of an unmanaged one. */
const parsedMedia = (response: ParseUrlResponse) =>
  response.playback ?? response.media_info;

// Lazy loaded PlayerCard
const PlayerCard = React.lazy(() =>
  import('@/components/player/player-card').then((module) => ({
    default: module.PlayerCard,
  })),
);

export const Route = createLazyFileRoute('/_authed/_dashboard/player/')({
  component: PlayerPage,
});

/**
 * What Escape closes before it leaves immersive mode: an open dialog, popover,
 * menu or select, or a player that fills the window. The mobile sidebar's
 * drawer is a dialog that stays in the page while closed.
 */
const ESCAPE_LAYERS =
  '[role="dialog"]:not([data-drawer="closed"]), [role="menu"], [role="listbox"], .art-fullscreen-web';

/** Failed URLs named in a toast. */
const TOASTED_FAILURES = 3;

interface PlayerInstance {
  id: string;
  currentStream: StreamOption;
  title: string;
  headers?: Record<string, string>;
  /** Custom headers entered by the user (excluding Cookie), kept for source refresh. */
  customHeaders?: Record<string, string>;
  /** Optional explicit direct format hint, kept for source refresh. */
  format?: DirectStreamFormat;
  /** The explicitly selected account, reused when the source is parsed again. */
  credentialId?: string;
  response: ParseUrlResponse;
  muted: boolean;
  volume: number;
}

/** What a parse was asked with, kept so the source can be parsed again. */
interface ParseRequest {
  cookies?: string;
  credential_id?: string;
  headers?: Record<string, string>;
  format?: DirectStreamFormat;
}

function makePlayer(
  id: string,
  title: string,
  request: ParseRequest,
  response: ParseUrlResponse,
  currentStream: StreamOption,
): PlayerInstance {
  const mergedHeaders = mergeHeadersCaseInsensitive(
    request.headers,
    request.cookies ? { Cookie: request.cookies } : undefined,
  );
  return {
    id,
    currentStream,
    title,
    headers: mergedHeaders,
    customHeaders: request.headers,
    format: request.format,
    credentialId: request.credential_id,
    response,
    muted: false,
    volume: 0.5,
  };
}

function PlayerPage() {
  const { i18n } = useLingui();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [players, setPlayers] = useState<PlayerInstance[]>([]);
  const [isImmersive, setIsImmersive] = useState(false);
  const [isAddStreamOpen, setIsAddStreamOpen] = useState(false);
  const [downloadingPlayerId, setDownloadingPlayerId] = useState<string | null>(
    null,
  );

  const { url } = Route.useSearch();
  const autoPlayProcessed = useRef<string | null>(null);

  useEffect(() => {
    if (!isImmersive) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || document.querySelector(ESCAPE_LAYERS)) {
        return;
      }
      setIsImmersive(false);
    };
    // In the capture phase, before the layer's own handler has closed it.
    window.addEventListener('keydown', handleKeyDown, true);
    return () => window.removeEventListener('keydown', handleKeyDown, true);
  }, [isImmersive]);

  const parseSingleMutation = useMutation({
    mutationFn: (data: ParseRequest & { url: string }) => parseUrl({ data }),
    onSuccess: (response, variables) => {
      if (players.some((p) => p.title === variables.url)) {
        toast.warning(i18n._(msg`This stream is already active`));
        return;
      }

      if (response.success && parsedMedia(response)) {
        const firstStream = selectInitialStream(parsedMedia(response));
        if (firstStream) {
          const newPlayer = makePlayer(
            Date.now().toString(),
            variables.url,
            variables,
            response,
            firstStream,
          );
          setPlayers((prev) => [...prev, newPlayer]);
          toast.success(i18n._(msg`Stream parsed successfully`));
        } else {
          toast.error(i18n._(msg`No playable stream found in response`));
        }
      } else {
        toast.error(response.error || i18n._(msg`Failed to parse URL`));
      }
    },
    onError: (error) => {
      toast.error(
        i18n._(
          msg`Parse error: ${error instanceof Error ? error.message : i18n._(msg`Unknown error`)}`,
        ),
      );
    },
  });

  const parseBatchMutation = useMutation({
    mutationFn: (data: ParseRequest & { urls: string[] }) => {
      const requests = data.urls.map((url) => ({
        url,
        cookies: data.cookies,
        credential_id: data.credential_id,
        headers: data.headers,
        format: data.format,
      }));
      return parseUrlBatch({ data: requests });
    },
    onError: (error) => {
      toast.error(
        i18n._(
          msg`Batch parse error: ${error instanceof Error ? error.message : i18n._(msg`Unknown error`)}`,
        ),
      );
    },
  });

  /** Adds what a batch parse found and returns the URLs that failed. */
  const addBatch = (
    responses: ParseUrlResponse[],
    request: ParseRequest & { urls: string[] },
  ): BatchFailure[] => {
    const newPlayers: PlayerInstance[] = [];
    const failures: BatchFailure[] = [];
    let skippedCount = 0;

    request.urls.forEach((url, index) => {
      // Check for duplicates in existing players or current batch
      if (
        players.some((p) => p.title === url) ||
        newPlayers.some((p) => p.title === url)
      ) {
        skippedCount++;
        return;
      }

      const response = responses[index];
      const media = response?.success ? parsedMedia(response) : undefined;
      const firstStream = media ? selectInitialStream(media) : undefined;
      if (firstStream) {
        newPlayers.push(
          makePlayer(
            `${Date.now()}-${index}`,
            url,
            request,
            response,
            firstStream,
          ),
        );
      } else {
        failures.push({
          url,
          error:
            response?.error ||
            i18n._(
              media
                ? msg`No playable stream found in response`
                : msg`Failed to parse URL`,
            ),
        });
      }
    });

    if (newPlayers.length > 0) {
      setPlayers((prev) => [...prev, ...newPlayers]);
      toast.success(
        i18n._(msg`${newPlayers.length} stream(s) added successfully`),
      );
    }
    if (skippedCount > 0) {
      toast.warning(i18n._(msg`Skipped ${skippedCount} duplicate stream(s)`));
    }
    if (failures.length > 0) {
      toast.error(
        i18n._(
          msg`${plural(failures.length, {
            one: '# URL could not be added',
            other: '# URLs could not be added',
          })}`,
        ),
        {
          // The form lists them all, unless it was closed in the meantime.
          description: failures
            .slice(0, TOASTED_FAILURES)
            .map((failure) => failure.url)
            .join('\n'),
          descriptionClassName: 'whitespace-pre-line break-all',
        },
      );
    }
    return failures;
  };

  const handleSubmitBatch = async (
    request: ParseRequest & { urls: string[] },
  ) => {
    try {
      const responses = await parseBatchMutation.mutateAsync(request);
      const failures = addBatch(responses, request);
      if (failures.length === 0) setIsAddStreamOpen(false);
      return failures;
    } catch {
      return null;
    }
  };

  // Auto-play from URL parameter
  const parseSingle = parseSingleMutation.mutate;
  useEffect(() => {
    const normalized = url ? normalizeStreamerUrl(url) : '';
    if (
      normalized &&
      !players.some((p) => p.title === normalized) &&
      autoPlayProcessed.current !== normalized
    ) {
      autoPlayProcessed.current = normalized;
      parseSingle({ url: normalized });
    }
  }, [url, players, parseSingle]);

  const handleRemovePlayer = useCallback((id: string) => {
    setPlayers((prev) => prev.filter((p) => p.id !== id));
  }, []);

  const handleStreamChange = useCallback(
    (playerId: string, stream: StreamOption) => {
      setPlayers((prev) =>
        prev.map((p) =>
          p.id === playerId ? { ...p, currentStream: stream } : p,
        ),
      );
    },
    [],
  );

  const handleRefreshSource = async (player: PlayerInstance) => {
    const parseAgain = () =>
      parseUrl({
        data: {
          url: player.title,
          cookies: player.headers?.Cookie,
          headers: player.customHeaders,
          format: player.format,
          credential_id: player.credentialId,
        },
      });
    const response = player.response.playback
      ? await renewPlayback({ data: player.response.playback.handle }).catch(
          (error: unknown) => {
            if (renewalNeedsNewParse(error)) return parseAgain();
            throw error;
          },
        )
      : await parseAgain();
    if (
      !response.success ||
      !selectRefreshedStream(parsedMedia(response), player.currentStream)
    ) {
      throw new Error('Stream refresh failed');
    }
    setPlayers((current) =>
      current.map((item) => {
        if (item.id !== player.id) return item;
        const currentStream = selectRefreshedStream(
          parsedMedia(response),
          item.currentStream,
        );
        return currentStream ? { ...item, response, currentStream } : item;
      }),
    );
  };

  const directDownloadMutation = useMutation({
    mutationFn: async (player: PlayerInstance) => {
      const mergedHeaders = mergeHeadersCaseInsensitive(
        player.currentStream.headers,
        player.headers,
      );
      const streamFormat = player.currentStream.format?.toLowerCase();
      const directFormat: DirectStreamFormat =
        streamFormat === 'flv'
          ? 'flv'
          : streamFormat === 'hls'
            ? 'hls'
            : (player.format ?? 'auto');
      const displayTitle =
        typeof player.response.media_info?.title === 'string' &&
        player.response.media_info.title.trim()
          ? player.response.media_info.title.trim()
          : undefined;
      const url = player.currentStream.data
        ? await resolveStreamUrl({
            sourceUrl: player.title,
            streamData: player.currentStream.data,
            headers: mergedHeaders,
          })
        : player.currentStream.url;
      return createDirectDownload({
        data: {
          url,
          name: displayTitle,
          format: directFormat,
          headers: mergedHeaders,
        },
      });
    },
    onMutate: (player) => setDownloadingPlayerId(player.id),
    onSuccess: () => {
      void invalidateDirectDownloadQueries(queryClient);
      toast.success(i18n._(msg`Download started`), {
        action: {
          label: i18n._(msg`View Downloads`),
          onClick: () => void navigate({ to: '/downloads' }),
        },
      });
    },
    onError: (err) => {
      toast.error(errorMessage(err, i18n._(msg`Failed to start download`)));
    },
    onSettled: () => setDownloadingPlayerId(null),
  });

  const handleMuteChange = useCallback((playerId: string, muted: boolean) => {
    setPlayers((prev) => {
      const player = prev.find((p) => p.id === playerId);
      if (player && player.muted === muted) return prev;
      return prev.map((p) => (p.id === playerId ? { ...p, muted } : p));
    });
  }, []);

  const handleVolumeChange = React.useCallback(
    (playerId: string, volume: number) => {
      setPlayers((prev) => {
        const player = prev.find((p) => p.id === playerId);
        if (player && Math.abs(player.volume - volume) < 0.01) return prev;
        return prev.map((p) => (p.id === playerId ? { ...p, volume } : p));
      });
    },
    [],
  );

  const isLoading =
    parseSingleMutation.isPending || parseBatchMutation.isPending;

  const playerGrid = (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ delay: 0.2 }}
      className={cn(
        isImmersive
          ? 'fixed inset-0 z-[100] bg-background/95 backdrop-blur-sm p-6 pt-20 overflow-y-auto grid gap-6 content-start'
          : 'grid gap-8',
        players.length === 1 ? 'grid-cols-1' : 'grid-cols-1 2xl:grid-cols-2',
      )}
    >
      {isImmersive && (
        <Button
          size="sm"
          variant="outline"
          className="fixed top-6 right-8 z-[200] shadow-md gap-2 ring-1 ring-foreground/10"
          onClick={() => setIsImmersive(false)}
        >
          <Minimize2 className="h-4 w-4" />
          <span className="sr-only sm:not-sr-only">
            <Trans>Exit Immersive</Trans>
          </span>
        </Button>
      )}
      {players.map((player, index) => (
        <motion.div
          key={player.id}
          initial={{ opacity: 0, scale: 0.95 }}
          animate={{ opacity: 1, scale: 1 }}
          transition={{ delay: index * 0.1 }}
          className="w-full"
        >
          <PlayerItem
            player={player}
            onRemove={() => handleRemovePlayer(player.id)}
            onRefreshSource={() => handleRefreshSource(player)}
            onDownload={
              !player.response.playback &&
              (player.currentStream.format?.toLowerCase() === 'flv' ||
                player.currentStream.format?.toLowerCase() === 'hls')
                ? () => directDownloadMutation.mutate(player)
                : undefined
            }
            downloading={downloadingPlayerId === player.id}
            onStreamSelect={(stream) => handleStreamChange(player.id, stream)}
            onMuteChange={(muted) => handleMuteChange(player.id, muted)}
            onVolumeChange={(volume) => handleVolumeChange(player.id, volume)}
          />
        </motion.div>
      ))}
    </motion.div>
  );

  return (
    <div className="relative overflow-x-hidden selection:bg-primary/20">
      <AmbientBackground />

      {/* The immersive grid covers the header and sidebar from inside this
          element, so it stays the same grid and its players keep playing. A
          z-index here would hold it below them. */}
      <div className={cn('relative w-full pb-20', !isImmersive && 'z-10')}>
        {/* Header */}
        <motion.div
          initial={{ opacity: 0, y: 20 }}
          animate={{ opacity: 1, y: 0 }}
          className="mb-12"
        >
          <div className="flex items-center justify-between mb-2">
            <div className="flex items-center gap-4">
              <div className="flex items-center justify-center w-16 h-16 rounded-2xl shadow-xl ring-1 ring-white/10 backdrop-blur-md bg-gradient-to-br from-primary/20 to-primary/5">
                <Video className="h-8 w-8 text-primary" />
              </div>
              <div>
                <h1 className="text-3xl font-bold tracking-tight">
                  <Trans>Stream Player</Trans>
                </h1>
                <p className="text-muted-foreground">
                  <Trans>Parse and play live streams</Trans>
                </p>
              </div>
            </div>
            {players.length > 0 && (
              <Button
                variant="outline"
                size="sm"
                className="gap-2 hidden sm:flex"
                onClick={() => setIsImmersive(!isImmersive)}
              >
                {isImmersive ? (
                  <>
                    <Minimize2 className="h-4 w-4" />
                    <Trans>Exit Immersive</Trans>
                  </>
                ) : (
                  <>
                    <Maximize2 className="h-4 w-4" />
                    <Trans>Immersive Mode</Trans>
                  </>
                )}
              </Button>
            )}
          </div>
        </motion.div>

        {/* Players Grid */}
        {players.length > 0 ? (
          playerGrid
        ) : isLoading ? (
          <motion.div
            key="loading"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            className="flex flex-col items-center justify-center min-h-[60vh] text-center space-y-6"
          >
            <div className="relative">
              <div className="absolute inset-0 bg-primary/20 blur-3xl rounded-full" />
              <div className="relative p-8 rounded-full bg-gradient-to-br from-background/80 to-background/40 backdrop-blur-xl border border-white/10 shadow-2xl ring-1 ring-white/5">
                <Loader2 className="h-20 w-20 text-primary/80 animate-spin" />
              </div>
            </div>
            <div className="space-y-2">
              <h3 className="text-3xl font-bold tracking-tight text-foreground/90">
                <Trans>Parsing Stream...</Trans>
              </h3>
              <p className="text-muted-foreground text-lg max-w-md mx-auto leading-relaxed">
                <Trans>Please wait while we resolve the stream URL.</Trans>
              </p>
            </div>
          </motion.div>
        ) : (
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            transition={{ delay: 0.2 }}
            className="flex flex-col items-center justify-center min-h-[60vh] text-center space-y-6"
          >
            <div className="relative">
              <div className="absolute inset-0 bg-primary/20 blur-3xl rounded-full" />
              <div className="relative p-8 rounded-full bg-gradient-to-br from-background/80 to-background/40 backdrop-blur-xl border border-white/10 shadow-2xl ring-1 ring-white/5">
                <Video className="h-20 w-20 text-primary/80" />
              </div>
            </div>
            <div className="space-y-2">
              <h3 className="text-3xl font-bold tracking-tight text-foreground/90">
                <Trans>Ready to Watch</Trans>
              </h3>
              <p className="text-muted-foreground text-lg max-w-md mx-auto leading-relaxed">
                <Trans>Add a stream to start your viewing session.</Trans>
              </p>
            </div>
            <Button
              size="lg"
              className="mt-8 gap-2 rounded-full h-12 px-8 text-base shadow-xl shadow-primary/20 hover:shadow-primary/30 transition-all duration-300 hover:scale-105"
              onClick={() => setIsAddStreamOpen(true)}
            >
              <Plus className="h-5 w-5" />
              <Trans>Add Stream</Trans>
            </Button>
          </motion.div>
        )}

        {/* FAB */}
        <AnimatePresence>
          {!isImmersive && players.length > 0 && (
            <CreateFab
              label={i18n._(msg`Add Stream`)}
              onClick={() => setIsAddStreamOpen(true)}
            />
          )}
        </AnimatePresence>

        {/* Add Stream Dialog */}
        <Dialog open={isAddStreamOpen} onOpenChange={setIsAddStreamOpen}>
          <DialogContent className="sm:max-w-lg max-h-[90vh] overflow-y-auto border-border/50 bg-background/80 backdrop-blur-xl duration-200">
            <DialogHeader>
              <DialogTitle>
                <Trans>Add Stream</Trans>
              </DialogTitle>
              <DialogDescription>
                <Trans>Enter a URL to parse and play a stream</Trans>
              </DialogDescription>
            </DialogHeader>
            <div className="mt-4">
              <UrlInputForm
                onSubmitSingle={(data) => {
                  parseSingleMutation.mutate(data);
                  setIsAddStreamOpen(false);
                }}
                onSubmitBatch={handleSubmitBatch}
                isLoading={isLoading}
              />
            </div>
          </DialogContent>
        </Dialog>
      </div>
    </div>
  );
}

interface PlayerItemProps {
  player: PlayerInstance;
  onRemove: () => void;
  onRefreshSource: () => Promise<void>;
  onDownload?: () => void;
  downloading?: boolean;
  onStreamSelect: (stream: StreamOption) => void;
  onMuteChange: (muted: boolean) => void;
  onVolumeChange: (volume: number) => void;
}

const PlayerItem = React.memo(function PlayerItem({
  player,
  onRemove,
  onRefreshSource,
  onDownload,
  downloading,
  onStreamSelect,
  onMuteChange,
  onVolumeChange,
}: PlayerItemProps) {
  const headers = React.useMemo(
    () =>
      mergeHeadersCaseInsensitive(player.currentStream.headers, player.headers),
    [player.currentStream.headers, player.headers],
  );

  return (
    <div className="w-full h-full min-h-[500px]">
      <Suspense
        fallback={
          <div className="w-full h-full min-h-[500px] flex items-center justify-center bg-muted/10 rounded-xl">
            <Loader2 className="h-8 w-8 animate-spin text-muted-foreground" />
          </div>
        }
      >
        <PlayerCard
          url={player.currentStream.url}
          title={
            player.response.playback?.title ??
            (typeof player.response.media_info?.title === 'string' &&
            player.response.media_info.title.trim()
              ? player.response.media_info.title
              : undefined)
          }
          sourceUrl={player.title}
          creator={
            player.response.playback?.artist ??
            (typeof player.response.media_info?.artist === 'string'
              ? player.response.media_info.artist
              : undefined)
          }
          quality={player.currentStream.quality}
          sourceDetails={player.currentStream}
          onRefreshSource={onRefreshSource}
          mediaType={player.currentStream.format}
          isLive={player.response.is_live}
          liveDanmuHandle={player.response.danmu_handle}
          headers={headers}
          streamData={player.currentStream.data}
          onDownload={onDownload}
          downloading={downloading}
          onRemove={onRemove}
          muted={player.muted}
          volume={player.volume}
          onMuteChange={onMuteChange}
          onVolumeChange={onVolumeChange}
          settingsContent={
            <StreamInfoCard
              mediaInfo={parsedMedia(player.response)}
              selectedStream={player.currentStream}
              onStreamSelect={onStreamSelect}
            />
          }
        />
      </Suspense>
    </div>
  );
});
