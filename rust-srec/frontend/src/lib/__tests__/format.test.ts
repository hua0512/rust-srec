import { describe, expect, it } from 'vitest';
import { formatLocalizedDuration } from '../datetime';
import {
  formatBytes,
  formatBytesParts,
  formatDuration,
  formatSpeed,
} from '../format';

describe('formatBytes / formatSpeed edge cases', () => {
  it('handles sub-byte interpolated values and keeps whole bytes as integers', () => {
    expect(formatBytesParts(0.4)).toEqual({ value: '0', unit: 'B' });
    expect(formatBytesParts(0.6)).toEqual({ value: '1', unit: 'B' });
    expect(formatBytesParts(512, { fixedDecimals: true })).toEqual({
      value: '512',
      unit: 'B',
    });
    expect(formatBytes(0.4, { nullValue: '-' })).toBe('-');
    expect(formatSpeed(0.4, { nullValue: '-' })).toBe('-');
    expect(formatSpeed(-5)).toBe('0 B/s');
    expect(formatSpeed(Number.NaN)).toBe('0 B/s');
  });

  it('promotes values that round up to 1024 into the next unit', () => {
    expect(formatBytesParts(1023.6, { fixedDecimals: true })).toEqual({
      value: '1.00',
      unit: 'KB',
    });
    expect(formatBytesParts(1023.999 * 1024, { fixedDecimals: true })).toEqual({
      value: '1.00',
      unit: 'MB',
    });
  });
});

describe('durations', () => {
  it('carries a rounded-up second into the next unit', () => {
    expect(formatDuration(59.4)).toBe('59.4s');
    expect(formatDuration(59.6)).toBe('1m');
    expect(formatDuration(119.6)).toBe('2m');
    expect(formatDuration(3599.7)).toBe('1h');
    expect(formatLocalizedDuration(119.6)).toBe('2m');
  });

  it('shows seconds from an hour on only when asked', () => {
    expect(formatDuration(3725)).toBe('1h 2m');
    expect(formatDuration(3605, { showSeconds: true })).toBe('1h 5s');
    expect(formatLocalizedDuration(3725)).toBe('1h 2m');
    expect(formatLocalizedDuration(3605, 'en', { showSeconds: true })).toBe(
      '1h 5s',
    );
  });
});
