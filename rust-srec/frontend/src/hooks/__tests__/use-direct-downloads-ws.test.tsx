import { act, renderHook } from '@testing-library/react';
import { directDownloadQueryKeys } from '@/api/direct-downloads';
import { MockWebSocket } from '@/test/mock-websocket';
import { newQueryClient, providersWrapper } from '@/test/render';
import { useDirectDownloadsWs } from '../use-direct-downloads-ws';
import { PROGRESS_FLUSH_MS } from '../use-progress-flush';

vi.mock('@/server/functions/direct-downloads', () => ({
  listDirectDownloads: vi.fn(),
  getDirectDownloadStats: vi.fn(),
}));

function progress(id: string, bytes: number) {
  return JSON.stringify({
    type: 'progress',
    id,
    bytes_downloaded: bytes,
    duration_secs: 1,
    media_duration_secs: 1,
    speed_bytes_per_sec: 10,
    segments_completed: 0,
  });
}

describe('useDirectDownloadsWs', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    MockWebSocket.instances = [];
    vi.stubGlobal('WebSocket', MockWebSocket);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  function connect() {
    const client = newQueryClient();
    let renders = 0;
    const { result } = renderHook(
      () => {
        renders += 1;
        return useDirectDownloadsWs('token');
      },
      { wrapper: providersWrapper(client) },
    );
    const [socket] = MockWebSocket.instances;
    act(() => socket.emitOpen());
    return { client, result, socket, renderCount: () => renders };
  }

  const flush = () =>
    act(() => {
      vi.advanceTimersByTime(PROGRESS_FLUSH_MS);
    });

  it('applies the ticks of one window in a single update', () => {
    const { result, socket, renderCount } = connect();
    const before = renderCount();

    act(() => {
      socket.emitMessage(progress('a', 1));
      socket.emitMessage(progress('b', 2));
    });
    act(() => socket.emitMessage(progress('a', 3)));
    expect(renderCount()).toBe(before);

    flush();
    expect(renderCount()).toBe(before + 1);
    expect(result.current.liveMetrics.a.bytes_downloaded).toBe(3);
    expect(result.current.liveMetrics.b.bytes_downloaded).toBe(2);
  });

  it('gives way to the polled figures when the socket drops', () => {
    const { client, result, socket } = connect();
    client.setQueryData(directDownloadQueryKeys.stats(), {});
    act(() => socket.emitMessage(progress('a', 1)));
    flush();
    act(() => socket.emitMessage(progress('a', 2)));

    act(() => socket.emitClose(1006));
    flush();

    expect(result.current.liveMetrics).toEqual({});
    expect(
      client.getQueryState(directDownloadQueryKeys.stats())?.isInvalidated,
    ).toBe(true);
  });
});
