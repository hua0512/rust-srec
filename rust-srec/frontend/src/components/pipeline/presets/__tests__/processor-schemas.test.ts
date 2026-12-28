import { describe, expect, it } from 'vitest';
import {
  AssBurninConfigSchema,
  AudioExtractConfigSchema,
  BaiduPcsConfigSchema,
  ExecuteConfigSchema,
  MergeConfigSchema,
  RcloneConfigSchema,
  RemuxConfigSchema,
} from '../processor-schemas';

describe('processor configs written outside the UI', () => {
  it.each([
    [RemuxConfigSchema, { format: null, crf: null, preset: null, fps: null }],
    [MergeConfigSchema, { format: null, output_path: null }],
    [RcloneConfigSchema, { destination_root: null, max_retries: null }],
    [BaiduPcsConfigSchema, { binary_path: null, destination_root: null }],
    [AudioExtractConfigSchema, { format: null, sample_rate: null }],
    [AssBurninConfigSchema, { video_codec: null, output_extension: null }],
  ])('reads null in an optional field as unset (%#)', (schema, config) => {
    expect(schema.parse(config)).toStrictEqual(schema.parse({}));
  });

  it('keeps an audio encoder of its own', () => {
    const audio_codec = { custom: 'libfdk_aac' };
    expect(RemuxConfigSchema.parse({ audio_codec }).audio_codec).toEqual(
      audio_codec,
    );
  });
});

describe('execute config schema', () => {
  it('preserves program paths and each literal argument without shell parsing', () => {
    const config = {
      program: ' C:\\Tools\\custom program.exe ',
      args: ['', '  ', 'a b', '"quoted"', 'first\nsecond', '{input}'],
      scan_output_dir: '/output/processed',
      scan_extension: 'mp4',
    };
    expect(ExecuteConfigSchema.parse(config)).toStrictEqual(config);
    expect(ExecuteConfigSchema.parse({ program: 'ffmpeg' })).toStrictEqual({
      program: 'ffmpeg',
    });
  });

  it('treats null optional mode fields as absent without adding inactive defaults', () => {
    expect(
      ExecuteConfigSchema.parse({
        command: 'ffmpeg -version',
        program: null,
        args: null,
      }),
    ).toStrictEqual({ command: 'ffmpeg -version' });
    expect(
      ExecuteConfigSchema.parse({
        command: null,
        program: 'ffmpeg',
        args: null,
      }),
    ).toStrictEqual({ program: 'ffmpeg' });
    for (const input_kinds of [null, []]) {
      expect(
        ExecuteConfigSchema.parse({ program: 'ffmpeg', input_kinds }),
      ).toStrictEqual({ program: 'ffmpeg' });
    }
  });

  it.each([
    {},
    { command: '' },
    { program: '' },
    { program: ' \t\n' },
    { args: ['-version'] },
    { command: 'ffmpeg -version', program: 'ffmpeg' },
    { command: 'ffmpeg -version', args: [] },
    { command: 'ffmpeg -version', args: ['-version'] },
    { program: 'ffmpeg', args: '-version' },
  ])('rejects invalid mode configurations: %j', (config) => {
    expect(ExecuteConfigSchema.safeParse(config).success).toBe(false);
  });
});
