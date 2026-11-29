import { describe, expect, it } from 'vitest';

import { resolveRecordDanmu } from '../use-effective-record-danmu';

const loaded = (value: boolean | null) => ({ loaded: true, value });
const pending = { loaded: false, value: undefined };

describe('effective Record Danmu', () => {
  it('lets the form value override every inherited layer', () => {
    expect(resolveRecordDanmu(false, [loaded(true), pending])).toBe(false);
    expect(resolveRecordDanmu(true, [pending])).toBe(true);
  });

  it('takes the most specific set layer, skipping layers that inherit', () => {
    expect(
      resolveRecordDanmu(null, [loaded(null), loaded(false), loaded(true)]),
    ).toBe(false);
    expect(
      resolveRecordDanmu(undefined, [loaded(null), loaded(null), loaded(true)]),
    ).toBe(true);
  });

  it('stays unknown while a layer the answer depends on is not loaded', () => {
    expect(
      resolveRecordDanmu(null, [loaded(null), pending, loaded(false)]),
    ).toBe(undefined);
    // A later layer still loading does not matter once an earlier one is set.
    expect(resolveRecordDanmu(null, [loaded(false), pending])).toBe(false);
    expect(resolveRecordDanmu(null, [])).toBe(undefined);
  });
});
