import { describe, expect, it } from 'vitest';
import type { LintReportEntry } from '@/api/schemas';
import { entryKey } from '../use-lint-report';

function entry(overrides: Partial<LintReportEntry>): LintReportEntry {
  return {
    scope_kind: 'template',
    scope_id: 'tpl-1',
    scope_name: 'Standard',
    stage: 'segment',
    issues: [
      {
        code: 'stage_mismatch',
        severity: 'warning',
        step_id: 'burn',
        params: { suggested_stage: 'paired' },
        message: 'Stage mismatch',
      },
    ],
    ...overrides,
  };
}

describe('entryKey', () => {
  it('distinguishes per-platform overrides and reacts to warning code changes regardless of order', () => {
    const base = entry({});
    const huya = entry({ scope_name: 'Standard (huya)', platform: 'huya' });
    const bilibili = entry({
      scope_name: 'Standard (bilibili)',
      platform: 'bilibili',
    });
    expect(
      new Set([entryKey(base), entryKey(huya), entryKey(bilibili)]).size,
    ).toBe(3);

    const warnA = {
      code: 'stage_mismatch',
      severity: 'warning' as const,
      step_id: 'a',
      params: {},
      message: 'a',
    };
    const warnB = {
      code: 'receives_nothing',
      severity: 'warning' as const,
      step_id: 'b',
      params: {},
      message: 'b',
    };
    const twoA = entry({ issues: [warnB, warnA] });
    const twoB = entry({ issues: [warnA, warnB] });
    expect(entryKey(twoA)).toBe(entryKey(twoB));
    expect(entryKey(twoA)).not.toBe(entryKey(base));
  });
});
