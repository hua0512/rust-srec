import { z } from 'zod';
import { CredentialSelectionSchema } from './credential-profiles';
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
import {
  AllPlatformConfigsSchema,
  ExtractorSelectionSchema,
  PlatformOptionsFormSchema,
  extractorSelectionRead,
} from './platform-configs';

// --- Platform Config ---
export const PlatformConfigSchema = z.object({
  id: z.string(),
  name: z.string(),
  record_danmu: z.boolean().nullable().optional(),
  credential_selection: jsonTextField(
    'credential_selection',
    CredentialSelectionSchema,
  ),
  platform_specific_config: jsonTextField(
    'platform_specific_config',
    AllPlatformConfigsSchema,
  ),
  output_folder: z.string().nullable().optional(),
  output_filename_template: z.string().nullable().optional(),
  download_engine: z.string().nullable().optional(),
  // Lenient on read only: `PlatformConfigFormSchema` and the write schema restore the strict enum.
  extractor: extractorSelectionRead({ trim: true }),
  output_file_format: z.string().nullable().optional(),
  min_segment_size_bytes: z.number().nullable().optional(),
  max_download_duration_secs: z.number().nullable().optional(),
  max_part_size_bytes: z.number().nullable().optional(),

  // Complex fields: Backend sends JSON string, we parse to object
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
  /** The platform's route; absent on a write keeps the stored one. */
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

  // Per-platform overrides for global monitoring and offline-confirmation cadence.
  // Lenient on read so pre-existing rows never fail a list load; `PlatformConfigFormSchema`
  // and the write schema restore the strict bounds.
  streamer_check_delay_ms: z.number().nullable().optional(),
  offline_check_count: z.number().nullable().optional(),
  offline_check_delay_ms: z.number().nullable().optional(),

  /** Read-only: whether danmu can be collected on this platform. */
  danmu_supported: z.boolean().optional(),
});

// Schema for Forms (expects objects, not JSON strings)
export const PlatformConfigFormSchema = PlatformConfigSchema.extend({
  extractor: ExtractorSelectionSchema.nullable().optional(),
  credential_selection: CredentialSelectionSchema.optional(),
  platform_specific_config: PlatformOptionsFormSchema,
  stream_selection_config:
    StreamSelectionConfigObjectSchema.nullable().optional(),
  danmu_statistics: DanmuStatisticsOverrideSchema,
  download_retry_policy: DownloadRetryPolicyObjectSchema.nullable().optional(),
  pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  session_complete_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  paired_segment_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  streamer_check_delay_ms: MonitoringDelayOverrideSchema,
  offline_check_count: MonitoringCountOverrideSchema,
  offline_check_delay_ms: MonitoringDelayOverrideSchema,
}).omit({ danmu_supported: true });
