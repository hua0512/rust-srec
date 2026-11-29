import { describe, expect, it } from 'vitest';

import type { DagStepDefinition } from '@/api/schemas';
import {
  appendStep,
  createStepId,
  moveStepBetween,
  orderLinearChain,
  removeStep,
  reorderLinearChain,
  updateStep,
} from '../step-operations';

const steps: DagStepDefinition[] = [
  {
    id: 'download-0',
    step: { type: 'preset', name: 'download' },
    depends_on: [],
  },
  {
    id: 'remux-1',
    step: { type: 'preset', name: 'remux' },
    depends_on: ['download-0'],
  },
  {
    id: 'upload-2',
    step: { type: 'preset', name: 'upload' },
    depends_on: ['remux-1'],
  },
];

describe('pipeline DAG step operations', () => {
  it('renames all dependent references while preserving configuration and dependency edits', () => {
    const branched = [
      ...steps,
      { ...steps[2], id: 'notify', depends_on: ['remux-1', 'download-0'] },
    ];
    const replacement: DagStepDefinition = {
      ...steps[1],
      id: 'converted',
      depends_on: [],
      step: { type: 'inline', processor: 'remux', config: { format: 'mkv' } },
    };
    const result = updateStep(branched, 1, replacement);
    expect(result[1]).toEqual(replacement);
    expect(result[2].depends_on).toEqual(['converted']);
    expect(result[3].depends_on).toEqual(['converted', 'download-0']);
    expect(branched[2].depends_on).toEqual(['remux-1']);
  });

  it.each(['', '   ', 'download-0', 'upload-2'])(
    'rejects invalid ID %j without changing the graph',
    (id) => {
      expect(updateStep(steps, 1, { ...steps[1], id })).toBe(steps);
    },
  );

  it('updates dependency edits when the ID is unchanged', () => {
    const replacement = { ...steps[2], depends_on: ['download-0'] };
    expect(updateStep(steps, 2, replacement)[2]).toEqual(replacement);
  });

  it('reconnects successors to the removed step predecessors', () => {
    const result = removeStep(steps, 'remux-1');

    expect(result).toHaveLength(2);
    expect(result[1]?.depends_on).toEqual(['download-0']);
  });

  it('preserves other dependencies and removes duplicates when bridging', () => {
    const branchedSteps: DagStepDefinition[] = [
      ...steps.slice(0, 2),
      {
        ...steps[2]!,
        depends_on: ['remux-1', 'download-0'],
      },
    ];

    expect(removeStep(branchedSteps, 'remux-1')[1]?.depends_on).toEqual([
      'download-0',
    ]);
  });

  it('creates a unique ID after nodes have been removed', () => {
    const existing = [steps[0]!, steps[2]!];

    expect(createStepId({ type: 'preset', name: 'upload' }, existing)).toBe(
      'upload-3',
    );
  });

  it('appends after the leaf of a linear chain and drops the moved step dependencies', () => {
    const moved: DagStepDefinition = {
      id: 'burn',
      step: { type: 'preset', name: 'burn' },
      depends_on: ['elsewhere'],
      timeout_secs: 60,
    };
    const result = appendStep(steps, moved);
    expect(result.at(-1)).toEqual({ ...moved, depends_on: ['upload-2'] });
  });

  it('appends as a root when the target branches', () => {
    const branched = [
      ...steps,
      { ...steps[2], id: 'notify', depends_on: ['remux-1'] },
    ];
    const result = appendStep(branched, {
      id: 'burn',
      step: { type: 'preset', name: 'burn' },
    });
    expect(result.at(-1)?.depends_on).toEqual([]);
  });

  it('renames an appended step whose ID the target already uses', () => {
    const result = appendStep(steps, {
      id: 'remux-1',
      step: { type: 'preset', name: 'remux' },
    });
    expect(new Set(result.map((step) => step.id)).size).toBe(result.length);
    expect(result.at(-1)?.depends_on).toEqual(['upload-2']);
  });

  it('moves nothing when the source stage has no such step', () => {
    expect(moveStepBetween(steps, [], 'missing')).toBeNull();
  });

  it('orders a linear chain by depends_on and rewrites dependencies on reorder', () => {
    // Deliberately store steps out of execution order to prove ordering follows depends_on.
    const scrambled = [steps[2]!, steps[0]!, steps[1]!];
    expect(orderLinearChain(scrambled)?.map((step) => step.id)).toEqual([
      'download-0',
      'remux-1',
      'upload-2',
    ]);

    const reordered = reorderLinearChain(scrambled, 2, 0);
    expect(
      reordered.map((step) => ({ id: step.id, deps: step.depends_on })),
    ).toEqual([
      { id: 'upload-2', deps: [] },
      { id: 'download-0', deps: ['upload-2'] },
      { id: 'remux-1', deps: ['download-0'] },
    ]);
  });

  it('refuses to reorder branching, multi-root, or cyclic graphs', () => {
    const fanOut: DagStepDefinition[] = [
      steps[0]!,
      { ...steps[1]!, depends_on: ['download-0'] },
      { ...steps[2]!, depends_on: ['download-0'] },
    ];
    const multiRoot: DagStepDefinition[] = [
      steps[0]!,
      { ...steps[1]!, depends_on: [] },
    ];
    const cyclic: DagStepDefinition[] = [
      { ...steps[0]!, depends_on: ['remux-1'] },
      { ...steps[1]!, depends_on: ['download-0'] },
    ];
    // Has a valid root (`download-0`), so only the length check catches the disconnected cycle.
    const rootedWithDisconnectedCycle: DagStepDefinition[] = [
      steps[0]!,
      { ...steps[1]!, depends_on: ['upload-2'] },
      { ...steps[2]!, depends_on: ['remux-1'] },
    ];
    expect(orderLinearChain(fanOut)).toBeNull();
    expect(orderLinearChain(multiRoot)).toBeNull();
    expect(orderLinearChain(cyclic)).toBeNull();
    expect(orderLinearChain(rootedWithDisconnectedCycle)).toBeNull();
    expect(reorderLinearChain(fanOut, 0, 2)).toBe(fanOut);
    expect(reorderLinearChain(multiRoot, 0, 1)).toBe(multiRoot);
  });

  it('inserts a cross-stage moved step at targetIndex, rewires linear dependencies, and deduplicates colliding IDs', () => {
    const target: DagStepDefinition[] = [
      {
        id: 'upload-0',
        step: { type: 'preset', name: 'upload' },
        depends_on: [],
      },
      {
        id: 'delete-1',
        step: { type: 'preset', name: 'delete' },
        depends_on: ['upload-0'],
      },
    ];
    const moved = moveStepBetween(steps, target, 'remux-1', 0);
    expect(moved).not.toBeNull();
    expect(
      moved!.from.map((step) => ({ id: step.id, deps: step.depends_on })),
    ).toEqual([
      { id: 'download-0', deps: [] },
      { id: 'upload-2', deps: ['download-0'] },
    ]);
    expect(
      moved!.to.map((step) => ({ id: step.id, deps: step.depends_on })),
    ).toEqual([
      { id: 'remux-1', deps: [] },
      { id: 'upload-0', deps: ['remux-1'] },
      { id: 'delete-1', deps: ['upload-0'] },
    ]);

    // When target already has the same step ID, insertStepAt renames the moved step and wires it.
    const collidingTarget: DagStepDefinition[] = [
      {
        id: 'remux-1',
        step: { type: 'preset', name: 'remux' },
        depends_on: [],
      },
      {
        id: 'delete-1',
        step: { type: 'preset', name: 'delete' },
        depends_on: ['remux-1'],
      },
    ];
    const deduped = moveStepBetween(steps, collidingTarget, 'remux-1', 1);
    expect(deduped).not.toBeNull();
    const ids = deduped!.to.map((step) => step.id);
    expect(new Set(ids).size).toBe(3);
    expect(deduped!.to[1]?.depends_on).toEqual(['remux-1']);
    expect(deduped!.to[2]?.depends_on).toEqual([ids[1]]);
  });
});
