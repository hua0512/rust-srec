import { describe, expect, it } from 'vitest';
import type { DagStepDefinition } from '@/api/schemas';
import {
  readOverrideSlot,
  resolveEffectiveStage,
  type LoadedPipelineLayer,
} from '../use-effective-pipelines';

const step = (id: string): DagStepDefinition => ({
  id,
  step: { type: 'preset', name: id },
  depends_on: [],
});

const dag = (ids: string[]) => ({
  name: 'pipeline',
  steps: ids.map(step),
});

describe('resolveEffectiveStage', () => {
  it('uses own steps over every parent layer even while parents are still loading', () => {
    const pending: LoadedPipelineLayer = {
      status: 'loading',
      value: undefined,
      source: { kind: 'template', id: 'tpl-1', name: 'Default' },
    };
    const result = resolveEffectiveStage(dag(['remux']), 'null', [pending]);
    expect(result.inherits).toBe(false);
    expect(result.loading).toBe(false);
    expect(result.unknownParent).toBe(false);
    expect(result.source).toEqual({ kind: 'own' });
    expect(result.steps.map((s) => s.id)).toEqual(['remux']);
  });

  it('picks the most specific parent layer that defines a DAG, skipping null parents and ignoring later loading layers', () => {
    const layers: LoadedPipelineLayer[] = [
      {
        status: 'loaded',
        value: null,
        source: {
          kind: 'template_override',
          id: 'tpl-1',
          name: 'Main',
          platformName: 'bilibili',
        },
      },
      {
        status: 'loaded',
        value: JSON.stringify(dag(['burn'])),
        source: { kind: 'template', id: 'tpl-1', name: 'Main' },
      },
      {
        status: 'loading',
        value: undefined,
        source: { kind: 'platform', id: 'plat-1' },
      },
      {
        status: 'loaded',
        value: dag(['upload']),
        source: { kind: 'global' },
      },
    ];
    const result = resolveEffectiveStage(null, 'null', layers);
    expect(result.inherits).toBe(true);
    expect(result.loading).toBe(false);
    expect(result.unknownParent).toBe(false);
    expect(result.source).toEqual({
      kind: 'template',
      id: 'tpl-1',
      name: 'Main',
    });
    expect(result.steps.map((s) => s.id)).toEqual(['burn']);
  });

  it('stops at an explicit empty DAG instead of falling through to lower layers', () => {
    const layers: LoadedPipelineLayer[] = [
      {
        status: 'loaded',
        value: dag([]),
        source: { kind: 'platform', id: 'plat-1', name: 'bilibili' },
      },
      {
        status: 'loaded',
        value: dag(['upload']),
        source: { kind: 'global' },
      },
    ];
    const result = resolveEffectiveStage(null, 'null', layers);
    expect(result.inherits).toBe(true);
    expect(result.loading).toBe(false);
    expect(result.unknownParent).toBe(false);
    expect(result.steps).toEqual([]);
    expect(result.source).toEqual({ kind: 'none' });
  });

  it('stays loading while a parent layer the answer depends on has not loaded', () => {
    const layers: LoadedPipelineLayer[] = [
      {
        status: 'loaded',
        value: null,
        source: { kind: 'template', id: 'tpl-1' },
      },
      {
        status: 'loading',
        value: undefined,
        source: { kind: 'platform', id: 'p-1' },
      },
      { status: 'loaded', value: dag(['upload']), source: { kind: 'global' } },
    ];
    const result = resolveEffectiveStage(null, 'null', layers);
    expect(result.inherits).toBe(true);
    expect(result.loading).toBe(true);
    expect(result.unknownParent).toBe(false);
    expect(result.steps).toEqual([]);
  });

  it('reports unknownParent without getting stuck loading when an ancestor layer cannot be queried', () => {
    const layers: LoadedPipelineLayer[] = [
      {
        status: 'loaded',
        value: null,
        source: { kind: 'template', id: 'tpl-1' },
      },
      {
        status: 'unknown',
        value: undefined,
        source: { kind: 'platform' },
      },
    ];
    const result = resolveEffectiveStage(null, 'null', layers);
    expect(result.inherits).toBe(true);
    expect(result.loading).toBe(false);
    expect(result.unknownParent).toBe(true);
    expect(result.source).toEqual({ kind: 'none' });
    expect(result.steps).toEqual([]);
  });

  it('matches template platform overrides case-insensitively', () => {
    const overrides = {
      bilibili: {
        pipeline: dag(['remux']),
      },
    };
    expect(readOverrideSlot(overrides, 'Bilibili', 'segment')).toEqual(
      dag(['remux']),
    );
    expect(readOverrideSlot(overrides, 'TWITCH', 'segment')).toBeNull();
  });
});
