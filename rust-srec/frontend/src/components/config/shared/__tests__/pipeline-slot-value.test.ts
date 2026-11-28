import { describe, expect, it } from 'vitest';
import type { DagStepDefinition } from '@/api/schemas';
import {
  planStepMove,
  readSlotSteps,
  undoStepMove,
  type SlotStorage,
} from '../pipeline-slot-value';

const override: SlotStorage = {
  mode: 'json',
  dagName: 'pipeline',
  emptyValue: 'null',
};
const burn: DagStepDefinition = {
  id: 'burn',
  step: { type: 'preset', name: 'burn' },
  depends_on: [],
};
const slot = (steps: DagStepDefinition[]) =>
  JSON.stringify({ name: 'pipeline', steps });

describe('moving a step between stage fields', () => {
  it('clears an emptied override, replaces inheritance, and undoes to the raw values', () => {
    const previous = { from: slot([burn]), to: null };
    const moved = planStepMove(previous, 'burn', {
      from: override,
      to: override,
    });

    // The last step leaving an override sends it back to inheriting.
    expect(moved?.from).toBeNull();
    // The inherited target becomes an override holding only the moved step.
    expect(readSlotSteps(moved?.to)).toEqual([burn]);
    expect(moved?.replacesInherited).toBe(true);

    if (!moved) throw new Error('not moved');
    expect(undoStepMove(moved, moved, previous)).toEqual(previous);
    // An edit made after the move is not thrown away.
    const edited = { from: moved.from, to: slot([]) };
    expect(undoStepMove(edited, moved, previous)).toBeNull();
  });
});
