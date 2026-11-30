import { describe, expect, it } from 'vitest';
import type { JobPreset, PipelinePreset } from '@/api/schemas';
import { computePipelineOutcome, isDestructiveStep } from '../pipeline-outcome';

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

describe('pipeline-outcome', () => {
  it('traces cross-stage local outputs on cloud copy and clears local copies on cloud move', () => {
    const basePresets = [
      preset('remux_clean', 'remux', {
        format: 'mp4',
        remove_input_on_success: true,
      }),
      preset('thumb', 'thumbnail', { width: 640 }),
      preset('burn', 'ass_burnin', { output_extension: 'mp4' }),
      preset('upload_copy', 'rclone', {
        operation: 'copy',
        destination_root: 'gdrive:/rec',
      }),
      preset('upload_move', 'rclone', {
        operation: 'move',
        destination_root: 'gdrive:/rec',
      }),
    ];

    const sharedStages = {
      segment: [
        {
          id: 'r',
          step: { type: 'preset' as const, name: 'remux_clean' },
          depends_on: [],
        },
        {
          id: 't',
          step: { type: 'preset' as const, name: 'thumb' },
          depends_on: ['r'],
        },
      ],
      paired: [
        {
          id: 'b',
          step: { type: 'preset' as const, name: 'burn' },
          depends_on: [],
        },
      ],
    };

    const copyOutcome = computePipelineOutcome({
      stages: {
        ...sharedStages,
        session: [
          {
            id: 'u',
            step: { type: 'preset', name: 'upload_copy' },
            depends_on: [],
          },
        ],
      },
      recordDanmuOn: true,
      presets: basePresets,
    });

    expect(copyOutcome.isEmpty).toBe(false);
    expect(copyOutcome.pairedSkipped).toBe(false);
    expect(copyOutcome.keptLocal).toEqual([
      { kind: 'chat_xml' },
      { kind: 'converted_video', format: 'MP4' },
      { kind: 'thumbnail' },
      { kind: 'burned_video', format: 'MP4' },
    ]);
    expect(copyOutcome.destinations).toEqual([
      { kind: 'cloud', service: 'rclone', target: 'gdrive:/rec' },
    ]);
    expect(copyOutcome.removedLocally).toEqual(['original_video']);

    const moveOutcome = computePipelineOutcome({
      stages: {
        ...sharedStages,
        session: [
          {
            id: 'u',
            step: { type: 'preset', name: 'upload_move' },
            depends_on: [],
          },
        ],
      },
      recordDanmuOn: true,
      presets: basePresets,
    });

    expect(moveOutcome.keptLocal).toEqual([]);
    expect(moveOutcome.removedLocally).toEqual([
      'original_video',
      'local_after_upload',
    ]);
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

  it('tracks subtitle deletion and distinguishes post-upload delete from unrelated delete steps', () => {
    const presets = [
      preset('danmaku', 'danmaku_factory', {}),
      preset('burn_clean_ass', 'ass_burnin', {
        output_extension: 'mp4',
        delete_source_ass_on_success: true,
      }),
      preset('upload_copy', 'rclone', {
        operation: 'copy',
        destination_root: 'gdrive:/rec',
      }),
      preset('del', 'delete', {}),
    ];

    expect(
      isDestructiveStep({ type: 'preset', name: 'burn_clean_ass' }, presets),
    ).toBe(true);

    // Delete in an unrelated branch (not depending on upload) must not clear local outputs
    // or claim "local copies after upload".
    const unrelatedDelete = computePipelineOutcome({
      stages: {
        segment: [
          {
            id: 'd',
            step: { type: 'preset', name: 'danmaku' },
            depends_on: [],
          },
          {
            id: 'u',
            step: { type: 'preset', name: 'upload_copy' },
            depends_on: [],
          },
        ],
        paired: [
          {
            id: 'b',
            step: { type: 'preset', name: 'burn_clean_ass' },
            depends_on: [],
          },
        ],
        session: [
          {
            id: 'del',
            step: { type: 'preset', name: 'del' },
            depends_on: [],
          },
        ],
      },
      recordDanmuOn: true,
      presets,
    });

    expect(unrelatedDelete.keptLocal).not.toContainEqual({
      kind: 'subtitles_ass',
    });
    expect(unrelatedDelete.keptLocal).toContainEqual({
      kind: 'burned_video',
      format: 'MP4',
    });
    expect(unrelatedDelete.removedLocally).toEqual([
      'source_subtitles',
      'previous_outputs',
    ]);

    // Delete directly depending on an upload clears local copies with `local_after_upload`.
    const postUploadDelete = computePipelineOutcome({
      stages: {
        segment: [],
        paired: [],
        session: [
          {
            id: 'u',
            step: { type: 'preset', name: 'upload_copy' },
            depends_on: [],
          },
          {
            id: 'del',
            step: { type: 'preset', name: 'del' },
            depends_on: ['u'],
          },
        ],
      },
      recordDanmuOn: false,
      presets,
    });

    expect(postUploadDelete.keptLocal).toEqual([]);
    expect(postUploadDelete.removedLocally).toEqual(['local_after_upload']);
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
