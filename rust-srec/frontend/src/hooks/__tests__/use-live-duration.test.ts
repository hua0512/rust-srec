import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useLiveDuration } from '../use-live-duration';

describe('useLiveDuration', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(document, 'hidden', {
      configurable: true,
      value: false,
    });
  });

  it('ticks smoothly between infrequent server updates and caps runaway extrapolation', () => {
    const { result } = renderHook(
      ({ id, secs, active }) => useLiveDuration(id, secs, active),
      { initialProps: { id: 'dl-1', secs: 10.2, active: true } },
    );

    expect(result.current).toBe(10);

    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(result.current).toBe(13);

    // Local extrapolation caps at +10 s when backend stops reporting.
    act(() => {
      vi.advanceTimersByTime(30_000);
    });
    expect(result.current).toBe(20);
  });

  it('stays monotonic across minor server lag and resets when downloadId changes', () => {
    const { result, rerender } = renderHook(
      ({ id, secs, active }) => useLiveDuration(id, secs, active),
      { initialProps: { id: 'dl-1', secs: 20, active: true } },
    );

    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(result.current).toBe(23);

    // Server arrives slightly behind local clock (22.4 s) — must not step back.
    rerender({ id: 'dl-1', secs: 22.4, active: true });
    expect(result.current).toBe(23);

    // New download resets cleanly.
    rerender({ id: 'dl-2', secs: 2.1, active: true });
    expect(result.current).toBe(2);
  });

  it('pauses ticking in a hidden tab and catches up on visibility restore', () => {
    const { result } = renderHook(() => useLiveDuration('dl-1', 5, true));
    expect(result.current).toBe(5);

    Object.defineProperty(document, 'hidden', {
      configurable: true,
      value: true,
    });
    act(() => {
      vi.advanceTimersByTime(4000);
    });
    expect(result.current).toBe(5);

    Object.defineProperty(document, 'hidden', {
      configurable: true,
      value: false,
    });
    act(() => {
      document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(result.current).toBe(9);
  });
});
