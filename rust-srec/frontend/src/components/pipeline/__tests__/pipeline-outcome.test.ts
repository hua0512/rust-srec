import { describe, expect, it } from 'vitest';
import type {
  DagStepDefinition,
  JobPreset,
  PipelinePreset,
} from '@/api/schemas';
import { isDestructiveStep } from '../file-simulation';
import { computePipelineOutcome } from '../pipeline-outcome';

function preset(
  name: string,
  processor: string,
  config: Record<string, unknown> = {},
): JobPreset {
  return {
    id: `preset-${name}`,
    name,
    processor,
    config,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  };
}

/** Inline steps `[id, processor, config]` that run one after the other. */
function chain(
  ...steps: [id: string, processor: string, config?: Record<string, unknown>][]
): DagStepDefinition[] {
  return steps.map(([id, processor, config = {}], index) => ({
    id,
    step: { type: 'inline', processor, config },
    depends_on: index === 0 ? [] : [steps[index - 1][0]],
  }));
}

function outcomeOf(stages: {
  segment?: DagStepDefinition[];
  paired?: DagStepDefinition[];
  session?: DagStepDefinition[];
}) {
  const { keptLocal, removedLocally, destinations } = computePipelineOutcome({
    stages: { segment: [], paired: [], session: [], ...stages },
    recordDanmuOn: true,
    presets: [],
  });
  return { keptLocal, removedLocally, destinations };
}

/** Configured like the built-in "Burn Chat into Video" workflow. */
const BURN_IN = chain(
  ['danmu_to_ass', 'danmaku_factory', { passthrough_inputs: true }],
  [
    'ass_burnin',
    'ass_burnin',
    { exclude_ass_from_passthrough: true, output_extension: 'mp4' },
  ],
);

describe('pipeline-outcome', () => {
  it('keeps a file that a netdisk upload skips because it was sent there before', () => {
    const uploadTwice = (second: Record<string, unknown>) =>
      outcomeOf({
        segment: chain(
          ['first', 'baidupcs', { destination_root: '/rec' }],
          [
            'second',
            'baidupcs',
            {
              destination_root: '/rec',
              remove_source_after_upload: true,
              ...second,
            },
          ],
        ),
      }).keptLocal;

    expect(uploadTwice({})).toEqual([
      { kind: 'original_video' },
      { kind: 'chat_xml' },
    ]);
    expect(uploadTwice({ policy: 'overwrite' })).toEqual([]);
    expect(uploadTwice({ destination_root: '/backup' })).toEqual([]);
  });

  it('uploads the recording, the chat and the burned video when the stream ends', () => {
    const upload = (operation: string) =>
      outcomeOf({
        paired: BURN_IN,
        session: chain([
          'upload',
          'rclone',
          { operation, destination_root: 'gdrive:/rec' },
        ]),
      });

    expect(upload('copy')).toEqual({
      keptLocal: [
        { kind: 'original_video' },
        { kind: 'chat_xml' },
        { kind: 'subtitles_ass' },
        { kind: 'burned_video', format: 'MP4' },
      ],
      removedLocally: [],
      destinations: [
        { kind: 'cloud', service: 'rclone', target: 'gdrive:/rec' },
      ],
    });
    // The burn-in does not hand its subtitles on, so no upload ever takes them away.
    expect(upload('move')).toMatchObject({
      keptLocal: [{ kind: 'subtitles_ass' }],
      removedLocally: ['local_after_upload'],
    });
  });

  it('merges the burned video of a part instead of its recording', () => {
    const merge = (config: Record<string, unknown>) =>
      outcomeOf({
        paired: BURN_IN,
        session: chain(['merge', 'merge', config]),
      });

    expect(merge({})).toMatchObject({
      keptLocal: [
        { kind: 'original_video' },
        { kind: 'chat_xml' },
        { kind: 'subtitles_ass' },
        { kind: 'burned_video', format: 'MP4' },
        { kind: 'merged_video', format: 'MP4' },
      ],
      removedLocally: [],
    });
    // The recording was not joined, so "remove inputs" leaves it alone.
    expect(merge({ remove_input_on_success: true })).toMatchObject({
      keptLocal: [
        { kind: 'original_video' },
        { kind: 'chat_xml' },
        { kind: 'subtitles_ass' },
        { kind: 'merged_video', format: 'MP4' },
      ],
      removedLocally: ['source_parts'],
    });
  });

  it('keeps files made with the chat from a delete when the stream ends, unless told otherwise', () => {
    const cleanUp = (config: Record<string, unknown>) =>
      outcomeOf({
        paired: BURN_IN,
        session: chain(
          ['upload', 'rclone', { operation: 'copy' }],
          ['cleanup', 'cleanup', config],
        ),
      }).keptLocal;

    expect(cleanUp({})).toEqual([
      { kind: 'subtitles_ass' },
      { kind: 'burned_video', format: 'MP4' },
    ]);
    expect(cleanUp({ include_paired_outputs: true })).toEqual([
      { kind: 'subtitles_ass' },
    ]);
  });

  it('hands on only what the last steps of a stage put out', () => {
    // Without "remove inputs" the original is not handed on, so nothing takes it away later.
    expect(
      outcomeOf({
        segment: chain(['remux', 'remux', { format: 'mp4' }]),
        session: chain(['upload', 'rclone', { operation: 'move' }]),
      }).keptLocal,
    ).toEqual([{ kind: 'original_video' }]);

    // The delete gets the MP4, and the chat file the conversion skipped.
    expect(
      outcomeOf({
        segment: chain(
          ['remux', 'remux', { format: 'mp4' }],
          ['del', 'delete'],
        ),
      }),
    ).toMatchObject({
      keptLocal: [{ kind: 'original_video' }],
      removedLocally: ['previous_outputs', 'source_chat_xml'],
    });

    // A copy of a file that is still in place is not handed on a second time.
    expect(
      outcomeOf({
        paired: chain(['copy', 'copy_move', { destination: '/archive' }]),
        session: chain(['del', 'delete', { include_paired_outputs: true }]),
      }),
    ).toMatchObject({
      keptLocal: [],
      destinations: [{ kind: 'folder', target: '/archive' }],
    });
  });

  it('skips paired when danmu is off or unsupported, ignores burn-in in segment, and guards cyclic workflows', () => {
    const presets = [
      preset('merge_clean', 'merge', {
        format: 'mp4',
        remove_input_on_success: true,
      }),
      preset('burn', 'ass_burnin', {}),
      preset('thumb', 'thumbnail', {}),
    ];
    const workflows: PipelinePreset[] = [
      {
        id: 'wf-1',
        name: 'Finalize',
        dag: {
          name: 'Finalize',
          steps: [
            // Self-referential workflow appears first so cycle breaking cannot hide behind earlier steps.
            {
              id: 'loop',
              step: { type: 'workflow', name: 'Finalize' },
              depends_on: [],
            },
            {
              id: 'm',
              step: { type: 'preset', name: 'merge_clean' },
              depends_on: [],
            },
            {
              id: 'cmd',
              step: {
                type: 'inline',
                processor: 'execute',
                config: { command: 'echo ok' },
              },
              depends_on: ['m'],
            },
          ],
        },
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      },
      {
        id: 'wf-2',
        name: 'SafeCycle',
        dag: {
          name: 'SafeCycle',
          steps: [
            {
              id: 'self',
              step: { type: 'workflow', name: 'SafeCycle' },
              depends_on: [],
            },
            {
              id: 't',
              step: { type: 'preset', name: 'thumb' },
              depends_on: [],
            },
          ],
        },
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      },
    ];

    const outcome = computePipelineOutcome({
      stages: {
        // Burn-in in Every part has no chat pair, so it must not emit burned_video.
        segment: [
          { id: 'b0', step: { type: 'preset', name: 'burn' }, depends_on: [] },
        ],
        paired: [
          { id: 'b1', step: { type: 'preset', name: 'burn' }, depends_on: [] },
        ],
        session: [
          {
            id: 'w',
            step: { type: 'workflow', name: 'Finalize' },
            depends_on: [],
          },
        ],
      },
      recordDanmuOn: false,
      presets,
      workflows,
    });

    expect(outcome.pairedSkipped).toBe(true);
    expect(outcome.keptLocal).toEqual([
      { kind: 'merged_video', format: 'MP4' },
    ]);
    expect(outcome.removedLocally).toEqual(['source_parts']);
    expect(outcome.hasCustomCommand).toBe(true);

    // Danmu-unsupported platforms also skip paired even if recordDanmuOn is true.
    const unsupportedOutcome = computePipelineOutcome({
      stages: {
        segment: [],
        paired: [
          { id: 'b1', step: { type: 'preset', name: 'burn' }, depends_on: [] },
        ],
        session: [],
      },
      recordDanmuOn: true,
      danmuUnsupported: true,
      presets,
    });
    expect(unsupportedOutcome.pairedSkipped).toBe(true);
    expect(unsupportedOutcome.keptLocal).toEqual([{ kind: 'original_video' }]);

    expect(
      isDestructiveStep(
        { type: 'workflow', name: 'Finalize' },
        presets,
        workflows,
      ),
    ).toBe(true);
    expect(
      isDestructiveStep(
        { type: 'workflow', name: 'SafeCycle' },
        presets,
        workflows,
      ),
    ).toBe(false);
  });

  it('names what a delete removes by whether the files were uploaded before', () => {
    const presets = [
      preset('danmaku', 'danmaku_factory', {}),
      preset('burn_clean_ass', 'ass_burnin', {
        output_extension: 'mp4',
        delete_source_ass_on_success: true,
      }),
    ];
    expect(
      isDestructiveStep({ type: 'preset', name: 'burn_clean_ass' }, presets),
    ).toBe(true);

    expect(
      outcomeOf({
        paired: chain(
          ['danmaku', 'danmaku_factory'],
          ['burn', 'ass_burnin', { delete_source_ass_on_success: true }],
        ),
        session: chain(['del', 'delete', { include_paired_outputs: true }]),
      }),
    ).toMatchObject({
      keptLocal: [],
      removedLocally: [
        'source_subtitles',
        'original_video',
        'source_chat_xml',
        'previous_outputs',
      ],
    });

    expect(
      outcomeOf({
        session: chain(['upload', 'rclone'], ['del', 'delete']),
      }),
    ).toMatchObject({
      keptLocal: [],
      removedLocally: ['local_after_upload'],
    });
  });

  it('shows the folder of a STRM step, which a delete after it does not empty', () => {
    expect(
      outcomeOf({
        session: chain(
          ['upload', 'rclone', { destination_root: 'gdrive:/rec' }],
          ['links', 'strm', { destination: '/media/strm' }],
          ['del', 'delete'],
        ),
      }),
    ).toEqual({
      keptLocal: [],
      removedLocally: ['local_after_upload'],
      destinations: [
        { kind: 'cloud', service: 'rclone', target: 'gdrive:/rec' },
        { kind: 'folder', target: '/media/strm' },
      ],
    });
  });

  it('keeps local video when post-upload delete only receives derivative outputs, then clears it once bypassed', () => {
    const presets = [
      preset('remux_clean', 'remux', {
        format: 'mp4',
        remove_input_on_success: true,
      }),
      preset('thumb', 'thumbnail', { width: 320 }),
      preset('upload_copy', 'rclone', {
        operation: 'copy',
        destination_root: 'gdrive:/clips',
      }),
      preset('del', 'delete', {}),
    ];

    const brokenChain = computePipelineOutcome({
      stages: {
        segment: [
          {
            id: 'remux',
            step: { type: 'preset', name: 'remux_clean' },
            depends_on: [],
          },
          {
            id: 'thumb',
            step: { type: 'preset', name: 'thumb' },
            depends_on: ['remux'],
          },
          {
            id: 'upload',
            step: { type: 'preset', name: 'upload_copy' },
            depends_on: ['thumb'],
          },
          {
            id: 'cleanup',
            step: { type: 'preset', name: 'del' },
            depends_on: ['upload'],
          },
        ],
        paired: [],
        session: [],
      },
      recordDanmuOn: true,
      presets,
    });

    // Thumbnail blocks MP4 from reaching upload/delete, so MP4 stays on disk.
    expect(brokenChain.keptLocal).toEqual([
      { kind: 'converted_video', format: 'MP4' },
    ]);

    // Wiring `remux` directly into `upload` sends MP4 to upload & delete too.
    const fixedChain = computePipelineOutcome({
      stages: {
        segment: [
          {
            id: 'remux',
            step: { type: 'preset', name: 'remux_clean' },
            depends_on: [],
          },
          {
            id: 'thumb',
            step: { type: 'preset', name: 'thumb' },
            depends_on: ['remux'],
          },
          {
            id: 'upload',
            step: { type: 'preset', name: 'upload_copy' },
            depends_on: ['thumb', 'remux'],
          },
          {
            id: 'cleanup',
            step: { type: 'preset', name: 'del' },
            depends_on: ['upload'],
          },
        ],
        paired: [],
        session: [],
      },
      recordDanmuOn: true,
      presets,
    });

    expect(fixedChain.keptLocal).toEqual([]);
  });
});
