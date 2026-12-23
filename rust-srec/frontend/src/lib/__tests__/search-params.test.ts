import { describe, expect, it } from 'vitest';
import { z } from 'zod';

import { searchParamsValidator } from '../search-params';

const validate = searchParamsValidator({
  q: z.string().optional(),
  page: z.number().int().min(0).optional(),
  size: z.number().int().positive().optional(),
});

describe('searchParamsValidator', () => {
  it('omits absent fields rather than storing undefined', () => {
    expect(Object.keys(validate({ q: 'clip' }))).toEqual(['q']);
  });

  // The whole point: one bad field used to throw and take the route's error
  // component with it, losing the parameters that were fine.
  it('drops only the fields that fail and keeps the rest', () => {
    expect(validate({ q: 'clip', page: 'abc', size: 24 })).toEqual({
      q: 'clip',
      size: 24,
    });
  });

  it('ignores unknown parameters', () => {
    expect(validate({ q: 'clip', utm_source: 'newsletter' })).toEqual({
      q: 'clip',
    });
  });

  it('retains a field default when the value is absent', () => {
    const withDefault = searchParamsValidator({
      size: z.number().int().positive().optional().default(24),
    });
    expect(withDefault({})).toEqual({ size: 24 });
    expect(withDefault({ size: 'nope' })).toEqual({ size: 24 });
  });
});
