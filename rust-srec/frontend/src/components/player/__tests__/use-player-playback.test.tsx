import { act, fireEvent, render, waitFor } from '@testing-library/react';
import {
  buildPlaybackUrl,
  usePlayerPlayback,
  type UsePlayerPlaybackOptions,
} from '../use-player-playback';

it('managed playback always uses the proxy with the handle and never carries headers', () => {
  const media = 'https://cdn.invalid/signed?sig=visible';
  for (const desktopBuild of [false, true]) {
    const result = buildPlaybackUrl({
      url: media,
      headers: { Cookie: 'sentinel' },
      playback: { handle: 'handle-a', stream: 2 },
      sourceUrl: 'https://source.invalid',
      connectionMode: 'direct',
      desktopBuild,
      desktopToken: 'app-token',
      baseUrl: 'https://backend.invalid/api',
    });
    const parsed = new URL(result, 'https://app.invalid');
    expect(parsed.pathname).toMatch(/\/stream-proxy$/);
    expect(parsed.searchParams.get('url')).toBe(media);
    expect(parsed.searchParams.get('playback_handle')).toBe('handle-a');
    expect(parsed.searchParams.get('stream')).toBe('2');
    for (const field of ['headers', 'source_url'])
      expect(parsed.searchParams.has(field)).toBe(false);
    expect(result).not.toContain('sentinel');
  }
});

const artplayerMock = vi.hoisted(() => {
  type EventHandler = (...args: unknown[]) => void;

  class MockArtplayer {
    static FULLSCREEN_WEB_IN_BODY = true;
    readonly events = new Map<string, EventHandler[]>();
    readonly video = {
      pause: vi.fn(),
      paused: true,
      readyState: 0,
      currentTime: 12,
      duration: 600,
      videoWidth: 1920,
      videoHeight: 1080,
      buffered: { length: 1, start: () => 10, end: () => 16 },
      seekable: { length: 1, start: () => 0, end: () => 30 },
      getVideoPlaybackQuality: vi.fn(() => ({
        droppedVideoFrames: 2,
        totalVideoFrames: 100,
      })),
      error: null as { code: number } | null,
    };
    readonly seekCalls: number[] = [];
    readonly destroy = vi.fn();
    volume: number;
    muted: boolean;
    fullscreenWeb = false;
    isReady = false;

    constructor(readonly options: Record<string, unknown>) {
      this.volume = typeof options.volume === 'number' ? options.volume : 0.5;
      this.muted = typeof options.muted === 'boolean' ? options.muted : false;
      instances.push(this);
      const customTypes = options.customType as
        | Record<string, (video: unknown, url: unknown) => void>
        | undefined;
      customTypes?.[options.type as string]?.(this.video, options.url);
    }

    get seek(): number {
      return this.video.currentTime;
    }

    set seek(time: number) {
      this.seekCalls.push(time);
      const duration =
        Number.isFinite(this.video.duration) && this.video.duration > 0
          ? this.video.duration
          : 0;
      const clamped = Math.max(0, Math.min(time, duration));
      this.video.currentTime = clamped;
      this.emit('seek', clamped, time);
    }

    on(event: string, handler: EventHandler) {
      const handlers = this.events.get(event) ?? [];
      handlers.push(handler);
      this.events.set(event, handlers);
    }

    emit(event: string, ...args: unknown[]) {
      for (const handler of this.events.get(event) ?? []) handler(...args);
    }
  }

  const instances: MockArtplayer[] = [];
  return { MockArtplayer, instances };
});

const hlsMock = vi.hoisted(() => {
  const instances: MockHls[] = [];
  const support = { value: true };
  class MockHls {
    static isSupported = () => support.value;
    static Events = {
      ERROR: 'error',
      BUFFER_CODECS: 'codecs',
      MANIFEST_PARSED: 'parsed',
    };
    static ErrorDetails = {
      MANIFEST_INCOMPATIBLE_CODECS_ERROR: 'incompatible',
    };
    readonly loadSource = vi.fn();
    readonly attachMedia = vi.fn();
    readonly on = vi.fn();
    readonly destroy = vi.fn();
    readonly latency = 4;
    constructor(readonly config: Record<string, unknown>) {
      instances.push(this);
    }
  }
  return { MockHls, instances, support };
});
vi.mock('hls.js', () => ({ default: hlsMock.MockHls }));

const mpegtsMock = vi.hoisted(() => {
  const players: Array<{
    on: ReturnType<typeof vi.fn>;
    attachMediaElement: ReturnType<typeof vi.fn>;
    load: ReturnType<typeof vi.fn>;
    unload: ReturnType<typeof vi.fn>;
    detachMediaElement: ReturnType<typeof vi.fn>;
    destroy: ReturnType<typeof vi.fn>;
    play: ReturnType<typeof vi.fn>;
    currentTime: number;
  }> = [];
  const createPlayer = vi.fn(() => {
    const instance = {
      on: vi.fn(),
      attachMediaElement: vi.fn(),
      load: vi.fn(),
      unload: vi.fn(),
      detachMediaElement: vi.fn(),
      destroy: vi.fn(),
      play: vi.fn(),
      currentTime: 0,
    };
    players.push(instance);
    return instance;
  });
  return {
    module: {
      isSupported: () => true,
      createPlayer,
      Events: { ERROR: 'error', MEDIA_INFO: 'media_info' },
    },
    players,
    createPlayer,
  };
});
vi.mock('mpegts.js', () => ({ default: mpegtsMock.module }));

const hevcSupport = vi.hoisted(() => ({ value: false }));
vi.mock('../hevc-support', async (original) => ({
  ...(await original<typeof import('../hevc-support')>()),
  isHevcSupported: () => hevcSupport.value,
}));
const converterMock = vi.hoisted(() => vi.fn());
vi.mock('@/server/functions/ffmpeg', () => ({
  getFfmpegPlayback: converterMock,
}));

const resolveUrlMock = vi.hoisted(() => vi.fn());
const toastErrorMock = vi.hoisted(() => vi.fn());

vi.mock('artplayer', () => ({ default: artplayerMock.MockArtplayer }));
vi.mock('@/server/functions/parse', () => ({ resolveUrl: resolveUrlMock }));
vi.mock('sonner', () => ({ toast: { error: toastErrorMock } }));
vi.mock('@/utils/desktop', () => ({ isDesktopBuild: () => false }));
vi.mock('@/utils/env', () => ({
  BASE_URL: '/api',
  getBaseUrl: () => '/api',
}));
vi.mock('@/utils/session', () => ({ getDesktopAccessToken: () => null }));

const defaultOptions: UsePlayerPlaybackOptions = {
  url: 'https://media.example/recording.mp4',
  title: 'recording.mp4',
  muted: false,
  volume: 0.5,
  defaultWebFullscreen: false,
  mediaType: 'mp4',
  isLive: false,
};

/** Artplayer clears the error of the element before it reports it. */
function failMedia(
  player: InstanceType<typeof artplayerMock.MockArtplayer>,
  code: number,
  message = 'failed',
) {
  act(() => {
    player.video.error = { code };
    player.emit('video:error');
    player.video.error = null;
    player.emit('error', new Error(message));
  });
}

function PlaybackHarness(options: UsePlayerPlaybackOptions) {
  const playback = usePlayerPlayback(options);
  return (
    <>
      <div
        ref={playback.containerRef}
        data-error={playback.error ?? ''}
        data-loading={String(playback.loading)}
        data-status={playback.status}
        data-connection={playback.connection}
        data-buffer={playback.statistics?.bufferSeconds ?? ''}
        data-presets={String(playback.supportsLivePresets)}
        data-ffmpeg={playback.requiredFfmpeg ?? ''}
      />
      <button onClick={playback.reload}>Retry</button>
    </>
  );
}

describe('buildPlaybackUrl', () => {
  it('only proxies sources that need request headers', () => {
    const directUrl = buildPlaybackUrl({
      url: 'https://media.example/video.mp4',
      desktopBuild: false,
      desktopToken: null,
      baseUrl: '/api',
    });
    const proxiedUrl = buildPlaybackUrl({
      url: 'https://media.example/video.mp4',
      headers: { Referer: 'https://source.example/' },
      desktopBuild: false,
      desktopToken: null,
      baseUrl: '/api',
    });

    expect(directUrl).toBe('https://media.example/video.mp4');
    expect(proxiedUrl).toContain('/stream-proxy?url=');
    expect(decodeURIComponent(proxiedUrl)).toContain(
      '"Referer":"https://source.example/"',
    );
  });

  it('can force the proxy for header-free sources on web and desktop', () => {
    const options = {
      url: 'https://media.example/live.m3u8?key=source',
      connectionMode: 'proxy' as const,
      desktopToken: 'session',
      baseUrl: 'http://localhost:12555/api/',
    };
    expect(buildPlaybackUrl({ ...options, desktopBuild: false })).toContain(
      '/stream-proxy?url=',
    );
    const desktopUrl = new URL(
      buildPlaybackUrl({ ...options, desktopBuild: true }),
    );
    expect(desktopUrl.pathname).toBe('/api/stream-proxy');
    expect(desktopUrl.searchParams.get('token')).toBe('session');
    expect(desktopUrl.searchParams.get('url')).toBe(options.url);
  });

  it('never silently drops required headers in direct mode', () => {
    expect(() =>
      buildPlaybackUrl({
        url: 'https://media.example/live',
        headers: { Cookie: 'secret' },
        connectionMode: 'direct',
        desktopBuild: false,
        desktopToken: null,
        baseUrl: '/api',
      }),
    ).toThrow('headers');
  });

  it('requires a desktop token before proxying authenticated sources', () => {
    const options = {
      url: 'https://media.example/video.mp4',
      headers: { Authorization: 'upstream' },
      desktopBuild: true,
      baseUrl: 'http://localhost:12555/api/',
    };

    expect(() => buildPlaybackUrl({ ...options, desktopToken: null })).toThrow(
      'session',
    );
    expect(
      buildPlaybackUrl({ ...options, desktopToken: 'desktop-token' }),
    ).toContain(
      'http://localhost:12555/api/stream-proxy?url=https%3A%2F%2Fmedia.example',
    );
  });
});

describe('usePlayerPlayback', () => {
  beforeEach(() => {
    artplayerMock.instances.length = 0;
    artplayerMock.MockArtplayer.FULLSCREEN_WEB_IN_BODY = true;
    resolveUrlMock.mockReset();
    toastErrorMock.mockReset();
  });

  it('updates mutable player state and callbacks without rebuilding', async () => {
    const firstVolumeCallback = vi.fn();
    const latestVolumeCallback = vi.fn();
    const muteCallback = vi.fn();
    const view = render(
      <PlaybackHarness
        {...defaultOptions}
        defaultWebFullscreen
        onVolumeChange={firstVolumeCallback}
      />,
    );

    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0];
    expect(player).toBeDefined();
    expect(artplayerMock.MockArtplayer.FULLSCREEN_WEB_IN_BODY).toBe(false);

    player!.isReady = true;
    act(() => player!.emit('ready'));
    expect(player!.fullscreenWeb).toBe(true);

    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        muted
        volume={0.8}
        onVolumeChange={latestVolumeCallback}
        onMuteChange={muteCallback}
      />,
    );

    await waitFor(() => {
      expect(player!.volume).toBe(0.8);
      expect(player!.muted).toBe(true);
    });
    expect(artplayerMock.instances).toHaveLength(1);

    act(() => player!.emit('video:volumechange'));
    expect(firstVolumeCallback).not.toHaveBeenCalled();
    expect(latestVolumeCallback).toHaveBeenCalledWith(0.8);
    expect(muteCallback).toHaveBeenCalledWith(true);

    view.unmount();
    expect(player!.video.pause).toHaveBeenCalledOnce();
    expect(player!.destroy).toHaveBeenCalledWith(false);
  });

  it('tears down the old player while source resolution is pending', async () => {
    let finishResolution: ((response: unknown) => void) | undefined;
    resolveUrlMock.mockImplementation(
      () =>
        new Promise((resolve) => {
          finishResolution = resolve;
        }),
    );
    const view = render(<PlaybackHarness {...defaultOptions} />);

    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const initialPlayer = artplayerMock.instances[0];
    const streamData = { platform: 'example' };
    const headers = { Referer: 'https://source.example/' };
    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        url="https://media.example/fallback.mp4"
        title="resolved.mp4"
        headers={headers}
        streamData={streamData}
      />,
    );

    await waitFor(() => expect(resolveUrlMock).toHaveBeenCalledOnce());
    await waitFor(() => expect(initialPlayer!.destroy).toHaveBeenCalled());
    expect(artplayerMock.instances).toHaveLength(1);

    await act(async () => {
      finishResolution?.({
        success: true,
        stream_info: { url: 'https://media.example/resolved.mp4' },
      });
      await Promise.resolve();
    });

    await waitFor(() => expect(artplayerMock.instances).toHaveLength(2));
    const resolvedPlayer = artplayerMock.instances[1];
    const playbackUrl = resolvedPlayer!.options.url;
    expect(typeof playbackUrl).toBe('string');
    expect(decodeURIComponent(playbackUrl as string)).toContain(
      'https://media.example/resolved.mp4',
    );
    expect(decodeURIComponent(playbackUrl as string)).toContain(
      '"Referer":"https://source.example/"',
    );
  });
});

describe('managed playback sources', () => {
  beforeEach(() => {
    artplayerMock.instances.length = 0;
    resolveUrlMock.mockReset();
  });

  it('plays the parsed URL through the proxy without a resolve request', async () => {
    const view = render(
      <PlaybackHarness
        {...defaultOptions}
        url="https://cdn.example/live.flv?sig=visible"
        title="Live"
        sourceUrl="https://source.example/room"
        mediaType="mp4"
        headers={{ Cookie: 'sentinel' }}
        streamData={{ playback_handle: 'handle-a', stream: 0 }}
      />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const url = new URL(
      artplayerMock.instances[0]!.options.url as string,
      'https://app.invalid',
    );
    expect(url.searchParams.get('playback_handle')).toBe('handle-a');
    expect(url.searchParams.get('stream')).toBe('0');
    expect(url.searchParams.get('url')).toBe(
      'https://cdn.example/live.flv?sig=visible',
    );
    expect(url.toString()).not.toContain('sentinel');
    expect(resolveUrlMock).not.toHaveBeenCalled();
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-connection',
      'proxy',
    );
  });
});

describe('playback feedback and recovery', () => {
  beforeEach(() => {
    artplayerMock.instances.length = 0;
    resolveUrlMock.mockReset();
  });

  it('tracks actual playback and buffering, including pause and end', async () => {
    const view = render(<PlaybackHarness {...defaultOptions} />);
    const state = view.container.firstElementChild!;
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    expect(state).toHaveAttribute('data-status', 'connecting');
    act(() => player.emit('ready'));
    expect(state).toHaveAttribute('data-status', 'ready');
    for (const [event, status] of [
      ['playing', 'playing'],
      ['waiting', 'buffering'],
      ['playing', 'playing'],
      ['pause', 'paused'],
      ['ended', 'ended'],
    ]) {
      act(() => player.emit(`video:${event}`));
      expect(state).toHaveAttribute('data-status', status);
      expect(state).toHaveAttribute(
        'data-loading',
        String(status === 'buffering'),
      );
    }
    player.video.paused = true;
    act(() => player.emit('video:stalled'));
    expect(state).toHaveAttribute('data-status', 'ended');
  });

  it('shows a safe error and retries with a new player', async () => {
    const view = render(<PlaybackHarness {...defaultOptions} />);
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    failMedia(player, 3, 'https://media.example/?token=secret');
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-error',
      'media',
    );
    expect(view.container.innerHTML).not.toContain('secret');
    fireEvent.click(view.getByText('Retry'));
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(2));
    expect(player.destroy).toHaveBeenCalledOnce();
    expect(view.container.firstElementChild).toHaveAttribute('data-error', '');
    act(() => player.emit('video:playing'));
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-status',
      'connecting',
    );
  });

  it('keeps playing through a token renewal and resumes with it once the old one is refused', async () => {
    const recording = (token: string) => (
      <PlaybackHarness
        {...defaultOptions}
        url={`/api/media/1/content?token=${token}`}
      />
    );
    const view = render(recording('old'));
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    player.video.currentTime = 300;
    act(() => player.emit('video:timeupdate'));

    view.rerender(recording('new'));
    await act(async () => {});
    expect(artplayerMock.instances).toHaveLength(1);

    // The failing element is reset before the error is reported.
    player.video.currentTime = 0;
    act(() => player.emit('video:timeupdate'));
    failMedia(player, 2);
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(2));
    const resumed = artplayerMock.instances[1]!;
    expect(resumed.options.url).toBe('/api/media/1/content?token=new');
    act(() => resumed.emit('video:loadedmetadata'));
    expect(resumed.seekCalls).toEqual([300]);

    // The current token failing too is a real error.
    failMedia(resumed, 2);
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-error',
      'network',
    );
    expect(artplayerMock.instances).toHaveLength(2);
  });

  it('leaves a file that cannot be played alone when the token is renewed', async () => {
    const recording = (token: string) => (
      <PlaybackHarness
        {...defaultOptions}
        url={`/api/media/1/content?token=${token}`}
      />
    );
    const view = render(recording('old'));
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    failMedia(player, 3);

    view.rerender(recording('new'));
    await act(async () => {});
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-error',
      'media',
    );
    expect(artplayerMock.instances).toHaveLength(1);
  });

  it('keeps display titles separate from resolution URLs and passes source cookies', async () => {
    resolveUrlMock.mockResolvedValue({
      success: true,
      stream_info: { url: 'https://media.example/fresh.mp4' },
    });
    const streamData = { url: 'https://media.example/old.mp4' };
    render(
      <PlaybackHarness
        {...defaultOptions}
        sourceUrl="https://source.example/channel"
        title="Creator's live stream"
        streamData={streamData}
        headers={{ Cookie: 'credential' }}
      />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    expect(resolveUrlMock).toHaveBeenCalledWith({
      data: {
        url: 'https://source.example/channel',
        stream_info: streamData,
        cookies: 'credential',
      },
    });
  });

  it('stops on resolution failure instead of silently playing an expired URL', async () => {
    resolveUrlMock.mockResolvedValueOnce({
      success: false,
      error: 'signed URL secret',
    });
    const view = render(
      <PlaybackHarness
        {...defaultOptions}
        streamData={{ url: defaultOptions.url }}
      />,
    );
    await waitFor(() =>
      expect(view.container.firstElementChild).toHaveAttribute(
        'data-error',
        'resolution',
      ),
    );
    expect(artplayerMock.instances).toHaveLength(0);
    resolveUrlMock.mockResolvedValueOnce({
      success: true,
      stream_info: { url: 'https://media.example/fresh.mp4' },
    });
    fireEvent.click(view.getByText('Retry'));
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    expect(artplayerMock.instances[0]!.options.url).toBe(
      'https://media.example/fresh.mp4',
    );
  });

  it.each([
    ['dash', 'https://media.example/live/manifest?id=1'],
    [undefined, 'https://media.example/live/manifest.mpd'],
  ])(
    'reports DASH (%s, %s) as unsupported instead of trying native playback',
    async (mediaType, url) => {
      const view = render(
        <PlaybackHarness {...defaultOptions} url={url} mediaType={mediaType} />,
      );
      await waitFor(() =>
        expect(view.container.firstElementChild).toHaveAttribute(
          'data-error',
          'unsupported',
        ),
      );
      expect(artplayerMock.instances).toHaveLength(0);
    },
  );

  it('rebuilds when switching from direct to server proxy', async () => {
    const view = render(<PlaybackHarness {...defaultOptions} />);
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    view.rerender(
      <PlaybackHarness {...defaultOptions} connectionMode="proxy" />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(2));
    expect(artplayerMock.instances[0]!.destroy).toHaveBeenCalledOnce();
    expect(artplayerMock.instances[1]!.options.url).toContain(
      '/stream-proxy?url=',
    );
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-connection',
      'proxy',
    );
  });
});

it('samples details only while open without restarting playback and clears the timer on close', async () => {
  artplayerMock.instances.length = 0;
  const view = render(<PlaybackHarness {...defaultOptions} />);
  await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
  const player = artplayerMock.instances[0]!;
  player.video.readyState = 4;
  expect(player.video.getVideoPlaybackQuality).not.toHaveBeenCalled();
  vi.useFakeTimers();
  try {
    view.rerender(<PlaybackHarness {...defaultOptions} detailsEnabled />);
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-buffer',
      '4',
    );
    expect(player.video.getVideoPlaybackQuality).toHaveBeenCalledOnce();
    player.video.currentTime = 13;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-buffer',
      '3',
    );
    expect(artplayerMock.instances).toHaveLength(1);
    view.rerender(<PlaybackHarness {...defaultOptions} />);
    const reads = player.video.getVideoPlaybackQuality.mock.calls.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(player.video.getVideoPlaybackQuality).toHaveBeenCalledTimes(reads);
    expect(view.container.firstElementChild).toHaveAttribute('data-buffer', '');
    view.unmount();
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});

describe('live playback presets', () => {
  beforeEach(() => {
    artplayerMock.instances.length = 0;
    hlsMock.instances.length = 0;
    hlsMock.support.value = true;
  });

  it('applies a changed live preset to a new HLS engine and preserves audio preferences', async () => {
    const options = {
      ...defaultOptions,
      url: 'https://media.example/live.m3u8',
      mediaType: 'hls',
      isLive: true,
      volume: 0.8,
      muted: true,
    };
    const view = render(<PlaybackHarness {...options} />);
    await waitFor(() => expect(hlsMock.instances).toHaveLength(1));
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-presets',
      'true',
    );
    expect(hlsMock.instances[0]!.config.lowLatencyMode).toBe(true);
    view.rerender(<PlaybackHarness {...options} playbackPreset="smooth" />);
    await waitFor(() => expect(hlsMock.instances).toHaveLength(2));
    expect(hlsMock.instances[0]!.destroy).toHaveBeenCalledOnce();
    expect(hlsMock.instances[1]!.config.lowLatencyMode).toBe(false);
    expect(artplayerMock.instances[1]!.volume).toBe(0.8);
    expect(artplayerMock.instances[1]!.muted).toBe(true);
  });

  it('does not restart or apply live tuning to a recording', async () => {
    const view = render(<PlaybackHarness {...defaultOptions} />);
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    view.rerender(
      <PlaybackHarness {...defaultOptions} playbackPreset="low-latency" />,
    );
    expect(artplayerMock.instances).toHaveLength(1);
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-presets',
      'false',
    );
  });

  it('does not advertise preset support for native HLS playback', async () => {
    hlsMock.support.value = false;
    const view = render(
      <PlaybackHarness {...defaultOptions} mediaType="hls" isLive />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    expect(hlsMock.instances).toHaveLength(0);
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-presets',
      'false',
    );
  });
});

it.each([false, true])(
  'keeps source identity in proxied URLs (desktop=%s)',
  (desktopBuild) => {
    const sourceUrl = 'https://source.example/channel?room=1';
    const value = buildPlaybackUrl({
      url: 'https://cdn.example/live.m3u8',
      sourceUrl,
      connectionMode: 'proxy',
      desktopBuild,
      desktopToken: 'session',
      baseUrl: 'http://localhost:12555/api',
    });
    expect(
      new URL(value, 'https://app.example').searchParams.get('source_url'),
    ).toBe(sourceUrl);
  },
);

describe('initialSeekSecs', () => {
  beforeEach(() => {
    artplayerMock.instances.length = 0;
    mpegtsMock.players.length = 0;
    mpegtsMock.createPlayer.mockClear();
  });

  it('seeks once on video:loadedmetadata without re-seeking on ready or rerenders', async () => {
    const view = render(
      <PlaybackHarness {...defaultOptions} initialSeekSecs={125} />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    player.video.duration = 600;

    expect(player.seekCalls).toEqual([]);

    act(() => player.emit('video:loadedmetadata'));
    expect(player.seekCalls).toEqual([125]);
    expect(player.video.currentTime).toBe(125);

    player.video.readyState = 4;
    act(() => {
      player.emit('ready');
      player.emit('video:loadedmetadata');
    });
    expect(player.seekCalls).toEqual([125]);

    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        volume={0.9}
        initialSeekSecs={240}
      />,
    );
    expect(artplayerMock.instances).toHaveLength(1);
    expect(player.seekCalls).toEqual([125]);
  });

  it('waits until metadata is available when ready fires with readyState 0, and seeks on ready when readyState >= 1', async () => {
    const firstView = render(
      <PlaybackHarness {...defaultOptions} initialSeekSecs={90} />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const firstPlayer = artplayerMock.instances[0]!;
    firstPlayer.video.readyState = 0;

    act(() => firstPlayer.emit('ready'));
    expect(firstPlayer.seekCalls).toEqual([]);

    firstPlayer.video.readyState = 1;
    act(() => firstPlayer.emit('video:loadedmetadata'));
    expect(firstPlayer.seekCalls).toEqual([90]);
    firstView.unmount();

    const secondView = render(
      <PlaybackHarness {...defaultOptions} initialSeekSecs={45} />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(2));
    const secondPlayer = artplayerMock.instances[1]!;
    secondPlayer.video.readyState = 2;

    act(() => secondPlayer.emit('ready'));
    expect(secondPlayer.seekCalls).toEqual([45]);
    secondView.unmount();
  });

  it('clamps below video.duration - 1 and falls back to mediaDurationSecs on non-finite FLV duration without clamping to 0', async () => {
    const mp4View = render(
      <PlaybackHarness {...defaultOptions} initialSeekSecs={250} />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const mp4Player = artplayerMock.instances[0]!;
    mp4Player.video.duration = 100;

    act(() => mp4Player.emit('video:loadedmetadata'));
    expect(mp4Player.seekCalls).toEqual([99]);
    expect(mp4Player.video.currentTime).toBe(99);
    mp4View.unmount();

    const flvView = render(
      <PlaybackHarness
        {...defaultOptions}
        url="https://media.example/recording.flv"
        title="recording.flv"
        mediaType="flv"
        mediaDurationSecs={180}
        initialSeekSecs={250}
      />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(2));
    const flvPlayer = artplayerMock.instances[1]!;
    flvPlayer.video.duration = Number.POSITIVE_INFINITY;
    const seekEvents: number[] = [];
    flvPlayer.on('seek', (currentTime) => {
      seekEvents.push(currentTime as number);
    });

    act(() => flvPlayer.emit('video:loadedmetadata'));
    expect(flvPlayer.video.currentTime).toBe(179);
    expect(seekEvents).toEqual([179]);
    expect(flvView.container.firstElementChild).toHaveAttribute(
      'data-status',
      'buffering',
    );
    flvView.unmount();
  });

  it.each([
    { label: 'live stream', isLive: true, initialSeekSecs: 120 },
    { label: 'zero offset', isLive: false, initialSeekSecs: 0 },
    { label: 'negative offset', isLive: false, initialSeekSecs: -15 },
    { label: 'NaN offset', isLive: false, initialSeekSecs: Number.NaN },
  ])('does not seek for $label', async ({ isLive, initialSeekSecs }) => {
    const view = render(
      <PlaybackHarness
        {...defaultOptions}
        isLive={isLive}
        initialSeekSecs={initialSeekSecs}
      />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    player.video.readyState = 4;

    act(() => {
      player.emit('video:loadedmetadata');
      player.emit('ready');
    });
    expect(player.seekCalls).toEqual([]);
    view.unmount();
  });
});

describe('seekRequest', () => {
  beforeEach(() => {
    artplayerMock.instances.length = 0;
    mpegtsMock.players.length = 0;
    mpegtsMock.createPlayer.mockClear();
  });

  it('seeks in place without rebuilding, supports rewinding to 0, re-seeks on new id, and deduplicates same id', async () => {
    const view = render(<PlaybackHarness {...defaultOptions} />);
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    player.video.duration = 600;
    player.video.readyState = 4;
    act(() => player.emit('video:loadedmetadata'));

    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        seekRequest={{ timeSecs: 120, id: 1 }}
      />,
    );
    expect(player.seekCalls).toEqual([120]);
    expect(player.video.currentTime).toBe(120);
    expect(artplayerMock.instances).toHaveLength(1);
    expect(player.destroy).not.toHaveBeenCalled();

    // Rerendering with the same request id does not re-seek.
    player.video.currentTime = 145;
    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        volume={0.8}
        seekRequest={{ timeSecs: 120, id: 1 }}
      />,
    );
    expect(player.seekCalls).toEqual([120]);
    expect(player.video.currentTime).toBe(145);

    // Re-selecting the same timestamp with a new id re-seeks.
    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        volume={0.8}
        seekRequest={{ timeSecs: 120, id: 2 }}
      />,
    );
    expect(player.seekCalls).toEqual([120, 120]);
    expect(player.video.currentTime).toBe(120);

    // Seeking to 0 rewinds to the start of the recording.
    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        volume={0.8}
        seekRequest={{ timeSecs: 0, id: 3 }}
      />,
    );
    expect(player.seekCalls).toEqual([120, 120, 0]);
    expect(player.video.currentTime).toBe(0);
    expect(artplayerMock.instances).toHaveLength(1);
    expect(player.destroy).not.toHaveBeenCalled();
    view.unmount();
  });

  it('clamps non-finite FLV duration via mediaDurationSecs and emits seek directly', async () => {
    const flvOptions: UsePlayerPlaybackOptions = {
      ...defaultOptions,
      url: 'https://media.example/recording.flv',
      title: 'recording.flv',
      mediaType: 'flv',
      mediaDurationSecs: 180,
    };
    const view = render(<PlaybackHarness {...flvOptions} />);
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    player.video.duration = Number.POSITIVE_INFINITY;
    player.video.readyState = 4;
    const seekEvents: number[] = [];
    player.on('seek', (currentTime) => {
      seekEvents.push(currentTime as number);
    });
    act(() => player.emit('video:loadedmetadata'));

    view.rerender(
      <PlaybackHarness
        {...flvOptions}
        seekRequest={{ timeSecs: 250, id: 1 }}
      />,
    );
    expect(player.seekCalls).toEqual([]);
    expect(player.video.currentTime).toBe(179);
    expect(seekEvents).toEqual([179]);
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-status',
      'buffering',
    );
    expect(artplayerMock.instances).toHaveLength(1);

    view.rerender(
      <PlaybackHarness {...flvOptions} seekRequest={{ timeSecs: 0, id: 2 }} />,
    );
    expect(player.video.currentTime).toBe(0);
    expect(seekEvents).toEqual([179, 0]);
    expect(artplayerMock.instances).toHaveLength(1);
    view.unmount();
  });

  it('defers a seekRequest arriving before loadedmetadata and overrides initialSeekSecs once metadata loads', async () => {
    const view = render(
      <PlaybackHarness
        {...defaultOptions}
        initialSeekSecs={60}
        seekRequest={null}
      />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    player.video.duration = 600;
    player.video.readyState = 0;

    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        initialSeekSecs={60}
        seekRequest={{ timeSecs: 210, id: 1 }}
      />,
    );
    expect(player.seekCalls).toEqual([]);

    player.video.readyState = 1;
    act(() => player.emit('video:loadedmetadata'));
    expect(player.seekCalls).toEqual([210]);
    expect(player.video.currentTime).toBe(210);

    // Rerendering after metadata load with the already-applied id does not double-seek.
    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        initialSeekSecs={60}
        seekRequest={{ timeSecs: 210, id: 1 }}
      />,
    );
    expect(player.seekCalls).toEqual([210]);
    view.unmount();
  });

  it('ignores seekRequest on live streams', async () => {
    const view = render(
      <PlaybackHarness
        {...defaultOptions}
        isLive
        seekRequest={{ timeSecs: 90, id: 1 }}
      />,
    );
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(1));
    const player = artplayerMock.instances[0]!;
    player.video.readyState = 4;

    act(() => {
      player.emit('video:loadedmetadata');
      player.emit('ready');
    });
    expect(player.seekCalls).toEqual([]);

    view.rerender(
      <PlaybackHarness
        {...defaultOptions}
        isLive
        seekRequest={{ timeSecs: 150, id: 2 }}
      />,
    );
    expect(player.seekCalls).toEqual([]);
    view.unmount();
  });
});

describe('HEVC in a browser that cannot play it', () => {
  const HEVC = 'hvc1.1.6.L123.B0';
  const recording: UsePlayerPlaybackOptions = {
    ...defaultOptions,
    url: '/api/media/1/content?token=old',
    h264PlaylistUrl: '/api/media/1/h264/playlist.m3u8?token=old',
  };
  const liveFlv: UsePlayerPlaybackOptions = {
    ...defaultOptions,
    url: 'https://cdn.example/live.flv',
    sourceUrl: 'https://source.example/room',
    mediaType: 'flv',
    isLive: true,
  };

  /** Runs what the player listens with, as the engine would. */
  function engineEvent(
    engine: { on: ReturnType<typeof vi.fn> } | undefined,
    name: string,
    ...args: unknown[]
  ) {
    act(() => {
      for (const [event, listener] of engine!.on.mock.calls)
        if (event === name) (listener as (...args: unknown[]) => void)(...args);
    });
  }
  const players = (count: number) =>
    waitFor(() => expect(artplayerMock.instances).toHaveLength(count));
  const playedUrl = () => {
    const { options } = artplayerMock.instances.at(-1)!;
    return new URL(options.url as string, 'https://app.example');
  };

  beforeEach(() => {
    hevcSupport.value = false;
    artplayerMock.instances.length = 0;
    hlsMock.instances.length = 0;
    hlsMock.support.value = true;
    mpegtsMock.players.length = 0;
    converterMock.mockReset();
  });

  it('continues a recording with sound but no picture as converted video', async () => {
    const view = render(<PlaybackHarness {...recording} />);
    await players(1);
    const original = artplayerMock.instances[0]!;
    original.video.videoWidth = 0;
    original.video.currentTime = 300;
    act(() => original.emit('video:playing'));

    await players(2);
    expect(original.destroy).toHaveBeenCalledOnce();
    expect(playedUrl().pathname).toBe('/api/media/1/h264/playlist.m3u8');
    const converted = artplayerMock.instances[1]!;
    act(() => converted.emit('video:loadedmetadata'));
    expect(converted.seekCalls).toEqual([300]);

    // Its segments carry the token of the playlist, which expires as well.
    converted.video.currentTime = 400;
    act(() => converted.emit('video:timeupdate'));
    view.rerender(
      <PlaybackHarness
        {...recording}
        url="/api/media/1/content?token=new"
        h264PlaylistUrl="/api/media/1/h264/playlist.m3u8?token=new"
      />,
    );
    engineEvent(hlsMock.instances[0], 'error', 'error', {
      fatal: true,
      type: 'networkError',
      response: { code: 401 },
    });
    await players(3);
    expect(playedUrl().href).toContain('/h264/playlist.m3u8?token=new');
    act(() => artplayerMock.instances[2]!.emit('video:loadedmetadata'));
    expect(artplayerMock.instances[2]!.seekCalls).toEqual([400]);
  });

  it('converts a recording that the browser refuses, and reports it when that fails', async () => {
    const view = render(<PlaybackHarness {...recording} />);
    await players(1);
    failMedia(artplayerMock.instances[0]!, 4);

    await players(2);
    expect(playedUrl().pathname).toBe('/api/media/1/h264/playlist.m3u8');
    engineEvent(hlsMock.instances[0], 'parsed', 'parsed');
    engineEvent(hlsMock.instances[0], 'error', 'error', {
      fatal: true,
      type: 'networkError',
      response: { code: 500 },
    });
    await waitFor(() =>
      expect(view.container.firstElementChild).toHaveAttribute(
        'data-error',
        'conversionFailed',
      ),
    );
  });

  it.each([422, 500])(
    'stays with the original when the server has no playlist for it (%i)',
    async (code) => {
      const view = render(<PlaybackHarness {...recording} />);
      await players(1);
      const original = artplayerMock.instances[0]!;
      original.video.videoWidth = 0;
      act(() => original.emit('video:playing'));
      await players(2);
      engineEvent(hlsMock.instances[0], 'error', 'error', {
        fatal: true,
        type: 'networkError',
        response: { code },
      });

      await players(3);
      expect(playedUrl().pathname).toBe('/api/media/1/content');
      const again = artplayerMock.instances[2]!;
      again.video.videoWidth = 0;
      act(() => again.emit('video:playing'));
      expect(artplayerMock.instances).toHaveLength(3);
      expect(view.container.firstElementChild).toHaveAttribute(
        'data-status',
        'playing',
      );
      failMedia(again, 3);
      expect(view.container.firstElementChild).toHaveAttribute(
        'data-error',
        'media',
      );
    },
  );

  it('goes on with the sound of a file that nothing can convert', async () => {
    const view = render(<PlaybackHarness {...defaultOptions} />);
    await players(1);
    const player = artplayerMock.instances[0]!;
    player.video.videoWidth = 0;
    act(() => player.emit('video:playing'));
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-status',
      'playing',
    );
    expect(player.destroy).not.toHaveBeenCalled();
  });

  it('names the FFmpeg that a recording needs, as its playlist answered', async () => {
    const view = render(
      <PlaybackHarness {...recording} mediaType="flv" title="recording.flv" />,
    );
    await players(1);
    engineEvent(mpegtsMock.players[0], 'media_info', { videoCodec: HEVC });
    await players(2);

    const request = new XMLHttpRequest();
    vi.spyOn(request, 'responseText', 'get').mockReturnValue(
      JSON.stringify({
        code: 'HEVC_CONVERSION_UNAVAILABLE',
        message: 'Reading this FLV video needs FFmpeg 8.0 or newer',
        details: { reason: 'ffmpeg_too_old', required_version: '8.0' },
      }),
    );
    engineEvent(hlsMock.instances[0], 'error', 'error', {
      fatal: true,
      type: 'networkError',
      response: { code: 501 },
      networkDetails: request,
    });
    await waitFor(() =>
      expect(view.container.firstElementChild).toHaveAttribute(
        'data-error',
        'hevcFfmpegTooOld',
      ),
    );
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-ffmpeg',
      '8.0',
    );
    expect(converterMock).not.toHaveBeenCalled();
  });

  it('has the proxy convert live FLV, even with a direct connection', async () => {
    const view = render(
      <PlaybackHarness {...liveFlv} connectionMode="direct" />,
    );
    await players(1);
    expect(playedUrl().href).toBe(liveFlv.url);
    engineEvent(mpegtsMock.players[0], 'error', 'MediaError', 'MediaMSEError', {
      code: 9,
      msg: `The type 'video/mp4;codecs=${HEVC}' is unsupported.`,
    });
    // The refused source buffer comes first and must not show as an error.
    expect(view.container.firstElementChild).toHaveAttribute('data-error', '');
    engineEvent(mpegtsMock.players[0], 'media_info', { videoCodec: HEVC });

    await players(2);
    expect(playedUrl().pathname).toBe('/stream-proxy');
    expect(playedUrl().searchParams.get('url')).toBe(liveFlv.url);
    expect(playedUrl().searchParams.get('convert')).toBe('h264');
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-connection',
      'proxy',
    );
  });

  it.each([
    [503, null, 'conversionBusy'],
    [500, null, 'conversionFailed'],
    [501, 'hevc_decoder_missing', 'hevcDecoderMissing'],
    // About the source, not the conversion.
    [502, null, 'upstream'],
  ])(
    'explains why live FLV was not converted (%i, %s)',
    async (code, reason, error) => {
      converterMock.mockResolvedValue({
        flv_unavailable: reason && { reason, required_version: null },
      });
      const view = render(<PlaybackHarness {...liveFlv} codec="hevc,aac" />);
      await players(1);
      expect(playedUrl().searchParams.get('convert')).toBe('h264');
      engineEvent(
        mpegtsMock.players[0],
        'error',
        'NetworkError',
        'HttpStatusCodeInvalid',
        { code },
      );
      await waitFor(() =>
        expect(view.container.firstElementChild).toHaveAttribute(
          'data-error',
          error,
        ),
      );
    },
  );

  it('stops live HLS with a message that its sound does not clear', async () => {
    const view = render(
      <PlaybackHarness {...liveFlv} mediaType="hls" codec="hevc" />,
    );
    await players(1);
    const player = artplayerMock.instances[0]!;
    engineEvent(hlsMock.instances[0], 'codecs', 'codecs', {
      audio: { codec: 'mp4a.40.2' },
      video: { codec: HEVC },
    });
    act(() => player.emit('video:playing'));
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-error',
      'hevc',
    );
    expect(player.destroy).toHaveBeenCalledOnce();

    fireEvent.click(view.getByText('Retry'));
    await players(2);
    engineEvent(hlsMock.instances[1], 'error', 'error', {
      fatal: true,
      type: 'mediaError',
      details: 'incompatible',
      reason: `one or more CODECS in variant not supported: ["${HEVC}"]`,
    });
    expect(view.container.firstElementChild).toHaveAttribute(
      'data-error',
      'hevc',
    );
  });

  it('leaves HEVC alone in a browser that plays it', async () => {
    hevcSupport.value = true;
    render(<PlaybackHarness {...liveFlv} codec="hevc" />);
    await players(1);
    engineEvent(mpegtsMock.players[0], 'media_info', { videoCodec: HEVC });
    await act(async () => {});
    expect(artplayerMock.instances).toHaveLength(1);
    expect(playedUrl().href).toBe(liveFlv.url);
  });
});
