import { act, cleanup, render } from '@testing-library/react';
import {
  LiveBandwidthSparkline,
  SPARKLINE_MAX_FRAME_GAP_MS,
  SPARKLINE_SAMPLE_INTERVAL_MS,
  SPARKLINE_VB_H,
  SPARKLINE_VB_W,
  SPARKLINE_WINDOW_MS,
  advanceSparklineState,
  buildSparklineGeometry,
  createSparklineState,
} from '../live-bandwidth-sparkline';
import { useDownloadStore } from '@/store/downloads';

function seedActiveDownload(speedBytesPerSec: bigint) {
  useDownloadStore.getState().setSnapshot(
    [
      {
        meta: {
          downloadId: 'dl-1',
          streamerId: 's-1',
          sessionId: 'sess-1',
          engineType: 'mesio',
          startedAtMs: 0n,
          updatedAtMs: 0n,
          cdnHost: '',
          downloadUrl: '',
        },
        metrics: {
          downloadId: 'dl-1',
          status: 'Downloading',
          bytesDownloaded: 1024n,
          durationSecs: 5,
          speedBytesPerSec,
          segmentsCompleted: 1,
          mediaDurationSecs: 5,
          playbackRatio: 1,
        },
      },
    ],
    [],
  );
}

function mockReducedMotion(matches: boolean) {
  vi.mocked(window.matchMedia).mockReturnValue({
    matches,
    media: '(prefers-reduced-motion: reduce)',
    onchange: null,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
    dispatchEvent: vi.fn(),
  } as unknown as MediaQueryList);
}

describe('live bandwidth sparkline simulation', () => {
  it('eases speed toward target, commits evenly spaced knots, and keeps an off-canvas left anchor', () => {
    const startMs = 1_000;
    const state = createSparklineState(5_000_000, startMs);
    const initialCount = state.knots.length;

    state.targetSpeed = 10_000_000;
    // Advance 200ms in 50ms steps: should smooth without snapping to target yet.
    for (let t = startMs + 50; t <= startMs + 200; t += 50) {
      advanceSparklineState(state, t);
    }
    expect(state.displaySpeed).toBeGreaterThan(5_000_000);
    expect(state.displaySpeed).toBeLessThan(10_000_000);
    expect(state.knots).toHaveLength(initialCount);

    // Advance across several full sample intervals so knots are committed and evicted.
    for (let t = startMs + 250; t <= startMs + 4_000; t += 50) {
      advanceSparklineState(state, t);
    }
    for (let i = 1; i < state.knots.length; i++) {
      expect(state.knots[i].timeMs - state.knots[i - 1].timeMs).toBe(
        SPARKLINE_SAMPLE_INTERVAL_MS,
      );
    }
    // Leftmost knot stays at or beyond the left viewport boundary.
    expect(state.knots[0].timeMs).toBeLessThanOrEqual(
      state.lastFrameMs - SPARKLINE_WINDOW_MS,
    );

    const geometry = buildSparklineGeometry(state, state.lastFrameMs);
    expect(geometry.linePath).toContain(`${SPARKLINE_VB_W.toFixed(2)},`);
    expect(geometry.dotY).toBeGreaterThanOrEqual(3.5);
    expect(geometry.dotY).toBeLessThanOrEqual(SPARKLINE_VB_H - 3.5);
  });

  it('prevents tiny throughput jitter from blowing up the vertical scale while framing real spikes', () => {
    const t0 = 10_000;
    const state = createSparklineState(7_000_000, t0);
    const midY = SPARKLINE_VB_H * 0.5;

    // A 1 KB/s wobble on a 7 MB/s stream (<0.02%) should stay near center.
    state.targetSpeed = 7_001_000;
    advanceSparklineState(state, t0 + SPARKLINE_SAMPLE_INTERVAL_MS, true);
    const calmGeometry = buildSparklineGeometry(state, state.lastFrameMs);
    expect(Math.abs(calmGeometry.dotY - midY)).toBeLessThan(0.5);

    // A real 2x surge should move meaningfully upward and stay inside vertical bounds.
    state.targetSpeed = 14_000_000;
    const spikeEnd = state.lastFrameMs + 1_000;
    for (let t = state.lastFrameMs + 50; t <= spikeEnd; t += 50) {
      advanceSparklineState(state, t);
    }
    const spikeGeometry = buildSparklineGeometry(state, state.lastFrameMs);
    expect(spikeGeometry.dotY).toBeLessThan(midY - 3);
    expect(spikeGeometry.dotY).toBeGreaterThanOrEqual(3.5);
  });

  it('re-anchors cleanly after long pauses instead of backfilling stale knots', () => {
    const state = createSparklineState(2_000_000, 1_000);
    state.targetSpeed = 8_000_000;

    advanceSparklineState(state, 1_000 + SPARKLINE_MAX_FRAME_GAP_MS + 60_000);

    expect(state.displaySpeed).toBe(8_000_000);
    expect(state.knots.every((knot) => knot.value === 8_000_000)).toBe(true);
    expect(state.knots.length).toBeLessThanOrEqual(
      Math.ceil(SPARKLINE_WINDOW_MS / SPARKLINE_SAMPLE_INTERVAL_MS) + 2,
    );
  });
});

describe('LiveBandwidthSparkline lifecycle', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useDownloadStore.getState().clearAll();
  });

  afterEach(() => {
    cleanup();
    useDownloadStore.getState().clearAll();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    vi.mocked(window.matchMedia).mockImplementation(
      (query: string) =>
        ({
          matches: false,
          media: query,
          onchange: null,
          addListener: vi.fn(),
          removeListener: vi.fn(),
          addEventListener: vi.fn(),
          removeEventListener: vi.fn(),
          dispatchEvent: vi.fn(),
        }) as unknown as MediaQueryList,
    );
  });

  it('schedules no animation frames while idle and pauses/resumes across document visibility changes', () => {
    mockReducedMotion(false);
    const rafCallbacks = new Map<number, FrameRequestCallback>();
    let nextId = 1;
    const requestRaf = vi.fn((cb: FrameRequestCallback) => {
      const id = nextId++;
      rafCallbacks.set(id, cb);
      return id;
    });
    const cancelRaf = vi.fn((id: number) => {
      rafCallbacks.delete(id);
    });
    vi.stubGlobal('requestAnimationFrame', requestRaf);
    vi.stubGlobal('cancelAnimationFrame', cancelRaf);

    const { rerender, container } = render(
      <LiveBandwidthSparkline
        active={false}
        toneClass="text-emerald-500"
        dotClass="bg-emerald-500"
      />,
    );
    expect(requestRaf).not.toHaveBeenCalled();

    seedActiveDownload(5_000_000n);
    rerender(
      <LiveBandwidthSparkline
        active
        toneClass="text-emerald-500"
        dotClass="bg-emerald-500"
      />,
    );
    expect(requestRaf).toHaveBeenCalledTimes(1);

    const pathBefore = container.querySelectorAll('path')[1]?.getAttribute('d');
    act(() => {
      seedActiveDownload(9_000_000n);
      const pending = [...rafCallbacks.entries()];
      rafCallbacks.clear();
      for (const [, cb] of pending) cb(performance.now() + 200);
    });
    const pathAfter = container.querySelectorAll('path')[1]?.getAttribute('d');
    expect(pathAfter).not.toBe(pathBefore);

    // Hiding the document cancels the scheduled frame and stops scheduling more.
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    act(() => {
      document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(cancelRaf).toHaveBeenCalled();
    expect(rafCallbacks.size).toBe(0);

    // Returning to the tab resumes the loop.
    hidden.mockReturnValue(false);
    act(() => {
      document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(rafCallbacks.size).toBe(1);
  });

  it('uses a discrete interval instead of requestAnimationFrame when reduced motion is enabled', () => {
    mockReducedMotion(true);
    const requestRaf = vi.fn();
    vi.stubGlobal('requestAnimationFrame', requestRaf);

    seedActiveDownload(4_000_000n);
    const { container } = render(
      <LiveBandwidthSparkline
        active
        toneClass="text-emerald-500"
        dotClass="bg-emerald-500"
      />,
    );
    expect(requestRaf).not.toHaveBeenCalled();

    const lineBefore = container.querySelectorAll('path')[1]?.getAttribute('d');
    act(() => {
      seedActiveDownload(10_000_000n);
      vi.advanceTimersByTime(SPARKLINE_SAMPLE_INTERVAL_MS);
    });
    const lineAfter = container.querySelectorAll('path')[1]?.getAttribute('d');
    expect(lineAfter).not.toBe(lineBefore);
    expect(requestRaf).not.toHaveBeenCalled();
  });
});
