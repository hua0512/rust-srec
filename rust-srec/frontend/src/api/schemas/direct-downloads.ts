import { z } from 'zod';
import { ProxyRouteSchema } from './proxies';

export const DirectStreamFormatSchema = z.enum(['auto', 'flv', 'hls']);
export type DirectStreamFormat = z.infer<typeof DirectStreamFormatSchema>;

export const ResolvedStreamFormatSchema = z.enum(['flv', 'hls']);
export type ResolvedStreamFormat = z.infer<typeof ResolvedStreamFormatSchema>;

export const DirectDownloadStatusSchema = z.enum([
  'PENDING',
  'DOWNLOADING',
  'COMPLETED',
  'FAILED',
  'CANCELLED',
]);
export type DirectDownloadStatus = z.infer<typeof DirectDownloadStatusSchema>;

export const DirectDownloadFileSchema = z.object({
  index: z.number().int().nonnegative(),
  path: z.string(),
  filename: z.string(),
});
export type DirectDownloadFile = z.infer<typeof DirectDownloadFileSchema>;

export const DirectDownloadSchema = z.object({
  id: z.string(),
  name: z.string(),
  url: z.string(),
  requested_format: DirectStreamFormatSchema,
  detected_format: ResolvedStreamFormatSchema.nullable().optional(),
  is_live: z.boolean().nullable().optional(),
  status: DirectDownloadStatusSchema,
  header_names: z.array(z.string()).default([]),
  has_custom_headers: z.boolean().default(false),
  proxy_route: ProxyRouteSchema,
  engine_id: z.string().nullable().optional(),
  engine_type: z.string().nullable().optional(),
  output_dir: z.string(),
  output_filename: z.string(),
  output_format: z.string().nullable().optional(),
  max_segment_duration_secs: z.number(),
  max_segment_size_bytes: z.number(),
  pipeline_preset_id: z.string().nullable().optional(),
  pipeline_dag_id: z.string().nullable().optional(),
  output_paths: z.array(z.string()).default([]),
  files: z.array(DirectDownloadFileSchema).default([]),
  bytes_downloaded: z.number(),
  duration_secs: z.number(),
  media_duration_secs: z.number(),
  speed_bytes_per_sec: z.number(),
  segments_completed: z.number().int(),
  error_message: z.string().nullable().optional(),
  created_at: z.string(),
  started_at: z.string().nullable().optional(),
  completed_at: z.string().nullable().optional(),
  updated_at: z.string(),
});
export type DirectDownload = z.infer<typeof DirectDownloadSchema>;

export const DirectDownloadListResponseSchema = z.object({
  items: z.array(DirectDownloadSchema),
  total: z.number().int().nonnegative(),
  limit: z.number().int().positive(),
  offset: z.number().int().nonnegative(),
});
export type DirectDownloadListResponse = z.infer<
  typeof DirectDownloadListResponseSchema
>;

export const DirectDownloadStatsSchema = z.object({
  total: z.number().int().nonnegative(),
  pending: z.number().int().nonnegative(),
  downloading: z.number().int().nonnegative(),
  completed: z.number().int().nonnegative(),
  failed: z.number().int().nonnegative(),
  cancelled: z.number().int().nonnegative(),
  active_speed_bytes_per_sec: z.number().nonnegative(),
});
export type DirectDownloadStats = z.infer<typeof DirectDownloadStatsSchema>;

export const DirectHlsVariantSchema = z.object({
  url: z.string(),
  bandwidth: z.number(),
  resolution: z.string().nullable().optional(),
  codecs: z.string().nullable().optional(),
  frame_rate: z.number().nullable().optional(),
});
export type DirectHlsVariant = z.infer<typeof DirectHlsVariantSchema>;

export const ProbeDirectDownloadRequestSchema = z
  .object({
    url: z.string().trim().min(1),
    format: DirectStreamFormatSchema.optional(),
    headers: z.record(z.string(), z.string()).optional(),
    proxy_route: ProxyRouteSchema.optional(),
  })
  .strict();
export type ProbeDirectDownloadRequest = z.infer<
  typeof ProbeDirectDownloadRequestSchema
>;

export const ProbeDirectDownloadResponseSchema = z.object({
  final_url: z.string(),
  format: ResolvedStreamFormatSchema,
  is_live: z.boolean().nullable().optional(),
  content_type: z.string().nullable().optional(),
  content_length: z.number().nullable().optional(),
  suggested_name: z.string(),
  variants: z.array(DirectHlsVariantSchema).default([]),
});
export type ProbeDirectDownloadResponse = z.infer<
  typeof ProbeDirectDownloadResponseSchema
>;

export const CreateDirectDownloadRequestSchema = z
  .object({
    url: z.string().trim().min(1),
    name: z.string().optional(),
    format: DirectStreamFormatSchema.optional(),
    headers: z.record(z.string(), z.string()).optional(),
    proxy_route: ProxyRouteSchema.optional(),
    engine_id: z.string().optional(),
    output_dir: z.string().optional(),
    output_filename: z.string().optional(),
    output_format: z.string().optional(),
    max_segment_duration_secs: z.number().int().nonnegative().optional(),
    max_segment_size_bytes: z.number().int().nonnegative().optional(),
    pipeline_preset_id: z.string().optional(),
  })
  .strict();
export type CreateDirectDownloadRequest = z.infer<
  typeof CreateDirectDownloadRequestSchema
>;

export const BatchCreateDirectDownloadRequestSchema = z
  .object({
    items: z.array(CreateDirectDownloadRequestSchema).min(1).max(50),
  })
  .strict();
export type BatchCreateDirectDownloadRequest = z.infer<
  typeof BatchCreateDirectDownloadRequestSchema
>;

export const BatchCreateDirectDownloadItemResultSchema = z.object({
  url: z.string(),
  success: z.boolean(),
  item: DirectDownloadSchema.nullable().optional(),
  error: z.string().nullable().optional(),
});

export const BatchCreateDirectDownloadResponseSchema = z.object({
  requested: z.number().int().nonnegative(),
  succeeded: z.number().int().nonnegative(),
  failed: z.number().int().nonnegative(),
  results: z.array(BatchCreateDirectDownloadItemResultSchema),
});
export type BatchCreateDirectDownloadResponse = z.infer<
  typeof BatchCreateDirectDownloadResponseSchema
>;

export const RetryDirectDownloadRequestSchema = z
  .object({
    url: z.string().trim().min(1).optional(),
    format: DirectStreamFormatSchema.optional(),
    headers: z.record(z.string(), z.string()).optional(),
    proxy_route: ProxyRouteSchema.optional(),
    engine_id: z.string().nullable().optional(),
  })
  .strict();
export type RetryDirectDownloadRequest = z.infer<
  typeof RetryDirectDownloadRequestSchema
>;

export const DeleteDirectDownloadResponseSchema = z.object({
  id: z.string(),
  files_deleted: z.number().int().nonnegative(),
  message: z.string(),
});
export type DeleteDirectDownloadResponse = z.infer<
  typeof DeleteDirectDownloadResponseSchema
>;

export const DirectDownloadWsMessageSchema = z.discriminatedUnion('type', [
  z.object({
    type: z.literal('snapshot'),
    active: z.array(DirectDownloadSchema),
  }),
  z.object({
    type: z.literal('created'),
    item: DirectDownloadSchema,
  }),
  z.object({
    type: z.literal('updated'),
    item: DirectDownloadSchema,
  }),
  z.object({
    type: z.literal('progress'),
    id: z.string(),
    status: DirectDownloadStatusSchema.optional(),
    bytes_downloaded: z.number(),
    duration_secs: z.number(),
    media_duration_secs: z.number(),
    speed_bytes_per_sec: z.number(),
    segments_completed: z.number().int(),
  }),
  z.object({
    type: z.literal('deleted'),
    id: z.string(),
  }),
]);
export type DirectDownloadWsMessage = z.infer<
  typeof DirectDownloadWsMessageSchema
>;
