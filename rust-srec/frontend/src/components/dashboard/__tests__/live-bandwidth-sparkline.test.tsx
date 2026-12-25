import { act, cleanup, render } from '@testing-library/react';
import {
  LiveBandwidthSparkline,
  SPARKLINE_SAMPLE_COUNT,
  SPARKLINE_SAMPLE_INTERVAL_MS,
  SPARKLINE_VB_H,
  buildSparklineGeometry,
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

describe('buildSparklineGeometry', () => {
  it('prevents tiny throughput jitter from blowing up the vertical scale while framing real spikes', () => {
    const midY = SPARKLINE_VB_H * 0.5;
    const steady = Array<number>(SPARKLINE_SAMPLE_COUNT - 1).fill(7_000_000);

    // A 1 KB/s wobble on a 7 MB/s stream (<0.02%) should stay near center.
    const calm = buildSparklineGeometry([...steady, 7_001_000]);
    expect(Math.abs(calm.tipY - midY)).toBeLessThan(0.5);

    // A real 2x surge should move meaningfully upward and stay inside vertical bounds.
    const spike = buildSparklineGeometry([...steady, 14_000_000]);
    expect(spike.tipY).toBeLessThan(midY - 3);
    expect(spike.tipY).toBeGreaterThanOrEqual(3.5);
  });
});

describe('LiveBandwidthSparkline', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useDownloadStore.getState().clearAll();
  });

  afterEach(() => {
    cleanup();
    useDownloadStore.getState().clearAll();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('moves only when it takes a sample and restarts its history when the page is shown again', () => {
    const requestFrame = vi.spyOn(window, 'requestAnimationFrame');
    seedActiveDownload(5_000_000n);
    const { container } = render(
      <LiveBandwidthSparkline
        active
        toneClass="text-emerald-500"
        dotClass="bg-emerald-500"
      />,
    );
    const line = () =>
      container.querySelectorAll('path')[1]?.getAttribute('d') ?? '';
    const tick = () =>
      act(() => {
        vi.advanceTimersByTime(SPARKLINE_SAMPLE_INTERVAL_MS);
      });
    const changeVisibility = () =>
      act(() => {
        document.dispatchEvent(new Event('visibilitychange'));
      });
    const flat = line();

    seedActiveDownload(9_000_000n);
    expect(line()).toBe(flat);
    tick();
    const surged = line();
    expect(surged).not.toBe(flat);

    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    changeVisibility();
    tick();
    expect(line()).toBe(surged);

    hidden.mockReturnValue(false);
    changeVisibility();
    expect(line()).toBe(flat);
    expect(requestFrame).not.toHaveBeenCalled();
  });
});
