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
    static Events = { ERROR: 'error' };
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
      Events: { ERROR: 'error' },
    },
    players,
    createPlayer,
  };
});
vi.mock('mpegts.js', () => ({ default: mpegtsMock.module }));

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

function PlaybackHarness(options: UsePlayerPlaybackOptions) {
  const playback = usePlayerPlayback(options);
  return (
    <div
      ref={playback.containerRef}
      data-error={playback.error ?? ''}
      data-loading={String(playback.loading)}
      data-status={playback.status}
      data-connection={playback.connection}
      data-buffer={playback.statistics?.bufferSeconds ?? ''}
      data-presets={String(playback.supportsLivePresets)}
    >
      <button onClick={playback.reload}>Retry</button>
    </div>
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
    player.video.error = { code: 3 };
    act(() =>
      player.emit('error', new Error('https://media.example/?token=secret')),
    );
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
    player.video.error = { code: 2 };
    act(() => {
      player.emit('video:timeupdate');
      player.emit('error', new Error('refused'));
    });
    await waitFor(() => expect(artplayerMock.instances).toHaveLength(2));
    const resumed = artplayerMock.instances[1]!;
    expect(resumed.options.url).toBe('/api/media/1/content?token=new');
    act(() => resumed.emit('video:loadedmetadata'));
    expect(resumed.seekCalls).toEqual([300]);

    // The current token failing too is a real error.
    resumed.video.error = { code: 2 };
    act(() => resumed.emit('error', new Error('refused')));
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
    player.video.error = { code: 3 };
    act(() => player.emit('error', new Error('decode')));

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
