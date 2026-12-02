import { describe, expect, it } from 'vitest';
import { formatBytes, formatBytesParts, formatSpeed } from '../format';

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
