import { z } from 'zod';
import { FILE_KINDS } from '@/api/schemas/pipeline';
import { ProxyRouteSchema } from '@/api/schemas/proxies';
import { msg } from '@lingui/core/macro';
import { zodError, zodText } from '@/lib/zod-i18n';

// Normalisers for the fields that are an `Option` in the backend's processor configs. Configs
// written through the API or an import may hold `null` in them, which the backend reads as unset.
const optionalValue = <T extends z.ZodType>(schema: T) =>
  schema.nullish().transform((value) => value ?? undefined);

const valueOrDefault = <T extends z.ZodType>(
  schema: T,
  fallback: NonNullable<z.output<T>>,
) => schema.nullish().transform((value) => value ?? fallback);

const optionalString = optionalValue(z.string());

const optionalTrimmedString = z
  .string()
  .nullish()
  .transform((value) => value?.trim() || undefined);

const optionalNumber = optionalValue(z.number());

const optionalPositiveInt = optionalValue(z.number().int().positive());

const optionalNonNegativeNumber = optionalValue(z.number().nonnegative());

const optionalProxyRoute = optionalValue(ProxyRouteSchema);

function stripUndefinedKeys<T extends Record<string, unknown>>(config: T): T {
  for (const key of Object.keys(config) as Array<keyof T>) {
    if (config[key] === undefined) {
      delete config[key];
    }
  }
  return config;
}

// --- Remux Processor ---
const VideoCodecSchema = z.preprocess((value) => {
  if (
    value &&
    typeof value === 'object' &&
    'custom' in value &&
    typeof (value as { custom: unknown }).custom === 'string'
  ) {
    return (value as { custom: string }).custom;
  }
  return value;
}, z.string().trim().min(1));
// Mirrors `AudioCodec` in `remux.rs`, which reads any other encoder from an object.
const AudioCodecSchema = z.union([
  z.enum(['copy', 'aac', 'mp3', 'opus', 'flac', 'none']),
  z.object({ custom: z.string().trim().min(1) }),
]);
const PresetSchema = z.string().trim().min(1);

export const RemuxConfigSchema = z
  .object({
    video_codec: VideoCodecSchema.default('copy'),
    audio_codec: AudioCodecSchema.default('copy'),
    format: optionalString,
    video_bitrate: optionalString,
    audio_bitrate: optionalString,
    crf: optionalValue(z.number().min(0).max(255)),
    preset: optionalValue(PresetSchema),
    resolution: optionalString,
    fps: optionalNumber,
    start_time: optionalNumber,
    duration: optionalNumber,
    end_time: optionalNumber,
    video_filter: optionalString,
    audio_filter: optionalString,
    hwaccel: optionalString,
    hwaccel_device: optionalString,
    input_options: z.array(z.string()).default([]),
    output_options: z.array(z.string()).default([]),
    faststart: z.boolean().default(true),
    overwrite: z.boolean().default(true),
    map_streams: z.array(z.string()).default([]),
    include_recording_metadata: z.boolean().default(false),
    metadata: z.array(z.tuple([z.string(), z.string()])).default([]),
    remove_input_on_success: z.boolean().default(false).optional(),
  })
  .transform(stripUndefinedKeys);

// --- Merge Processor ---
// Mirrors `MergeConfig` in `rust-srec/crates/srec-processors/src/processors/merge.rs`.
export const MergeConfigSchema = z
  .object({
    format: optionalString,
    output_path: optionalString,
    faststart: z.boolean().default(true),
    overwrite: z.boolean().default(true),
    remove_input_on_success: z.boolean().default(false),
    merge_chat: z.boolean().default(true),
    delete_source_xml_on_success: z.boolean().default(false),
    passthrough_non_video: z.boolean().default(true),
    extra_args: z.array(z.string()).default([]),
  })
  .transform(stripUndefinedKeys);

// --- Rclone Processor ---
const RcloneOperationSchema = z.enum(['copy', 'move', 'sync']);
export const TimeAnchorSchema = z.enum(['job_created', 'session_start']);
export type TimeAnchor = z.infer<typeof TimeAnchorSchema>;

export const RcloneConfigSchema = z
  .object({
    // Attempts per transfer and destination `mkdir`; see `RcloneConfig` in
    // `src/pipeline/processors/rclone.rs`.
    max_retries: valueOrDefault(z.number().int().min(1), 3),
    destination_root: optionalString,
    config_path: optionalString,
    operation: RcloneOperationSchema.default('copy'),
    time_anchor: TimeAnchorSchema.default('job_created'),
    args: z.array(z.string()).default([]),

    // Throughput / bandwidth controls (rclone CLI flags). Empty/undefined
    // means "use rclone's default" -- we don't want the form to start
    // shadowing rclone's own defaults if those ever change.
    bwlimit: optionalString,
    bwlimit_file: optionalString,
    transfers: optionalPositiveInt,
    checkers: optionalPositiveInt,
    tpslimit: optionalNonNegativeNumber,
    tpslimit_burst: optionalValue(z.number().int().nonnegative()),
    multi_thread_streams: optionalValue(z.number().int().nonnegative()),
    multi_thread_cutoff: optionalString,
    proxy_route: optionalProxyRoute,
  })
  .transform(stripUndefinedKeys);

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
export const BaiduPcsConfigSchema = z
  .object({
    binary_path: optionalString,
    config_dir: optionalString,
    destination_root: optionalString,
    time_anchor: TimeAnchorSchema.default('job_created'),
    policy: BaiduPcsPolicySchema.default('skip'),
    norapid: z.boolean().default(false),
    args: z.array(z.string()).default([]),
    max_retries: z.number().int().min(1).max(10).default(3),
    remove_source_after_upload: z.boolean().default(false),
    proxy_route: optionalProxyRoute,
  })
  .transform(stripUndefinedKeys);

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

// --- CloudDrive2 Processor ---

/**
 * Whether `value` can be a CloudDrive2 destination: `/` followed by the name
 * of a drive mounted in CloudDrive2, such as `/115/Recordings`. The backend
 * fails a job whose destination is empty or lacks the drive, so the step
 * editor and the setup wizard ask for one before saving.
 */
export function isCloudDrive2Destination(value: string): boolean {
  return /^\/[^/]/.test(value.trim());
}

// Mirrors `CloudDrive2Config` in `rust-srec/crates/srec-processors/src/processors/clouddrive2.rs`.
export const CloudDrive2ConfigSchema = z.object({
  destination_root: z
    .string()
    .trim()
    .min(1, zodError(msg`Destination folder is required`))
    .refine(
      (value) => value === '' || isCloudDrive2Destination(value),
      zodError(
        msg`Start with / and the name of a drive in CloudDrive2, such as /115/Recordings`,
      ),
    ),
  time_anchor: TimeAnchorSchema.default('job_created'),
  max_retries: z.number().int().min(1).max(10).default(3),
  remove_source_after_upload: z.boolean().default(false),
});

// --- Thumbnail Processor ---
// Mirrors `ThumbnailConfig` in `src/pipeline/processors/thumbnail.rs`. A field
// missing here is stripped on save, and the backend then falls back to its
// default for it.
export const ThumbnailConfigSchema = z.object({
  timestamp_secs: z.number().min(0).default(10),
  width: z.number().int().positive().default(320), // Match backend default
  quality: z.number().int().min(1).max(31).default(2), // 1-31 for qscale
  preserve_resolution: z.boolean().default(false),
  filename_suffix: optionalTrimmedString,
});

// --- Audio Extract Processor ---
const AudioFormatSchema = z.enum(['mp3', 'aac', 'flac', 'opus']);

export const AudioExtractConfigSchema = z
  .object({
    format: optionalValue(AudioFormatSchema), // If null -> copy
    bitrate: optionalString,
    sample_rate: optionalValue(z.number().int()),
    channels: optionalValue(z.number().int()),
    output_path: optionalString,
    overwrite: z.boolean().default(true),
  })
  .transform(stripUndefinedKeys);

// --- Compression Processor ---
const ArchiveFormatSchema = z.enum(['zip', 'targz']);

export const CompressionConfigSchema = z
  .object({
    format: ArchiveFormatSchema.default('zip'),
    compression_level: z.number().int().min(0).max(9).default(6),
    output_path: optionalString,
    overwrite: z.boolean().default(true),
    preserve_paths: z.boolean().default(false),
  })
  .transform(stripUndefinedKeys);

// --- Copy/Move Processor ---
const CopyMoveOperationSchema = z.enum(['copy', 'move']);

export const CopyMoveConfigSchema = z
  .object({
    operation: CopyMoveOperationSchema.default('copy'),
    destination: z.string().min(1, zodError(msg`Destination is required`)),
    time_anchor: optionalValue(TimeAnchorSchema),
    create_dirs: z.boolean().default(true),
    verify_integrity: z.boolean().default(true),
    overwrite: z.boolean().default(false),
    exclude_patterns: z.array(z.string()).default([]),
  })
  .transform(stripUndefinedKeys);

// --- STRM Processor ---
// Mirrors `StrmConfig` in `rust-srec/crates/srec-processors/src/processors/strm.rs`.
export const StrmConfigSchema = z.object({
  destination: z.string().min(1, zodError(msg`Destination is required`)),
  content: z.string().min(1, zodError(msg`Link template is required`)),
  time_anchor: TimeAnchorSchema.default('session_start'),
  copy_companions: z.boolean().default(false),
});

// --- Delete Processor ---
export const DeleteConfigSchema = z.object({
  max_retries: z.number().int().default(3),
  retry_delay_ms: z.number().int().default(100),
  // Only the "When the stream ends" stage looks at this one.
  include_paired_outputs: z.boolean().default(false),
});

// --- Metadata Processor ---
export const MetadataConfigSchema = z
  .object({
    artist: optionalString,
    title: optionalString,
    date: optionalString,
    album: optionalString,
    comment: optionalString,
    custom: z.record(z.string(), z.string()).default({}),
    output_path: optionalString,
    overwrite: z.boolean().default(true),
    remove_input_on_success: z.boolean().default(false).optional(),
  })
  .transform(stripUndefinedKeys);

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
    // The files to run on; none chosen means all of them.
    input_kinds: z.array(z.enum(FILE_KINDS)).nullable().optional(),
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
    if (!config.input_kinds?.length) delete config.input_kinds;
    return config;
  });

// --- DanmakuFactory Processor ---
const DanmakuResolutionModeSchema = z.enum([
  'match_aspect',
  'match_video',
  'fixed',
]);
const DanmakuWidthModeSchema = z.enum(['proportional', 'legacy']);
const DanmakuScrollSpeedSchema = z.enum([
  'bilibili_smooth',
  'constant_duration',
]);

const optionalBoolean = z
  .boolean()
  .nullable()
  .optional()
  .transform((value) => value ?? undefined);

const optionalBoundedInt = (min: number, max?: number) => {
  const base =
    max !== undefined
      ? z.number().int().min(min).max(max)
      : z.number().int().min(min);
  return base
    .nullable()
    .optional()
    .transform((value) => value ?? undefined);
};

const optionalSignedInt = z
  .number()
  .int()
  .nullable()
  .optional()
  .transform((value) => value ?? undefined);

const optionalBoundedFloat = (
  min: number,
  max?: number,
  exclusiveMin = false,
) => {
  let base = exclusiveMin ? z.number().gt(min) : z.number().min(min);
  if (max !== undefined) {
    base = base.max(max);
  }
  return base
    .nullable()
    .optional()
    .transform((value) => value ?? undefined);
};

// Mirrors `DanmakuFactoryConfig` in `rust-srec/crates/srec-processors/src/processors/danmaku_factory.rs`.
export const DanmakuFactoryConfigSchema = z
  .object({
    binary_path: optionalTrimmedString,
    args: z.array(z.string()).default(['-i', '{input}', '-o', '{output}']),
    extra_args: z.array(z.string()).default([]),
    overwrite: z.boolean().default(true),
    verify_output_exists: z.boolean().default(true),
    prefer_manifest: z.boolean().default(true),
    passthrough_inputs: z.boolean().default(true),
    delete_source_xml_on_success: z.boolean().default(false),
    resolution_mode: DanmakuResolutionModeSchema.nullable()
      .optional()
      .transform((value) => value ?? undefined),
    width: optionalBoundedInt(1, 16384),
    height: optionalBoundedInt(1, 16384),
    display_area: optionalBoundedFloat(0, 1, true),
    scroll_area: optionalBoundedFloat(0, 1, true),
    scroll_time: optionalBoundedFloat(0, 3600, true),
    scroll_speed: DanmakuScrollSpeedSchema.nullable()
      .optional()
      .transform((value) => value ?? undefined),
    fix_time: optionalBoundedFloat(0, 3600, true),
    density: optionalBoundedInt(-1),
    line_spacing: optionalSignedInt,
    top_margin: optionalSignedInt,
    bottom_margin: optionalSignedInt,
    width_mode: DanmakuWidthModeSchema.nullable()
      .optional()
      .transform((value) => value ?? undefined),
    font_name: optionalTrimmedString,
    font_size: optionalBoundedInt(1, 4096),
    font_size_strict: optionalBoolean,
    font_size_norm: optionalBoolean,
    bold: optionalBoolean,
    opacity: optionalBoundedInt(1, 255),
    outline: optionalBoundedFloat(0, 4),
    outline_blur: optionalBoundedFloat(0, 100),
    outline_opacity: optionalBoundedInt(0, 255),
    shadow: optionalBoundedFloat(0, 4),
    block_modes: z.array(z.string()).default([]),
    save_blocked: optionalBoolean,
    show_usernames: optionalBoolean,
    show_msgbox: optionalBoolean,
    msgbox_font_size: optionalBoundedInt(1, 4096),
    msgbox_duration: optionalBoundedFloat(0),
    gift_min_price: optionalBoundedFloat(0),
    stat_modes: z.array(z.string()).default([]),
  })
  .transform(stripUndefinedKeys);

// --- ASS Burn-in Processor ---
const AssMatchStrategySchema = z.enum(['manifest', 'stem']);

export const AssBurninConfigSchema = z
  .object({
    ffmpeg_path: optionalString,
    match_strategy: AssMatchStrategySchema.default('manifest'),
    require_ass: z.boolean().default(true),
    passthrough_inputs: z.boolean().default(true),
    exclude_ass_from_passthrough: z.boolean().default(false),
    output_extension: optionalString,
    video_codec: valueOrDefault(z.string().trim().min(1), 'libx264'),
    audio_codec: valueOrDefault(z.string(), 'copy'),
    video_bitrate: optionalString,
    crf: z.number().int().min(0).max(255).default(23),
    preset: PresetSchema.default('veryfast'),
    hwaccel: optionalString,
    hwaccel_device: optionalString,
    output_options: z.array(z.string()).default([]),
    overwrite: z.boolean().default(true),
    fonts_dir: optionalString,
    delete_source_videos_on_success: z.boolean().default(false),
    delete_source_ass_on_success: z.boolean().default(false),
  })
  .transform(stripUndefinedKeys);
