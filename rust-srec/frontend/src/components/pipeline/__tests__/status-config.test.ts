import { describe, expect, it } from 'vitest';

import { DagStepSchema } from '@/api/schemas';
import { jobDisplayStatus, stepDisplayStatus } from '../status-config';

function step(fields: Record<string, unknown>) {
  return DagStepSchema.parse({
    step_id: 'remux',
    depends_on: [],
    outputs: [],
    ...fields,
  });
}

describe('outcome display states', () => {
  it('derives a completed step state from its outcome only', () => {
    expect(
      stepDisplayStatus(
        step({ status: 'COMPLETED', outcome: 'nothing_to_do' }),
      ),
    ).toBe('DONE_NOTHING_TO_DO');
    expect(
      stepDisplayStatus(step({ status: 'FAILED', outcome: 'nothing_to_do' })),
    ).toBe('FAILED');
  });

  it('sets a failure the workflow went on after apart from one that stopped it', () => {
    expect(
      stepDisplayStatus(
        step({ status: 'FAILED', continued_after_failure: true }),
      ),
    ).toBe('FAILED_CONTINUED');
    expect(
      stepDisplayStatus(
        step({ status: 'FAILED', continued_after_failure: false }),
      ),
    ).toBe('FAILED');
  });

  it('shows runs without a known outcome as completed', () => {
    expect(stepDisplayStatus(step({ status: 'COMPLETED' }))).toBe('COMPLETED');
    expect(
      stepDisplayStatus(step({ status: 'COMPLETED', outcome: 'from_newer' })),
    ).toBe('COMPLETED');
  });

  it('keeps a scheduled retry ahead of any outcome', () => {
    expect(
      jobDisplayStatus({
        status: 'FAILED',
        outcome: 'partially_skipped',
        retry_after: '2026-11-28T12:00:00Z',
      }),
    ).toBe('RETRYING');
    expect(
      jobDisplayStatus({ status: 'COMPLETED', outcome: 'partially_skipped' }),
    ).toBe('PARTIALLY_SKIPPED');
  });
});
