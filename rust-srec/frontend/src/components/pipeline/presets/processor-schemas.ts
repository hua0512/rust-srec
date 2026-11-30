import { z } from 'zod';
import { ProxyRouteSchema } from '@/api/schemas/proxies';
import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { zodError, zodText } from '@/lib/zod-i18n';

// --- Remux Processor ---
const VideoCodecSchema = z.enum([
  'copy',
  'h264',
  'h265',
  'hevc',
  'vp9',
  'av1',
  'h264nvenc',
  'hevcnvenc',
  'av1nvenc',
]);
const AudioCodecSchema = z.enum(['copy', 'aac', 'mp3', 'opus', 'flac', 'none']);
const PresetSchema = z.enum([
  'ultrafast',
  'superfast',
  'veryfast',
  'faster',
  'fast',
  'medium',
  'slow',
  'slower',
  'veryslow',
  'p1',
  'p2',
  'p3',
  'p4',
  'p5',
  'p6',
  'p7',
  'hq',
  'hp',
  'bd',
  'll',
  'llhq',
  'llhp',
  'lossless',
  'losslesshp',
]);

/**
 * Encoder presets. `label` is the encoder's own preset name, kept as is; `hint`
 * describes it in the interface language.
 */
export interface PresetOption {
  value: z.infer<typeof PresetSchema>;
  label: string;
  hint?: MessageDescriptor;
}

export const SOFTWARE_PRESETS: PresetOption[] = [
  { value: 'ultrafast', label: 'Ultrafast' },
  { value: 'superfast', label: 'Superfast' },
  { value: 'veryfast', label: 'Veryfast' },
  { value: 'faster', label: 'Faster' },
  { value: 'fast', label: 'Fast' },
  { value: 'medium', label: 'Medium' },
  { value: 'slow', label: 'Slow' },
  { value: 'slower', label: 'Slower' },
  { value: 'veryslow', label: 'Veryslow' },
];

export const RemuxConfigSchema = z.object({
  video_codec: VideoCodecSchema.default('copy'),
  audio_codec: AudioCodecSchema.default('copy'),
  format: z.string().optional(),
  video_bitrate: z.string().optional(),
  audio_bitrate: z.string().optional(),
  crf: z.number().min(0).max(63).optional(),
  preset: PresetSchema.optional(),
  resolution: z.string().optional(),
  fps: z.number().optional(),
  start_time: z.number().optional(),
  duration: z.number().optional(),
  end_time: z.number().optional(),
  video_filter: z.string().optional(),
  audio_filter: z.string().optional(),
  hwaccel: z.string().optional(),
  input_options: z.array(z.string()).default([]),
  output_options: z.array(z.string()).default([]),
  faststart: z.boolean().default(true),
  overwrite: z.boolean().default(true),
  map_streams: z.array(z.string()).default([]),
  include_recording_metadata: z.boolean().default(false),
  metadata: z.array(z.tuple([z.string(), z.string()])).default([]),
  remove_input_on_success: z.boolean().default(false).optional(),
});

// --- Merge Processor ---
// Mirrors `MergeConfig` in `rust-srec/crates/srec-processors/src/processors/merge.rs`.
export const MergeConfigSchema = z.object({
  format: z.string().optional(),
  output_path: z.string().optional(),
  faststart: z.boolean().default(true),
  overwrite: z.boolean().default(true),
  remove_input_on_success: z.boolean().default(false),
  passthrough_non_video: z.boolean().default(true),
  extra_args: z.array(z.string()).default([]),
});

// --- Rclone Processor ---
const RcloneOperationSchema = z.enum(['copy', 'move', 'sync']);
export const TimeAnchorSchema = z.enum(['job_created', 'session_start']);
export type TimeAnchor = z.infer<typeof TimeAnchorSchema>;

export const RcloneConfigSchema = z.object({
  // Attempts per transfer and destination `mkdir`; see `RcloneConfig` in
  // `src/pipeline/processors/rclone.rs`.
  max_retries: z.number().int().min(1).default(3),
  destination_root: z.string().optional(),
  config_path: z.string().optional(),
  operation: RcloneOperationSchema.default('copy'),
  time_anchor: TimeAnchorSchema.default('job_created'),
  args: z.array(z.string()).default([]),

  // Throughput / bandwidth controls (rclone CLI flags). Empty/undefined
  // means "use rclone's default" -- we don't want the form to start
  // shadowing rclone's own defaults if those ever change.
  bwlimit: z.string().optional(),
  bwlimit_file: z.string().optional(),
  transfers: z.number().int().positive().optional(),
  checkers: z.number().int().positive().optional(),
  tpslimit: z.number().nonnegative().optional(),
  tpslimit_burst: z.number().int().nonnegative().optional(),
  multi_thread_streams: z.number().int().nonnegative().optional(),
  multi_thread_cutoff: z.string().optional(),
  proxy_route: ProxyRouteSchema.optional(),
});

// Shared optional field normalizers for processor configs whose API/imported
// payloads may emit `null` or whitespace-only strings for unset overrides.
const optionalTrimmedString = z
  .string()
  .nullable()
  .optional()
  .transform((value) => {
    const trimmed = value?.trim();
    return trimmed ? trimmed : undefined;
  });

const optionalPositiveInt = z
  .number()
  .int()
  .positive()
  .nullable()
  .optional()
  .transform((value) => value ?? undefined);

const optionalNonNegativeNumber = z
  .number()
  .nonnegative()
  .nullable()
  .optional()
  .transform((value) => value ?? undefined);

const optionalProxyRoute = ProxyRouteSchema.nullable()
  .optional()
  .transform((value) => value ?? undefined);

function stripUndefinedKeys<T extends Record<string, unknown>>(config: T): T {
  for (const key of Object.keys(config) as Array<keyof T>) {
    if (config[key] === undefined) {
      delete config[key];
    }
  }
  return config;
}

// --- Rship Processor ---
// Mirrors `RshipConfig` in `rust-srec/crates/srec-processors/src/processors/rship.rs`.
export const RshipConfigSchema = z
  .object({
    binary_path: optionalTrimmedString,
    destination_root: optionalTrimmedString,
    config_path: optionalTrimmedString,
    state_dir: optionalTrimmedString,
    operation: RcloneOperationSchema.default('copy'),
    time_anchor: TimeAnchorSchema.default('job_created'),
    max_retries: z.number().int().min(1).default(3),
    args: z.array(z.string()).default([]),
    bwlimit: optionalTrimmedString,
    transfers: optionalPositiveInt,
    adaptive: z.boolean().default(false),
    part_concurrency: optionalPositiveInt,
    chunk_size: optionalTrimmedString,
    max_buffer_mem: optionalTrimmedString,
    tpslimit: optionalNonNegativeNumber,
    drive_stop_on_upload_limit: z.boolean().default(false),
    checksum: z.boolean().default(false),
    strict_source: z.boolean().default(false),
    proxy_route: optionalProxyRoute,
  })
  .transform(stripUndefinedKeys);

// --- BaiduPCS-Go Processor ---
const BaiduPcsPolicySchema = z.enum(['skip', 'overwrite', 'rsync']);

// Mirrors `BaiduPcsConfig` in `src/pipeline/processors/baidupcs.rs`;
// defaults must match the Rust `Default` impl so a fresh form round-trips
// to the same JSON the backend assumes for missing fields.
export const BaiduPcsConfigSchema = z.object({
  binary_path: z.string().optional(),
  config_dir: z.string().optional(),
  destination_root: z.string().optional(),
  time_anchor: TimeAnchorSchema.default('job_created'),
  policy: BaiduPcsPolicySchema.default('skip'),
  norapid: z.boolean().default(false),
  args: z.array(z.string()).default([]),
  max_retries: z.number().int().min(1).max(10).default(3),
  remove_source_after_upload: z.boolean().default(false),
  proxy_route: ProxyRouteSchema.optional(),
});

// --- Aliyunpan Processor ---
const AliyunPanPolicySchema = z.enum(['skip', 'overwrite', 'auto_rename']);
const AliyunPanDriveSchema = z.enum(['default', 'backup', 'resource']);

// Mirrors `AliyunPanConfig` in `rust-srec/crates/srec-processors/src/processors/aliyunpan.rs`.
export const AliyunPanConfigSchema = z
  .object({
    binary_path: optionalTrimmedString,
    config_dir: optionalTrimmedString,
    drive: AliyunPanDriveSchema.default('default'),
    drive_id: optionalTrimmedString,
    destination_root: optionalTrimmedString,
    time_anchor: TimeAnchorSchema.default('job_created'),
    policy: AliyunPanPolicySchema.default('skip'),
    norapid: z.boolean().default(false),
    parallel: z
      .number()
      .int()
      .min(1)
      .max(20)
      .nullable()
      .optional()
      .transform((value) => value ?? undefined),
    block_size_kb: optionalPositiveInt,
    timeout_secs: optionalPositiveInt,
    args: z.array(z.string()).default([]),
    max_retries: z.number().int().min(1).max(10).default(3),
    remove_source_after_upload: z.boolean().default(false),
    proxy_route: optionalProxyRoute,
  })
  .transform(stripUndefinedKeys);

// --- Thumbnail Processor ---
// Mirrors `ThumbnailConfig` in `src/pipeline/processors/thumbnail.rs`. A field
// missing here is stripped on save, and the backend then falls back to its
// default for it.
export const ThumbnailConfigSchema = z.object({
  timestamp_secs: z.number().min(0).default(10),
  width: z.number().int().positive().default(320), // Match backend default
  quality: z.number().int().min(1).max(31).default(2), // 1-31 for qscale
  preserve_resolution: z.boolean().default(false),
});

// --- Audio Extract Processor ---
const AudioFormatSchema = z.enum(['mp3', 'aac', 'flac', 'opus']);

export const AudioExtractConfigSchema = z.object({
  format: AudioFormatSchema.optional(), // If null -> copy
  bitrate: z.string().optional(),
  sample_rate: z.number().int().optional(),
  channels: z.number().int().optional(),
  output_path: z.string().optional(),
  overwrite: z.boolean().default(true),
});

// --- Compression Processor ---
const ArchiveFormatSchema = z.enum(['zip', 'targz']);

export const CompressionConfigSchema = z.object({
  format: ArchiveFormatSchema.default('zip'),
  compression_level: z.number().int().min(0).max(9).default(6),
  output_path: z.string().optional(),
  overwrite: z.boolean().default(true),
  preserve_paths: z.boolean().default(false),
});

// --- Copy/Move Processor ---
const CopyMoveOperationSchema = z.enum(['copy', 'move']);

export const CopyMoveConfigSchema = z.object({
  operation: CopyMoveOperationSchema.default('copy'),
  destination: z.string().min(1, zodError(msg`Destination is required`)),
  time_anchor: TimeAnchorSchema.optional(),
  create_dirs: z.boolean().default(true),
  verify_integrity: z.boolean().default(true),
  overwrite: z.boolean().default(false),
  exclude_patterns: z.array(z.string()).default([]),
});

// --- Delete Processor ---
export const DeleteConfigSchema = z.object({
  max_retries: z.number().int().default(3),
  retry_delay_ms: z.number().int().default(100),
});

// --- Metadata Processor ---
export const MetadataConfigSchema = z.object({
  artist: z.string().optional(),
  title: z.string().optional(),
  date: z.string().optional(),
  album: z.string().optional(),
  comment: z.string().optional(),
  custom: z.record(z.string(), z.string()).default({}),
  output_path: z.string().optional(),
  overwrite: z.boolean().default(true),
  remove_input_on_success: z.boolean().default(false).optional(),
});

// --- Execute Processor ---
export const ExecuteConfigSchema = z
  .object({
    command: z.string().min(1).nullable().optional(),
    program: z
      .string()
      .refine(
        (value) => value.trim().length > 0,
        zodError(msg`Program is required`),
      )
      .nullable()
      .optional(),
    // Keep every argument verbatim, including empty strings and whitespace.
    args: z.array(z.string()).nullable().optional(),
    scan_output_dir: z.string().nullable().optional(),
    scan_extension: z.string().nullable().optional(),
  })
  .superRefine((config, ctx) => {
    const hasCommand = config.command != null;
    const hasProgram = config.program != null;
    if (hasCommand === hasProgram) {
      ctx.addIssue({
        code: 'custom',
        path: [hasProgram ? 'program' : 'command'],
        message: zodText(msg`Choose either a command or a program`),
      });
    }
    if (config.args != null && !hasProgram) {
      ctx.addIssue({
        code: 'custom',
        path: ['command'],
        message: zodText(msg`Arguments require program mode`),
      });
    }
  })
  .transform((config) => {
    // Serde treats null optional mode fields as absent. Do not save them as
    // inactive fields alongside the selected command or program.
    if (config.command == null) delete config.command;
    if (config.program == null) delete config.program;
    if (config.args == null) delete config.args;
    return config;
  });

// --- DanmakuFactory Processor ---
export const DanmakuFactoryConfigSchema = z.object({
  binary_path: z.string().optional(),
  args: z.array(z.string()).default(['-i', '{input}', '-o', '{output}']),
  extra_args: z.array(z.string()).default([]),
  overwrite: z.boolean().default(true),
  verify_output_exists: z.boolean().default(true),
  prefer_manifest: z.boolean().default(true),
  passthrough_inputs: z.boolean().default(true),
  delete_source_xml_on_success: z.boolean().default(false),
});

// --- ASS Burn-in Processor ---
const AssMatchStrategySchema = z.enum(['manifest', 'stem']);

export const AssBurninConfigSchema = z.object({
  ffmpeg_path: z.string().optional(),
  match_strategy: AssMatchStrategySchema.default('manifest'),
  require_ass: z.boolean().default(true),
  passthrough_inputs: z.boolean().default(true),
  exclude_ass_from_passthrough: z.boolean().default(false),
  output_extension: z.string().optional(),
  video_codec: z.string().default('libx264'),
  audio_codec: z.string().default('copy'),
  crf: z.number().int().min(0).max(51).default(23),
  preset: PresetSchema.default('veryfast'),
  overwrite: z.boolean().default(true),
  fonts_dir: z.string().optional(),
  delete_source_videos_on_success: z.boolean().default(false),
  delete_source_ass_on_success: z.boolean().default(false),
});
