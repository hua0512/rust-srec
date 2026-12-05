import { z } from 'zod';
import { msg } from '@lingui/core/macro';
import { zodText } from '@/lib/zod-i18n';
import {
  DanmuStatisticsObjectSchema,
  MAX_CHECK_DELAY_MS,
  MIN_OFFLINE_CHECK_COUNT,
  jsonTextField,
} from './common';
import {
  ExtractorSelectionSchema,
  extractorSelectionRead,
} from './platform-configs';
import { DagPipelineDefinitionSchema } from './pipeline';
import { ProxyRouteSchema } from './proxies';
import { DirectStreamFormatSchema } from './direct-downloads';
import { LicenseStatusSchema } from './license';

function isValidPublicUrl(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed) return true;
  try {
    const parsed = new URL(trimmed);
    return (
      (parsed.protocol === 'http:' || parsed.protocol === 'https:') &&
      Boolean(parsed.hostname) &&
      !parsed.username &&
      !parsed.password &&
      !parsed.search &&
      !parsed.hash
    );
  } catch {
    return false;
  }
}

const PublicUrlFormSchema = z
  .string()
  .trim()
  .refine(
    isValidPublicUrl,
    zodText(
      msg`Enter an http(s) URL without credentials, query parameters, or fragments`,
    ),
  );

// --- System Schemas ---

// Schema for reading global config from backend (parses JSON strings)
export const GlobalConfigSchema = z.object({
  output_folder: z.string(),
  output_filename_template: z.string(),
  output_file_format: z.string(),
  min_segment_size_bytes: z.number(),
  max_download_duration_secs: z.number(),
  max_part_size_bytes: z.number(),
  record_danmu: z.boolean(),
  max_concurrent_downloads: z.number(),
  max_concurrent_uploads: z.number(),
  streamer_check_delay_ms: z.number(),

  danmu_statistics: jsonTextField(
    'danmu_statistics',
    DanmuStatisticsObjectSchema,
  ),
  /** How requests connect unless a narrower scope chooses; never inherit. */
  proxy_route: ProxyRouteSchema,

  offline_check_delay_ms: z.number(),
  offline_check_count: z.number(),
  default_download_engine: z.string(),
  default_extractor: extractorSelectionRead({ trim: true }),
  max_concurrent_cpu_jobs: z.number(),
  max_concurrent_io_jobs: z.number(),
  job_history_retention_days: z.number().int().min(0),
  notification_event_log_retention_days: z.number().int().min(0),
  output_retention_days: z.number().int().min(0).max(2147483647).default(0),
  output_retention_delete_files: z.boolean().default(false),
  log_filter_directive: z.string(),
  auto_thumbnail: z.boolean().default(true),

  pipeline_cpu_job_timeout_secs: z.number(),
  pipeline_io_job_timeout_secs: z.number(),
  pipeline_execute_timeout_secs: z.number(),
  queue_freshness_threshold_ms: z.number(),
  gpu_health_probe_interval_secs: z.number(),
  stream_proxy_allow_private_targets: z.boolean().default(false),
  public_url: z.string().nullable().optional(),
  // JSON text the global PATCH stores verbatim and the backend ignores when it cannot read it.
  // Saving the form never deletes a degraded value, because that PATCH treats `null` as omitted.
  pipeline: jsonTextField('pipeline', DagPipelineDefinitionSchema),
  session_complete_pipeline: jsonTextField(
    'session_complete_pipeline',
    DagPipelineDefinitionSchema,
  ),
  paired_segment_pipeline: jsonTextField(
    'paired_segment_pipeline',
    DagPipelineDefinitionSchema,
  ),
});

// Schema for form validation - pipeline is already parsed as object
export const GlobalConfigFormSchema = z.object({
  output_folder: z.string(),
  output_filename_template: z.string(),
  output_file_format: z.string(),
  min_segment_size_bytes: z.number(),
  max_download_duration_secs: z.number(),
  max_part_size_bytes: z.number(),
  record_danmu: z.boolean(),
  max_concurrent_downloads: z.number(),
  max_concurrent_uploads: z.number(),
  streamer_check_delay_ms: z.number().int().min(1).max(MAX_CHECK_DELAY_MS),

  danmu_statistics: DanmuStatisticsObjectSchema.nullable().optional(),
  proxy_route: ProxyRouteSchema,

  offline_check_delay_ms: z.number().int().min(1).max(MAX_CHECK_DELAY_MS),
  offline_check_count: z
    .number()
    .int()
    .min(MIN_OFFLINE_CHECK_COUNT)
    .max(2147483647),
  default_download_engine: z.string(),
  default_extractor: ExtractorSelectionSchema.nullable().optional(),
  max_concurrent_cpu_jobs: z.number(),
  max_concurrent_io_jobs: z.number(),
  job_history_retention_days: z.number().int().min(0),
  notification_event_log_retention_days: z.number().int().min(0),
  output_retention_days: z.number().int().min(0).max(2147483647).default(0),
  output_retention_delete_files: z.boolean().default(false),
  log_filter_directive: z.string(),
  auto_thumbnail: z.boolean().default(true),

  pipeline_cpu_job_timeout_secs: z.number(),
  pipeline_io_job_timeout_secs: z.number(),
  pipeline_execute_timeout_secs: z.number(),
  queue_freshness_threshold_ms: z.number().int().min(0),
  gpu_health_probe_interval_secs: z.number().int().min(1),
  stream_proxy_allow_private_targets: z.boolean().default(false),
  public_url: PublicUrlFormSchema.nullable().optional(),
  // Form works with object directly (already parsed from API response)
  pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  session_complete_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  paired_segment_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
});

// Schema for writing global config to backend (keeps pipeline as object, will be stringified by config.ts).
// The request is a PATCH, so a field the caller omits carries no default: the stored value stands.
export const GlobalConfigWriteSchema = z.object({
  output_folder: z.string(),
  output_filename_template: z.string(),
  output_file_format: z.string(),
  min_segment_size_bytes: z.number(),
  max_download_duration_secs: z.number(),
  max_part_size_bytes: z.number(),
  record_danmu: z.boolean(),
  max_concurrent_downloads: z.number(),
  max_concurrent_uploads: z.number(),
  streamer_check_delay_ms: z.number().int().min(1).max(MAX_CHECK_DELAY_MS),

  danmu_statistics: DanmuStatisticsObjectSchema.nullable().optional(),
  // Omitted keeps the stored route.
  proxy_route: ProxyRouteSchema.optional(),

  offline_check_delay_ms: z.number().int().min(1).max(MAX_CHECK_DELAY_MS),
  offline_check_count: z
    .number()
    .int()
    .min(MIN_OFFLINE_CHECK_COUNT)
    .max(2147483647),
  default_download_engine: z.string(),
  default_extractor: ExtractorSelectionSchema.nullable().optional(),
  max_concurrent_cpu_jobs: z.number(),
  max_concurrent_io_jobs: z.number(),
  job_history_retention_days: z.number().int().min(0),
  notification_event_log_retention_days: z.number().int().min(0),
  output_retention_days: z.number().int().min(0).max(2147483647),
  output_retention_delete_files: z.boolean(),
  log_filter_directive: z.string(),
  auto_thumbnail: z.boolean().optional(),

  pipeline_cpu_job_timeout_secs: z.number().int().min(1),
  pipeline_io_job_timeout_secs: z.number().int().min(1),
  pipeline_execute_timeout_secs: z.number().int().min(1),
  queue_freshness_threshold_ms: z.number().int().min(0),
  gpu_health_probe_interval_secs: z.number().int().min(1),
  stream_proxy_allow_private_targets: z.boolean().optional(),
  public_url: z.string().nullable().optional(),

  // Stringified by config.ts when sending to the backend.
  pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  session_complete_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  paired_segment_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
});

// Filesystem capacity. Only `disk:` components carry it; the backend omits
// the field entirely everywhere else.
export const DiskUsageSchema = z.object({
  path: z.string(),
  mount_point: z.string(),
  total_bytes: z.number(),
  available_bytes: z.number(),
  used_bytes: z.number(),
  used_percent: z.number(),
});
export type DiskUsage = z.infer<typeof DiskUsageSchema>;

export const ComponentHealthSchema = z.object({
  name: z.string(),
  status: z.string(),
  message: z.string().nullable().optional(),
  last_check: z.string().nullable().optional(),
  check_duration_ms: z.number().nullable().optional(),
  disk: DiskUsageSchema.nullable().optional(),
});
export type ComponentHealth = z.infer<typeof ComponentHealthSchema>;

export const HealthSchema = z.object({
  status: z.string(),
  version: z.string(),
  uptime_secs: z.number(),
  cpu_usage: z.number(),
  memory_usage: z.number(),
  components: z.array(ComponentHealthSchema).default([]),
  capabilities: z.array(z.string()).default([]),
  license: LicenseStatusSchema.nullable().optional(),
});

// Pipeline counts by the status the pipeline list filters on: an unfinished
// pipeline counts as PENDING until one of its jobs is running.
export const PipelineStatsSchema = z.object({
  pending_count: z.number(),
  processing_count: z.number(),
  completed_count: z.number(),
  failed_count: z.number(),
  cancelled_count: z.number(),
  avg_duration_secs: z.number().nullable().optional(),
});
export type PipelineStats = z.infer<typeof PipelineStatsSchema>;

// Upload annotation attached to a media output (backend omits the array
// entirely when empty, hence .default([])).
export const MediaOutputUploadInfoSchema = z.object({
  uploader: z.string(),
  remote_path: z.string().nullable().optional(),
  status: z.enum(['COMPLETED', 'FAILED', 'SKIPPED']),
  completed_at: z.string().nullable().optional(),
});

export const MediaOutputSchema = z.object({
  id: z.string(),
  session_id: z.string(),
  streamer_id: z.string(),
  file_path: z.string(),
  file_size_bytes: z.number(),
  duration_secs: z.number().nullable().optional(),
  format: z.string(),
  created_at: z.string(),
  uploads: z.array(MediaOutputUploadInfoSchema).default([]),
});
export type MediaOutput = z.infer<typeof MediaOutputSchema>;

// Totals from /pipeline/outputs/summary. `by_type` ignores the file_type
// filter, so the type picker keeps every type's count while one is selected.
export const MediaOutputSummarySchema = z.object({
  total_count: z.number(),
  total_size_bytes: z.number(),
  by_type: z
    .array(
      z.object({
        file_type: z.string(),
        count: z.number(),
        size_bytes: z.number(),
      }),
    )
    .default([]),
});
export type MediaOutputSummary = z.infer<typeof MediaOutputSummarySchema>;

// NOTE: This ExtractMetadataResponse is for URL extraction, NOT media file metadata
export const ExtractMetadataResponseSchema = z.object({
  platform: z.string().nullable().optional(),
  // Only each platform config's identity: the URL check reads none of it, and the full
  // `PlatformConfigSchema` would fail that check on a row the backend still serves, such as one
  // with an unknown extractor.
  valid_platform_configs: z.array(
    z.object({ id: z.string(), name: z.string() }),
  ),
  channel_id: z.string().nullable().optional(),
  danmu_supported: z.boolean().optional(),
});
export type ExtractMetadataResponse = z.infer<
  typeof ExtractMetadataResponseSchema
>;

// --- Parse URL Schemas ---
export const ParseUrlRequestSchema = z
  .object({
    url: z.string(),
    cookies: z.string().optional(),
    credential_id: z.string().min(1).optional(),
    headers: z.record(z.string(), z.string()).optional(),
    format: DirectStreamFormatSchema.optional(),
  })
  .strict()
  .refine(
    (value) =>
      value.credential_id === undefined ||
      (value.cookies === undefined &&
        (value.headers === undefined ||
          Object.keys(value.headers).length === 0)),
    { message: 'Choose a profile or raw cookies/headers, not both' },
  );
export type ParseUrlRequest = z.infer<typeof ParseUrlRequestSchema>;

export const ManagedPlaybackSchema = z.object({
  handle: z.string().min(1),
  title: z.string(),
  artist: z.string().nullable().optional(),
  streams: z.array(
    z.object({
      url: z.string(),
      quality: z.string(),
      stream_format: z.string(),
      media_format: z.string(),
      codec: z.string().nullable().optional(),
      bitrate: z.number().nullable().optional(),
      fps: z.number().nullable().optional(),
      format_opt_in: z.boolean().optional(),
    }),
  ),
});
/** A managed stream: the proxy attaches the handle's account headers server-side. */
export const ManagedStreamSchema = z
  .object({
    playback_handle: z.string().min(1),
    stream: z.number().int().nonnegative(),
  })
  .strict();

export const ParseUrlResponseSchema = z.object({
  success: z.boolean(),
  is_live: z.boolean(),
  media_info: z.any().optional(),
  playback: ManagedPlaybackSchema.nullable().optional(),
  /** Opens the live chat stream; absent when the source has none. */
  danmu_handle: z.string().nullable().optional(),
  error: z.string().nullable().optional(),
});
export type ParseUrlResponse = z.infer<typeof ParseUrlResponseSchema>;

export const ParseMetadataResponseSchema = z.object({
  success: z.boolean(),
  is_live: z.boolean(),
  title: z.string().nullable().optional(),
  artist: z.string().nullable().optional(),
  artist_url: z.string().nullable().optional(),
  cover_url: z.string().nullable().optional(),
  error: z.string().nullable().optional(),
});
export type ParseMetadataResponse = z.infer<typeof ParseMetadataResponseSchema>;

// --- Resolve URL Schemas ---
export const ResolveUrlRequestSchema = z
  .object({
    url: z.string(),
    stream_info: z.any(),
    cookies: z.string().optional(),
  })
  .strict();
export type ResolveUrlRequest = z.infer<typeof ResolveUrlRequestSchema>;

export const ResolveUrlResponseSchema = z.object({
  success: z.boolean(),
  stream_info: z.any().optional(),
  error: z.string().nullable().optional(),
});
