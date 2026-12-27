import { setupI18n } from '@lingui/core';
import { describe, expect, it } from 'vitest';
import type { DagStepDefinition, ProcessorContract } from '@/api/schemas';
import {
  makeSimulation,
  simulatedFile,
  type SimulatedStep,
} from '@/test/simulation';
import { getDeleteAfterTransformStepIds } from '../../delete-warning';
import { addStepDependency } from '../../step-operations';
import { dagFileFlow, formatEdgeFlowLabel } from '../file-flow';

const i18n = setupI18n({ locale: 'en', messages: { en: {} } });

const preset = (id: string, ...depends_on: string[]): DagStepDefinition => ({
  id,
  step: { type: 'preset', name: id },
  depends_on,
});

const inline = (
  id: string,
  processor: string,
  ...depends_on: string[]
): DagStepDefinition => ({
  id,
  step: { type: 'inline', processor, config: {} },
  depends_on,
});

describe('dagFileFlow', () => {
  it('labels each edge and offers the nearest video to an upload that receives none', () => {
    const files = [
      simulatedFile('a.flv', 'video'),
      simulatedFile('a.xml', 'chat'),
      simulatedFile('a.mp4', 'video'),
      simulatedFile('a.jpg', 'image'),
    ];
    const steps = [
      preset('remux'),
      preset('thumb', 'remux'),
      preset('upload', 'thumb'),
    ];
    const simulated: SimulatedStep[] = [
      {
        id: 'remux',
        files: {
          received: [0, 1],
          written: [2],
          removed: [0],
          handed_on: [1, 2],
        },
      },
      {
        id: 'thumb',
        depends_on: ['remux'],
        files: { received: [1, 2], written: [3], handed_on: [1, 3] },
      },
      {
        id: 'upload',
        depends_on: ['thumb'],
        files: { received: [1, 3], handed_on: [1, 3] },
      },
    ];
    const flow = dagFileFlow(
      steps,
      'segment',
      makeSimulation(files, { segment: simulated }),
    );

    expect(flow.get('remux')).toMatchObject({
      outputs: [{ kind: 'chat' }, { kind: 'video', format: 'MP4' }],
      destructive: true,
      consumesAll: false,
      // It replaces the file it deletes.
      takesFilesAway: false,
    });
    expect(formatEdgeFlowLabel(flow.get('remux')!.outputs, i18n)).toBe(
      'MP4 + chat',
    );
    expect(formatEdgeFlowLabel(flow.get('thumb')!.outputs, i18n)).toBe(
      'JPG + chat',
    );
    expect(flow.get('upload')?.videoFixSource).toEqual({
      stepId: 'remux',
      format: 'MP4',
    });

    const fixed = dagFileFlow(
      addStepDependency(steps, 'upload', 'remux'),
      'segment',
      makeSimulation(files, { segment: simulated }),
    );
    expect(fixed.get('upload')?.videoFixSource).toBeUndefined();
  });

  it('sums up an embedded workflow by its last steps and marks what takes files away', () => {
    const files = [
      simulatedFile('a.flv', 'video'),
      simulatedFile('a.mp4', 'video'),
      simulatedFile('b.mp4', 'video'),
      simulatedFile('b.mp4', 'video', { is_copy: true, elsewhere: true }),
    ];
    const flow = dagFileFlow(
      [
        { ...preset('archive'), step: { type: 'workflow', name: 'Archive' } },
        inline('move', 'copy_move'),
        inline('script', 'execute'),
      ],
      'session',
      makeSimulation(files, {
        session: [
          {
            id: 'archive__remux',
            submitted_id: 'archive',
            files: {
              received: [0],
              written: [1],
              removed: [0],
              handed_on: [1],
            },
          },
          {
            id: 'archive__upload',
            submitted_id: 'archive',
            depends_on: ['archive__remux'],
            files: { received: [1], removed: [1] },
          },
          {
            id: 'move',
            files: {
              received: [2],
              written: [3],
              removed: [2],
              handed_on: [3],
            },
          },
          { id: 'script', outputs_unknown: true, files: { received: [2] } },
        ],
      }),
    );

    expect(flow.get('archive')).toMatchObject({
      outputs: [],
      destructive: true,
      consumesAll: true,
      takesFilesAway: true,
    });
    expect(formatEdgeFlowLabel([], i18n)).toBe('nothing');
    expect(flow.get('move')).toMatchObject({
      consumesAll: false,
      takesFilesAway: true,
    });
    expect(formatEdgeFlowLabel(flow.get('script')!.outputs, i18n)).toBe(
      'all files',
    );
  });

  it('leaves out steps the last simulation does not know yet', () => {
    const steps = [preset('remux'), preset('added', 'remux')];
    const simulation = makeSimulation([], { segment: [{ id: 'remux' }] });
    expect([...dagFileFlow(steps, 'segment', simulation).keys()]).toEqual([
      'remux',
    ]);
    expect(dagFileFlow(steps, 'segment', undefined).size).toBe(0);
  });
});

describe('getDeleteAfterTransformStepIds', () => {
  it('warns about a delete after a step that writes new files, under any processor name', () => {
    const contract = (
      processor: string,
      aliases: string[],
      writes_files: boolean,
    ): ProcessorContract => ({
      processor,
      aliases,
      accepts: ['video'],
      tools: [],
      checked: true,
      stages: ['segment'],
      skips_at_segment: [],
      writes_files,
    });
    const steps = [
      inline('audio', 'extract_audio'),
      inline('after-audio', 'cleanup', 'audio'),
      inline('upload', 'upload'),
      inline('after-upload', 'delete', 'upload'),
    ];
    const warned = getDeleteAfterTransformStepIds(steps, new Map(), [
      contract('audio_extract', ['extract_audio'], true),
      contract('rclone', ['upload'], false),
      contract('delete', ['cleanup'], false),
    ]);
    expect([...warned]).toEqual(['after-audio']);
  });
});
