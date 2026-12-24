import { useCallback, useEffect, useRef, useState } from 'react';
import { resolvePlayerMediaType, type PlayerMediaType } from '@/lib/media';
import { ManagedStreamSchema } from '@/api/schemas/system';
import { isDesktopBuild } from '@/utils/desktop';
import { BASE_URL } from '@/utils/env';
import { streamProxyUrl, type StreamProxyTarget } from '@/lib/url';
import { cssColorToHex } from '@/lib/theme-css';
import { usePinnedSessionUrl } from '@/hooks/use-pinned-session-url';
import { getDesktopAccessToken } from '@/utils/session';
import { MpegtsPlaybackController } from './mpegts-playback';
import { resolveStreamUrl } from './resolve-stream';
import { hlsPlaybackConfig, type PlaybackPreset } from './playback-presets';
import {
  readPlaybackStatistics,
  type PlaybackStatistics,
} from './playback-statistics';
import {
  classifyPlaybackError,
  effectiveConnection,
  PlaybackConfigurationError,
  type ConnectionMode,
  type PlaybackError,
  type PlaybackStatus,
} from './playback-state';

type ArtplayerInstance = InstanceType<(typeof import('artplayer'))['default']>;
type ArtplayerOptions = ConstructorParameters<
  (typeof import('artplayer'))['default']
>[0];
type ArtplayerMediaType = NonNullable<ArtplayerOptions['type']>;
type HlsInstance = InstanceType<(typeof import('hls.js'))['default']>;

const FALLBACK_PLAYER_THEME = '#3b82f6';

function resolvePlayerThemeColor(): string {
  if (typeof document === 'undefined' || typeof window === 'undefined') {
    return FALLBACK_PLAYER_THEME;
  }
  const raw = window
    .getComputedStyle(document.documentElement)
    .getPropertyValue('--primary')
    .trim();
  if (!raw) return FALLBACK_PLAYER_THEME;
  return cssColorToHex(raw) ?? raw;
}

interface PlaybackSource {
  url: string;
  headers?: Record<string, string>;
  playback?: { handle: string; stream: number };
}

interface SourceRequest {
  url: string;
  headers?: Record<string, string>;
  title: string;
  streamData: unknown;
  reloadKey: number;
}

interface ResolvedSource {
  request: SourceRequest;
  source: PlaybackSource | null;
  error: PlaybackError | null;
}

interface UseResolvedSourceOptions {
  url: string;
  headers?: Record<string, string>;
  title?: string;
  streamData?: unknown;
  reloadKey: number;
}

export interface PlayerSeekRequest {
  /** Target playback offset in seconds (non-live only). */
  timeSecs: number;
  /** Monotonic request identifier so re-selecting the same timestamp re-seeks. */
  id: number;
}

export interface UsePlayerPlaybackOptions {
  playbackPreset?: PlaybackPreset;
  detailsEnabled?: boolean;
  connectionMode?: ConnectionMode;
  sourceUrl?: string;
  url: string;
  headers?: Record<string, string>;
  title?: string;
  streamData?: unknown;
  muted: boolean;
  volume: number;
  onVolumeChange?: (volume: number) => void;
  onMuteChange?: (muted: boolean) => void;
  defaultWebFullscreen: boolean;
  mediaType?: string;
  isLive: boolean;
  mediaDurationSecs?: number | null;
  mediaFileSizeBytes?: number;
  initialSeekSecs?: number;
  seekRequest?: PlayerSeekRequest | null;
}

export interface BuildPlaybackUrlOptions
  extends PlaybackSource, StreamProxyTarget {
  sourceUrl?: string;
  connectionMode?: ConnectionMode;
}

function clampSeekTarget(
  targetSecs: number,
  videoDuration: number,
  fallbackDurationSecs?: number | null,
): number {
  const durationSecs =
    Number.isFinite(videoDuration) && videoDuration > 0
      ? videoDuration
      : fallbackDurationSecs != null &&
          Number.isFinite(fallbackDurationSecs) &&
          fallbackDurationSecs > 0
        ? fallbackDurationSecs
        : null;
  if (durationSecs === null) return Math.max(0, targetSecs);
  return Math.min(Math.max(0, targetSecs), Math.max(0, durationSecs - 1));
}

function applySeekToPlayer(
  art: ArtplayerInstance,
  rawTarget: number,
  mediaDurationSecs?: number | null,
  allowZero = false,
): boolean {
  if (!Number.isFinite(rawTarget)) return false;
  if (allowZero ? rawTarget < 0 : rawTarget <= 0) return false;
  const clampedTarget = clampSeekTarget(
    rawTarget,
    art.video.duration,
    mediaDurationSecs,
  );
  if (!allowZero && clampedTarget <= 0) return false;

  if (Number.isFinite(art.video.duration) && art.video.duration > 0) {
    art.seek = clampedTarget;
    return true;
  }
  // Artplayer clamps `art.seek` to `[0, art.duration]`, where `art.duration` is
  // `0` when `video.duration` is `NaN` or `Infinity` (such as FLV/MPEG-TS
  // before MSE exposes a finite duration). Set `video.currentTime` directly
  // and emit `'seek'` so both `MpegtsPlaybackController` and `DanmuOverlay`
  // receive the target.
  art.video.currentTime = clampedTarget;
  art.emit('seek', clampedTarget, clampedTarget);
  return true;
}

function getArtplayerType(mediaType: PlayerMediaType): ArtplayerMediaType {
  switch (mediaType) {
    case 'hls':
      return 'm3u8';
    case 'flv':
      return 'flv';
    case 'mpegts':
      return 'mpegts';
    case 'mp4':
      return 'mp4';
    case 'mkv':
      return 'mkv';
    case 'audio':
      return 'mp3';
    case 'native':
    case 'auto':
      return 'auto';
    case 'dash':
      throw new PlaybackConfigurationError('unsupported');
  }
}

export function buildPlaybackUrl({
  url,
  headers,
  connectionMode = 'auto',
  sourceUrl,
  playback,
  ...target
}: BuildPlaybackUrlOptions): string {
  let query: URLSearchParams;
  if (playback) {
    // Account headers stay server-side behind the handle; only the media URL
    // travels with it.
    query = new URLSearchParams({
      url,
      playback_handle: playback.handle,
      stream: String(playback.stream),
    });
  } else {
    const hasHeaders = Object.keys(headers ?? {}).length > 0;
    if (connectionMode === 'direct' && hasHeaders) {
      throw new PlaybackConfigurationError('headers');
    }
    if (effectiveConnection(connectionMode, headers) === 'direct') return url;

    query = new URLSearchParams({
      url,
      headers: JSON.stringify(headers ?? {}),
    });
    if (sourceUrl) query.set('source_url', sourceUrl);
  }
  const proxied = streamProxyUrl(query, target);
  if (proxied === null) throw new PlaybackConfigurationError('session');
  return proxied;
}

function matchesRequest(
  resolved: ResolvedSource | null,
  options: UseResolvedSourceOptions,
): resolved is ResolvedSource {
  if (!resolved || !options.title || !options.streamData) return false;

  const { request } = resolved;
  return (
    request.url === options.url &&
    request.headers === options.headers &&
    request.title === options.title &&
    request.streamData === options.streamData &&
    request.reloadKey === options.reloadKey
  );
}

function useResolvedSource(options: UseResolvedSourceOptions): {
  source: PlaybackSource | null;
  resolving: boolean;
  error: PlaybackError | null;
} {
  const { url, headers, title, streamData, reloadKey } = options;
  const [resolved, setResolved] = useState<ResolvedSource | null>(null);
  // Managed streams are resolved during parse and play through their handle.
  const managed = ManagedStreamSchema.safeParse(streamData);
  const managedStream = managed.success ? managed.data : null;
  const needsResolution = Boolean(streamData && title) && !managedStream;

  useEffect(() => {
    if (
      !streamData ||
      !title ||
      ManagedStreamSchema.safeParse(streamData).success
    )
      return;

    let disposed = false;
    const request: SourceRequest = {
      url,
      headers,
      title,
      streamData,
      reloadKey,
    };

    const resolve = async () => {
      try {
        const resolvedUrl = await resolveStreamUrl({
          sourceUrl: title,
          streamData,
          headers,
        });
        if (disposed) return;
        setResolved({
          request,
          source: { url: resolvedUrl, headers },
          error: null,
        });
      } catch {
        if (!disposed)
          setResolved({ request, source: null, error: 'resolution' });
      }
    };

    void resolve();
    return () => {
      disposed = true;
    };
  }, [url, headers, title, streamData, reloadKey]);

  if (managedStream) {
    return {
      source: {
        url,
        playback: {
          handle: managedStream.playback_handle,
          stream: managedStream.stream,
        },
      },
      resolving: false,
      error: null,
    };
  }
  if (!needsResolution) {
    return { source: { url, headers }, resolving: false, error: null };
  }
  if (!matchesRequest(resolved, options)) {
    return { source: null, resolving: true, error: null };
  }
  return { source: resolved.source, resolving: false, error: resolved.error };
}

export function usePlayerPlayback(options: UsePlayerPlaybackOptions) {
  const {
    url,
    headers,
    title,
    streamData,
    muted,
    volume,
    onVolumeChange,
    onMuteChange,
    defaultWebFullscreen,
    mediaType,
    isLive,
    mediaDurationSecs,
    mediaFileSizeBytes,
    initialSeekSecs,
    seekRequest,
    sourceUrl,
    connectionMode = 'auto',
    detailsEnabled = false,
    playbackPreset = 'balanced',
  } = options;
  const activePreset = isLive ? playbackPreset : 'balanced';
  const [supportsLivePresets, setSupportsLivePresets] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const playerRef = useRef<ArtplayerInstance | null>(null);
  const [player, setPlayer] = useState<ArtplayerInstance | null>(null);
  const statisticsReader = useRef<(() => PlaybackStatistics) | null>(null);
  const [statistics, setStatistics] = useState<PlaybackStatistics | null>(null);
  const volumeRef = useRef(volume);
  const mutedRef = useRef(muted);
  const defaultWebFullscreenRef = useRef(defaultWebFullscreen);
  const onVolumeChangeRef = useRef(onVolumeChange);
  const onMuteChangeRef = useRef(onMuteChange);
  const initialSeekSecsRef = useRef(initialSeekSecs);
  const seekRequestRef = useRef(seekRequest);
  const appliedSeekRequestIdRef = useRef<number | null>(null);
  /** The last position played, kept while a failed player resets its own. */
  const positionRef = useRef(0);
  const resumeRef = useRef<{ url: string; timeSecs: number } | null>(null);
  const [error, setError] = useState<PlaybackError | null>(null);
  const [status, setStatus] = useState<PlaybackStatus>('connecting');
  const [reloadKey, setReloadKey] = useState(0);

  volumeRef.current = volume;
  mutedRef.current = muted;
  defaultWebFullscreenRef.current = defaultWebFullscreen;
  onVolumeChangeRef.current = onVolumeChange;
  onMuteChangeRef.current = onMuteChange;
  initialSeekSecsRef.current = initialSeekSecs;
  seekRequestRef.current = seekRequest;

  const {
    source,
    resolving,
    error: resolutionError,
  } = useResolvedSource({
    url,
    headers,
    title: sourceUrl ?? title,
    streamData,
    reloadKey,
  });
  const desktopBuild = isDesktopBuild();
  const desktopToken = desktopBuild ? getDesktopAccessToken() : null;
  const connection = source?.playback
    ? 'proxy'
    : effectiveConnection(connectionMode, source?.headers ?? headers);
  let currentPlayUrl: string | null = null;
  let configurationError: PlaybackError | null = null;
  if (source) {
    try {
      currentPlayUrl = buildPlaybackUrl({
        ...source,
        sourceUrl: sourceUrl ?? (streamData ? title : undefined),
        connectionMode,
        desktopBuild,
        desktopToken,
        baseUrl: BASE_URL,
      });
    } catch (error) {
      configurationError =
        error instanceof PlaybackConfigurationError ? error.reason : 'unknown';
    }
  }
  const playUrl = usePinnedSessionUrl(currentPlayUrl, reloadKey);
  // Every request of an open player carries the token it started with, so once
  // that expires they fail although the session is still valid. Playback then
  // starts again with the current token, where it stopped.
  // Other errors have causes that a new token does not remove.
  const tokenRanOut =
    (error === 'network' || error === 'authentication') &&
    playUrl !== currentPlayUrl;
  const resolvedMediaType = source
    ? resolvePlayerMediaType(mediaType, source.url, title)
    : null;

  const reload = useCallback(() => {
    setError(null);
    setStatus('connecting');
    setReloadKey((current) => current + 1);
  }, []);

  useEffect(() => {
    if (!tokenRanOut || !currentPlayUrl) return;
    resumeRef.current = {
      url: currentPlayUrl,
      timeSecs: positionRef.current,
    };
    reload();
  }, [tokenRanOut, currentPlayUrl, reload]);

  useEffect(() => {
    if (!resolving) return;
    setError(null);
    setStatus('connecting');
  }, [resolving]);

  useEffect(() => {
    const player = playerRef.current;
    if (player && player.volume !== volume) player.volume = volume;
  }, [volume]);

  useEffect(() => {
    const player = playerRef.current;
    if (player && player.muted !== muted) player.muted = muted;
  }, [muted]);

  useEffect(() => {
    if (defaultWebFullscreen && playerRef.current?.isReady) {
      playerRef.current.fullscreenWeb = true;
    }
  }, [defaultWebFullscreen]);

  useEffect(() => {
    if (!player || !seekRequest || isLive) return;
    if (appliedSeekRequestIdRef.current === seekRequest.id) return;
    if (player.video.readyState < 1) return;
    appliedSeekRequestIdRef.current = seekRequest.id;
    applySeekToPlayer(player, seekRequest.timeSecs, mediaDurationSecs, true);
  }, [player, seekRequest, isLive, mediaDurationSecs]);

  useEffect(() => {
    if (!detailsEnabled) {
      setStatistics(null);
      return;
    }
    const sample = () => setStatistics(statisticsReader.current?.() ?? null);
    sample();
    const timer = setInterval(sample, 1_000);
    return () => clearInterval(timer);
  }, [detailsEnabled]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container || !playUrl || !resolvedMediaType) return;

    let disposed = false;
    let art: ArtplayerInstance | null = null;
    let hls: HlsInstance | null = null;
    let mpegtsController: MpegtsPlaybackController | null = null;
    const resumeSecs =
      resumeRef.current?.url === playUrl ? resumeRef.current.timeSecs : null;
    resumeRef.current = null;
    positionRef.current = resumeSecs ?? 0;

    const destroySession = () => {
      statisticsReader.current = null;
      hls?.destroy();
      hls = null;
      mpegtsController?.destroy();
      mpegtsController = null;

      const currentArt = art;
      art = null;
      if (currentArt) {
        currentArt.video.pause();
        currentArt.destroy(false);
        if (playerRef.current === currentArt) playerRef.current = null;
        setPlayer((current) => (current === currentArt ? null : current));
      }
      container.replaceChildren();
    };

    const initialize = async () => {
      setError(null);
      setStatus('connecting');
      setStatistics(null);
      setSupportsLivePresets(false);

      try {
        // Throws for formats the browser player cannot play.
        const artplayerType = getArtplayerType(resolvedMediaType);
        const { default: Artplayer } = await import('artplayer');
        if (disposed) return;

        // Artplayer 5.4 reparents web-fullscreen players into document.body by
        // default, which can leave Chromium's MediaSource video surface black.
        Artplayer.FULLSCREEN_WEB_IN_BODY = false;

        const options: ArtplayerOptions = {
          container,
          url: playUrl,
          autoplay: true,
          volume: volumeRef.current,
          muted: mutedRef.current,
          autoSize: false,
          pip: true,
          mutex: false,
          setting: true,
          playbackRate: true,
          aspectRatio: true,
          fullscreen: true,
          fullscreenWeb: true,
          isLive,
          miniProgressBar: !isLive,
          theme: resolvePlayerThemeColor(),
          type: artplayerType,
        };

        if (resolvedMediaType === 'hls') {
          const { default: Hls } = await import('hls.js');
          if (disposed) return;

          if (Hls.isSupported()) {
            setSupportsLivePresets(isLive);
            options.customType = {
              m3u8: (video: HTMLVideoElement, sourceUrl: string) => {
                hls = new Hls(hlsPlaybackConfig(isLive, activePreset));
                hls.loadSource(sourceUrl);
                hls.attachMedia(video);
                hls.on(Hls.Events.ERROR, (_event, data) => {
                  if (!disposed && data.fatal) {
                    setError(
                      classifyPlaybackError(
                        data.type,
                        data.response?.code,
                        connection === 'proxy',
                      ),
                    );
                    setStatus('ready');
                  }
                });
              },
            };
          }
        }

        const mpegtsType =
          resolvedMediaType === 'flv' || resolvedMediaType === 'mpegts'
            ? resolvedMediaType
            : null;
        if (mpegtsType) {
          const { default: mpegts } = await import('mpegts.js');
          if (disposed) return;
          if (!mpegts.isSupported()) {
            throw new PlaybackConfigurationError('unsupported');
          }

          setSupportsLivePresets(isLive);
          mpegtsController = new MpegtsPlaybackController(mpegts, {
            playbackPreset: activePreset,
            mediaType: mpegtsType,
            isLive,
            durationSecs: mediaDurationSecs,
            fileSizeBytes: mediaFileSizeBytes,
            onLoadingChange: (nextLoading) => {
              if (!disposed)
                setStatus(
                  nextLoading
                    ? 'buffering'
                    : playerRef.current?.video.paused
                      ? 'paused'
                      : 'playing',
                );
            },
            onError: ({ type, details, data }) => {
              if (!disposed) {
                const code =
                  data &&
                  typeof data === 'object' &&
                  'code' in data &&
                  typeof data.code === 'number'
                    ? data.code
                    : undefined;
                setError(
                  classifyPlaybackError(
                    `${type} ${details}`,
                    code,
                    connection === 'proxy',
                  ),
                );
              }
            },
            onStalled: () => {
              if (!disposed) {
                setError('stalled');
              }
            },
            onWarning: (message) => {
              // Engine error objects may contain signed URLs.
              console.warn(message);
            },
          });
          options.customType = {
            [artplayerType]: (video: HTMLVideoElement, sourceUrl: string) => {
              mpegtsController?.attach(video, sourceUrl);
            },
          };
        }

        if (disposed) return;
        const createdArt = new Artplayer(options);
        art = createdArt;
        if (disposed) {
          destroySession();
          return;
        }
        playerRef.current = createdArt;
        setPlayer(createdArt);
        statisticsReader.current = () =>
          readPlaybackStatistics(createdArt.video, isLive, hls?.latency);

        let initialSeekApplied = false;
        const applyInitialSeek = () => {
          if (disposed || initialSeekApplied || isLive) return;
          const pendingSeek = seekRequestRef.current;
          if (
            pendingSeek &&
            appliedSeekRequestIdRef.current !== pendingSeek.id
          ) {
            appliedSeekRequestIdRef.current = pendingSeek.id;
            initialSeekApplied = true;
            applySeekToPlayer(
              createdArt,
              pendingSeek.timeSecs,
              mediaDurationSecs,
              true,
            );
            return;
          }
          initialSeekApplied = true;
          const rawTarget = resumeSecs ?? initialSeekSecsRef.current;
          if (rawTarget == null) return;
          applySeekToPlayer(createdArt, rawTarget, mediaDurationSecs, false);
        };

        createdArt.on('seek', (currentTime) => {
          if (!mpegtsController?.seek(currentTime)) return;
          setError(null);
        });
        createdArt.on('video:loadedmetadata', applyInitialSeek);
        createdArt.on('ready', () => {
          if (disposed) return;
          if (defaultWebFullscreenRef.current) {
            createdArt.fullscreenWeb = true;
          }
          setStatus(createdArt.video.paused ? 'ready' : 'playing');
          if (createdArt.video.readyState >= 1) {
            applyInitialSeek();
          }
        });
        createdArt.on('error', (playerError: Error) => {
          if (disposed) return;
          mpegtsController?.cancelSeekRecovery();
          const mediaError = createdArt.video.error;
          setError(
            (current) =>
              current ??
              (mediaError?.code === 4
                ? 'unsupported'
                : mediaError?.code === 3
                  ? 'media'
                  : mediaError?.code === 2
                    ? 'network'
                    : classifyPlaybackError(playerError?.name ?? 'unknown')),
          );
          setStatus('ready');
        });
        createdArt.on('video:volumechange', () => {
          onVolumeChangeRef.current?.(createdArt.volume);
          onMuteChangeRef.current?.(createdArt.muted);
        });

        const updateStatus = (nextStatus: PlaybackStatus) => {
          if (disposed) return;
          setStatus(nextStatus);
          if (nextStatus === 'playing') setError(null);
        };
        createdArt.on('video:playing', () => updateStatus('playing'));
        createdArt.on('video:waiting', () => updateStatus('buffering'));
        createdArt.on('video:stalled', () => {
          if (!createdArt.video.paused && createdArt.video.readyState < 3)
            updateStatus('buffering');
        });
        createdArt.on('video:pause', () => updateStatus('paused'));
        createdArt.on('video:ended', () => updateStatus('ended'));

        const notifyMpegtsProgress = () => {
          mpegtsController?.notifyMediaProgress();
        };
        createdArt.on('video:seeked', notifyMpegtsProgress);
        createdArt.on('video:canplay', notifyMpegtsProgress);
        createdArt.on('video:playing', notifyMpegtsProgress);
        createdArt.on('video:timeupdate', notifyMpegtsProgress);
        createdArt.on('video:timeupdate', () => {
          // Reloading the media element after an error reports position 0.
          const { currentTime } = createdArt.video;
          if (currentTime > 0) positionRef.current = currentTime;
        });
        if (createdArt.video.readyState >= 1) {
          applyInitialSeek();
        }
      } catch (initializationError) {
        destroySession();
        if (disposed) return;
        setError(
          initializationError instanceof PlaybackConfigurationError
            ? initializationError.reason
            : 'unknown',
        );
        setStatus('ready');
      }
    };

    void initialize();
    return () => {
      disposed = true;
      destroySession();
    };
  }, [
    playUrl,
    resolvedMediaType,
    isLive,
    mediaDurationSecs,
    mediaFileSizeBytes,
    reloadKey,
    connection,
    activePreset,
  ]);

  const playbackError =
    configurationError ?? resolutionError ?? (tokenRanOut ? null : error);
  const playbackStatus = playbackError
    ? 'error'
    : resolving
      ? 'resolving'
      : status;
  const loading = ['resolving', 'connecting', 'buffering'].includes(
    playbackStatus,
  );
  return {
    containerRef,
    player,
    error: playbackError,
    loading,
    reload,
    status: playbackStatus,
    connection,
    supportsLivePresets: isLive && supportsLivePresets,
    statistics:
      resolving || configurationError || resolutionError ? null : statistics,
  };
}
