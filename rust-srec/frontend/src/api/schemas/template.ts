import { z } from 'zod';
import { msg } from '@lingui/core/macro';
import { zodError } from '@/lib/zod-i18n';
import { CredentialSelectionSchema } from './credential-profiles';
import {
  ExtractorSelectionSchema,
  PlatformOptionsOverrideSchema,
  extractorSelectionRead,
} from './platform-configs';
import {
  StreamSelectionConfigObjectSchema,
  DanmuStatisticsObjectSchema,
  DanmuStatisticsOverrideSchema,
  DownloadRetryPolicyObjectSchema,
  DownloadRetryPolicyReadSchema,
  MonitoringCountOverrideSchema,
  MonitoringDelayOverrideSchema,
  jsonTextField,
} from './common';
import { ProxyRouteSchema } from './proxies';
import { DagPipelineDefinitionSchema } from './pipeline';
import { EngineConfigOverrideSchema } from './engine';

// Read schema: be permissive (don't break loading older/hand-edited templates).
const EnginesOverrideReadSchema = jsonTextField(
  'engines_override',
  z.record(z.string(), z.record(z.string(), z.any())),
);

// Write schema: validate + coerce known override fields (engine forms write into this).
const EnginesOverrideWriteSchema = z
  .record(z.string(), EngineConfigOverrideSchema)
  .optional();

// --- Template ---
export const TemplateSchema = z.object({
  id: z.string(),
  name: z.string(),
  output_folder: z.string().nullable().optional(),
  output_filename_template: z.string().nullable().optional(),
  output_file_format: z.string().nullable().optional(),
  download_engine: z.string().nullable().optional(),
  extractor: extractorSelectionRead({ trim: true }),
  record_danmu: z.boolean().nullable().optional(),
  platform_overrides: jsonTextField('platform_overrides', z.any()),
  engines_override: EnginesOverrideReadSchema,
  min_segment_size_bytes: z.number().nullable().optional(),
  max_download_duration_secs: z.number().nullable().optional(),
  max_part_size_bytes: z.number().nullable().optional(),
  stream_selection_config: jsonTextField(
    'stream_selection_config',
    StreamSelectionConfigObjectSchema,
  ),
  danmu_statistics: jsonTextField(
    'danmu_statistics',
    DanmuStatisticsObjectSchema,
  ),
  download_retry_policy: jsonTextField(
    'download_retry_policy',
    DownloadRetryPolicyReadSchema,
  ),
  proxy_route: ProxyRouteSchema.optional(),
  pipeline: jsonTextField('pipeline', DagPipelineDefinitionSchema),
  session_complete_pipeline: jsonTextField(
    'session_complete_pipeline',
    DagPipelineDefinitionSchema,
  ),
  paired_segment_pipeline: jsonTextField(
    'paired_segment_pipeline',
    DagPipelineDefinitionSchema,
  ),
  // Per-template overrides for monitoring and offline-confirmation cadence.
  // Lenient on read; `CreateTemplateRequestSchema` and `UpdateTemplateRequestSchema` enforce bounds.
  streamer_check_delay_ms: z.number().nullable().optional(),
  offline_check_count: z.number().nullable().optional(),
  offline_check_delay_ms: z.number().nullable().optional(),
  usage_count: z.number().optional(),
  created_at: z.string().optional(),
  updated_at: z.string().optional(),
});

export type Template = z.infer<typeof TemplateSchema>;

export const CreateTemplateRequestSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  // All usage fields are optional overrides
  output_folder: z.string().nullable().optional(),
  output_filename_template: z.string().nullable().optional(),
  output_file_format: z.string().nullable().optional(),
  min_segment_size_bytes: z.number().nullable().optional(),
  max_download_duration_secs: z.number().nullable().optional(),
  max_part_size_bytes: z.number().nullable().optional(),
  record_danmu: z.boolean().nullable().optional(),
  download_engine: z.string().nullable().optional(),
  extractor: ExtractorSelectionSchema.nullable().optional(),
  platform_overrides: z
    .record(
      z.string(),
      z
        .object({
          credential_selection: CredentialSelectionSchema.optional(),
          platform_specific_config: PlatformOptionsOverrideSchema,
        })
        .catchall(z.any()),
    )
    .nullable()
    .optional(),
  engines_override: EnginesOverrideWriteSchema.optional(),
  stream_selection_config:
    StreamSelectionConfigObjectSchema.nullable().optional(),
  danmu_statistics: DanmuStatisticsOverrideSchema,
  download_retry_policy: DownloadRetryPolicyObjectSchema.nullable().optional(),
  /** Omitted on create inherits; omitted on update keeps the stored route. */
  proxy_route: ProxyRouteSchema.optional(),
  pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  session_complete_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  paired_segment_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  streamer_check_delay_ms: MonitoringDelayOverrideSchema,
  offline_check_count: MonitoringCountOverrideSchema,
  offline_check_delay_ms: MonitoringDelayOverrideSchema,
});
export const UpdateTemplateRequestSchema = CreateTemplateRequestSchema;
