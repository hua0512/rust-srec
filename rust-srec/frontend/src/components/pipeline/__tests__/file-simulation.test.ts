import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

import type {
  DagStepDefinition,
  FileKind,
  PipelinePreset,
} from '@/api/schemas';
import { isDestructiveStep, simulateSteps } from '../file-simulation';
import type { PipelineFile } from '../processor-file-effects';

interface FileFlowCase {
  processor: string;
  config: Record<string, unknown>;
  received: FileKind[];
  hands_on: FileKind[];
  removes: boolean;
}

// The backend checks its processors against the same cases.
const cases: FileFlowCase[] = JSON.parse(
  readFileSync(
    resolve(process.cwd(), '../tests/fixtures/step_file_flow.json'),
    'utf8',
  ),
);

const inline = (
  id: string,
  processor: string,
  depends_on: string[] = [],
  config: Record<string, unknown> = {},
): DagStepDefinition => ({
  id,
  step: { type: 'inline', processor, config },
  depends_on,
});

function outputsOf(
  steps: DagStepDefinition[],
  received: FileKind[],
  workflows: Pick<PipelinePreset, 'name' | 'dag'>[] = [],
): PipelineFile[] {
  const files = received.map((kind): PipelineFile => ({ kind }));
  return simulateSteps(steps, files, {
    presets: [],
    workflows,
    parts: 'all',
    files: [...files],
    runs: [],
  }).outputs;
}

const kindsOf = (files: PipelineFile[]) =>
  [...new Set(files.map(({ kind }) => kind))].sort();

describe('simulateSteps', () => {
  it.each(cases)(
    'hands on and removes files as the backend does: $processor $config',
    ({ processor, config, received, hands_on, removes }) => {
      const step = inline('step', processor, [], config);
      const everyKind = hands_on.includes('other');
      expect(kindsOf(outputsOf([step], received))).toEqual(
        everyKind ? ['any'] : [...hands_on].sort(),
      );
      expect(isDestructiveStep(step.step, [])).toBe(removes);
    },
  );

  it('sends the files of a marked step to the next stage, also from inside a workflow', () => {
    const remux = inline('remux', 'remux');
    const sentOn = { ...remux, pass_to_next_stage: true };
    const thumb = inline('thumb', 'thumbnail', ['remux']);
    expect(kindsOf(outputsOf([remux, thumb], ['video']))).toEqual(['image']);
    expect(kindsOf(outputsOf([sentOn, thumb], ['video']))).toEqual([
      'image',
      'video',
    ]);

    // Steps after the workflow still get only what its last steps hand on.
    const workflow = {
      name: 'Picture',
      dag: { name: 'Picture', steps: [sentOn, thumb] },
    };
    const steps: DagStepDefinition[] = [
      { id: 'flow', step: { type: 'workflow', name: 'Picture' } },
      inline('zip', 'compression', ['flow']),
    ];
    expect(kindsOf(outputsOf(steps, ['video'], [workflow]))).toEqual([
      'archive',
      'video',
    ]);
  });
});
