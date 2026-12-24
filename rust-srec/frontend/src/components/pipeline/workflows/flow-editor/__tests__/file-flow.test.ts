import { setupI18n } from '@lingui/core';
import { describe, expect, it } from 'vitest';
import type {
  DagStepDefinition,
  JobPreset,
  PipelinePreset,
} from '@/api/schemas';
import { getDeleteAfterTransformStepIds } from '../../delete-warning';
import { addStepDependency } from '../../step-operations';
import { computeDagFileFlow, formatEdgeFlowLabel } from '../file-flow';

const i18n = setupI18n({ locale: 'en', messages: { en: {} } });

const PRESETS: JobPreset[] = [
  {
    id: 'p-remux',
    name: 'remux_clean',
    processor: 'remux',
    config: { format: 'mp4', remove_input_on_success: true },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
  {
    id: 'p-thumb',
    name: 'thumbnail',
    processor: 'thumbnail',
    config: { width: 320 },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
  {
    id: 'p-upload-copy',
    name: 'rclone_copy',
    processor: 'rclone',
    config: { operation: 'copy', destination_root: 'gdrive:/rec' },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
  {
    id: 'p-upload-move',
    name: 'rclone_move',
    processor: 'rclone',
    config: { operation: 'move', destination_root: 'gdrive:/rec' },
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
];

describe('DAG file-flow analysis', () => {
  it('traces per-edge file kinds and resolves the nearest video ancestor for derivative-only uploads', () => {
    const steps: DagStepDefinition[] = [
      {
        id: 'remux',
        step: { type: 'preset', name: 'remux_clean' },
        depends_on: [],
      },
      {
        id: 'thumb',
        step: { type: 'preset', name: 'thumbnail' },
        depends_on: ['remux'],
      },
      {
        id: 'upload',
        step: { type: 'preset', name: 'rclone_copy' },
        depends_on: ['thumb'],
      },
    ];

    const flow = computeDagFileFlow({
      steps,
      stage: 'segment',
      presets: PRESETS,
    });

    const remux = flow.byStepId.get('remux');
    const thumb = flow.byStepId.get('thumb');
    const upload = flow.byStepId.get('upload');

    expect(remux?.outputs).toEqual([
      { kind: 'video', format: 'MP4' },
      { kind: 'chat' },
    ]);
    expect(remux?.destructive).toBe(true);
    expect(remux?.consumesAll).toBe(false);
    expect(remux?.consumesInputsDirectly).toBe(false);

    expect(thumb?.outputs).toEqual([
      { kind: 'image', format: 'JPG' },
      { kind: 'chat' },
    ]);
    expect(formatEdgeFlowLabel(thumb?.outputs ?? [], { i18n })).toBe(
      'JPG + chat',
    );

    // `upload` only depends on `thumb`, so one-click fix suggests wiring `remux` (MP4).
    expect(upload?.videoFixSource).toEqual({ stepId: 'remux', format: 'MP4' });

    // Once `remux` is added as a direct dependency, it is no longer offered as a missing ancestor,
    // and merged edge labels place MP4 first without hiding it behind derivatives.
    const fixedSteps = addStepDependency(steps, 'upload', 'remux');
    const fixedFlow = computeDagFileFlow({
      steps: fixedSteps,
      stage: 'segment',
      presets: PRESETS,
    });
    expect(fixedFlow.byStepId.get('upload')?.videoFixSource).toBeUndefined();
    expect(
      formatEdgeFlowLabel(fixedFlow.byStepId.get('upload')?.outputs ?? [], {
        i18n,
      }),
    ).toBe('MP4 + JPG + chat');
  });

  it('marks consuming steps and workflows as destructive with a "nothing" downstream edge label', () => {
    const workflows: PipelinePreset[] = [
      {
        id: 'wf-archive',
        name: 'Archive & Move',
        description: null,
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
        dag: {
          name: 'Archive & Move',
          steps: [
            {
              id: 'r',
              step: { type: 'preset', name: 'remux_clean' },
              depends_on: [],
            },
            {
              id: 'u',
              step: { type: 'preset', name: 'rclone_move' },
              depends_on: ['r'],
            },
          ],
        },
      },
    ];

    const steps: DagStepDefinition[] = [
      {
        id: 'archive',
        step: { type: 'workflow', name: 'Archive & Move' },
        depends_on: [],
      },
      {
        id: 'cleanup',
        step: { type: 'inline', processor: 'delete', config: {} },
        depends_on: ['archive'],
      },
    ];

    const flow = computeDagFileFlow({
      steps,
      stage: 'session',
      presets: PRESETS,
      workflows,
    });

    const archive = flow.byStepId.get('archive');
    const cleanup = flow.byStepId.get('cleanup');

    expect(archive?.destructive).toBe(true);
    expect(archive?.consumesAll).toBe(true);
    expect(
      formatEdgeFlowLabel(archive?.outputs ?? [], {
        consumesAll: archive?.consumesAll,
        i18n,
      }),
    ).toBe('nothing');

    expect(cleanup?.destructive).toBe(true);
    expect(cleanup?.consumesInputsDirectly).toBe(true);
    expect(cleanup?.consumesAll).toBe(true);
  });

  it('handles copy_move move, danmu XML deletion, ass_burnin stage gating, and cyclic graphs safely', () => {
    const pairedFlow = computeDagFileFlow({
      stage: 'paired',
      presets: PRESETS,
      steps: [
        {
          id: 'danmu',
          step: {
            type: 'inline',
            processor: 'danmaku_factory',
            config: {
              passthrough_inputs: true,
              delete_source_xml_on_success: true,
            },
          },
          depends_on: [],
        },
        {
          id: 'burn',
          step: {
            type: 'inline',
            processor: 'ass_burnin',
            config: { delete_source_ass_on_success: true },
          },
          depends_on: ['danmu'],
        },
        {
          id: 'move',
          step: {
            type: 'inline',
            processor: 'copy_move',
            config: { operation: 'move', destination: '/archive' },
          },
          depends_on: ['burn'],
        },
      ],
    });

    // Deleting source XML removes `chat` from passthrough; `ass_burnin` keeps video and drops deleted ASS.
    expect(pairedFlow.byStepId.get('danmu')?.outputs).toEqual([
      { kind: 'subtitle', format: 'ASS' },
      { kind: 'video' },
    ]);
    expect(pairedFlow.byStepId.get('burn')?.outputs).toEqual([
      { kind: 'video', format: undefined },
    ]);
    // `copy_move` move marks destructive + consumesInputsDirectly but still forwards outputs downstream.
    expect(pairedFlow.byStepId.get('move')?.consumesInputsDirectly).toBe(true);
    expect(pairedFlow.byStepId.get('move')?.consumesAll).toBe(false);

    // Cyclic DAG terminates without throwing or recursing infinitely.
    const cyclic = computeDagFileFlow({
      stage: 'segment',
      presets: PRESETS,
      steps: [
        {
          id: 'a',
          step: { type: 'inline', processor: 'remux', config: {} },
          depends_on: ['b'],
        },
        {
          id: 'b',
          step: { type: 'inline', processor: 'thumbnail', config: {} },
          depends_on: ['a'],
        },
      ],
    });
    expect(cyclic.byStepId.size).toBe(2);
  });

  it('warns about a delete after a step that writes new files, under any processor name', () => {
    const steps: DagStepDefinition[] = [
      {
        id: 'audio',
        step: { type: 'inline', processor: 'extract_audio', config: {} },
        depends_on: [],
      },
      {
        id: 'after-audio',
        step: { type: 'inline', processor: 'cleanup', config: {} },
        depends_on: ['audio'],
      },
      {
        id: 'upload',
        step: { type: 'inline', processor: 'upload', config: {} },
        depends_on: [],
      },
      {
        id: 'after-upload',
        step: { type: 'inline', processor: 'delete', config: {} },
        depends_on: ['upload'],
      },
    ];
    expect([...getDeleteAfterTransformStepIds(steps, new Map())]).toEqual([
      'after-audio',
    ]);
  });
});
