import { z } from 'zod';
import { msg } from '@lingui/core/macro';
import { isValidStreamerUrl } from '@/lib/url';
import { zodError } from '@/lib/zod-i18n';
import {
  CredentialSelectionSchema,
  UnavailableReasonSchema,
} from './credential-profiles';
import {
  StreamSelectionConfigObjectSchema,
  DanmuStatisticsObjectSchema,
  DanmuStatisticsOverrideSchema,
  DownloadRetryPolicySchema,
  MAX_CHECK_DELAY_MS,
  MIN_OFFLINE_CHECK_COUNT,
  MIN_OVERRIDE_CHECK_DELAY_MS,
  MonitoringCountOverrideSchema,
  MonitoringDelayOverrideSchema,
  PrioritySchema,
  decodeJsonText,
  paginated,
} from './common';
import {
  BatchIdsSchema,
  DagPipelineDefinitionSchema,
  withUniqueIds,
} from './pipeline';
import {
  AllPlatformConfigsSchema,
  ExtractorSelectionSchema,
  PlatformOptionsFormSchema,
  extractorSelectionRead,
} from './platform-configs';
import { ProxyRouteSchema } from './proxies';

// --- Streamer Schemas ---
export const StreamerStateSchema = z.enum([
  'NOT_LIVE',
  'LIVE',
  'OUT_OF_SCHEDULE',
  'OUT_OF_SPACE',
  'FATAL_ERROR',
  'NOT_FOUND',
  'INSPECTING_LIVE',
  'TEMPORAL_DISABLED',
  'ERROR',
  'DISABLED',
]);

/**
 * A monitoring override in a request payload: blanks clear to `null`, numeric
 * strings coerce to numbers, and values must stay within backend bounds.
 */
const monitoringOverrideField = (min: number, max?: number) => {
  const num =
    max !== undefined
      ? z.number().int().min(min).max(max)
      : z.number().int().min(min);
  return z
    .preprocess(
      (v) => (v === '' ? null : typeof v === 'string' ? Number(v) : v),
      num.nullable().optional(),
    )
    .nullable()
    .optional();
};

// Streamer config overrides - with preprocessors for API parsing
export const StreamerSpecificConfigSchema = z.object({
  // Use z.preprocess for all complex fields that might come as JSON strings
  stream_selection_config: z
    .preprocess(
      decodeJsonText('stream_selection_config'),
      StreamSelectionConfigObjectSchema.nullable().optional(),
    )
    .nullable()
    .optional(),

  // Absent in a response means the streamer inherits. In a request, absent
  // keeps the stored route and `{"kind":"inherit"}` resets it.
  proxy_route: ProxyRouteSchema.optional(),

  danmu_statistics: z
    .preprocess(
      decodeJsonText('danmu_statistics'),
      DanmuStatisticsObjectSchema.nullable().optional(),
    )
    .nullable()
    .optional(),

  download_retry_policy: z
    .preprocess(
      decodeJsonText('download_retry_policy'),
      DownloadRetryPolicySchema.nullable().optional(),
    )
    .nullable()
    .optional(),

  pipeline: z
    .preprocess(
      decodeJsonText('pipeline'),
      DagPipelineDefinitionSchema.nullable().optional(),
    )
    .nullable()
    .optional(),
  session_complete_pipeline: z
    .preprocess(
      decodeJsonText('session_complete_pipeline'),
      DagPipelineDefinitionSchema.nullable().optional(),
    )
    .nullable()
    .optional(),
  paired_segment_pipeline: z
    .preprocess(
      decodeJsonText('paired_segment_pipeline'),
      DagPipelineDefinitionSchema.nullable().optional(),
    )
    .nullable()
    .optional(),

  output_folder: z
    .preprocess((v) => (v === '' ? null : v), z.string().nullable().optional())
    .nullable()
    .optional(),
  output_filename_template: z
    .preprocess((v) => (v === '' ? null : v), z.string().nullable().optional())
    .nullable()
    .optional(),
  output_file_format: z
    .preprocess((v) => (v === '' ? null : v), z.string().nullable().optional())
    .nullable()
    .optional(),
  min_segment_size_bytes: z
    .preprocess(
      (v) => (v === '' ? null : typeof v === 'string' ? Number(v) : v),
      z.number().nullable().optional(),
    )
    .nullable()
    .optional(),
  max_download_duration_secs: z
    .preprocess(
      (v) => (v === '' ? null : typeof v === 'string' ? Number(v) : v),
      z.number().nullable().optional(),
    )
    .nullable()
    .optional(),
  max_part_size_bytes: z
    .preprocess(
      (v) => (v === '' ? null : typeof v === 'string' ? Number(v) : v),
      z.number().nullable().optional(),
    )
    .nullable()
    .optional(),
  record_danmu: z.boolean().nullable().optional(),
  credential_selection: CredentialSelectionSchema.optional(),
  download_engine: z
    .preprocess((v) => (v === '' ? null : v), z.string().nullable().optional())
    .nullable()
    .optional(),
  // Which extractor resolves the stream URL. Independent of `download_engine`, which only
  // decides how the resolved URL is downloaded.
  extractor: z
    .preprocess(
      (v) => (v === '' ? null : v),
      ExtractorSelectionSchema.nullable().optional(),
    )
    .nullable()
    .optional(),
  // Platform-specific extractor options for this streamer's own platform, merged over the
  // platform row's. Shallow merge: a nested object replaces its counterpart wholesale.
  platform_extras: AllPlatformConfigsSchema.nullable().optional(),
  // Per-streamer overrides for monitoring and offline-confirmation cadence.
  streamer_check_delay_ms: monitoringOverrideField(
    MIN_OVERRIDE_CHECK_DELAY_MS,
    MAX_CHECK_DELAY_MS,
  ),
  offline_check_count: monitoringOverrideField(MIN_OFFLINE_CHECK_COUNT),
  offline_check_delay_ms: monitoringOverrideField(
    MIN_OVERRIDE_CHECK_DELAY_MS,
    MAX_CHECK_DELAY_MS,
  ),
});

/**
 * A monitoring override as the backend reads it from a streamer's config: a whole number of
 * zero or more is clamped into `[min, max]`, and anything else is ignored, so the streamer inherits.
 */
const monitoringOverrideRead = (min: number, max?: number) => {
  const num =
    max !== undefined
      ? z.number().int().min(min).max(max)
      : z.number().int().min(min);
  return z
    .preprocess((value) => {
      if (
        typeof value !== 'number' ||
        !Number.isSafeInteger(value) ||
        value < 0
      ) {
        return null;
      }
      const raised = Math.max(value, min);
      return max !== undefined ? Math.min(raised, max) : raised;
    }, num.nullable())
    .optional();
};

/**
 * A streamer's config as responses carry it. The backend stores the config as free-form JSON
 * and, when resolving it, ignores or clamps values the write path would refuse, so one such
 * value must not fail the whole streamer list. Requests keep the strict
 * `StreamerSpecificConfigSchema`.
 */
export const StreamerSpecificConfigReadSchema =
  StreamerSpecificConfigSchema.extend({
    extractor: extractorSelectionRead({ trim: false }),
    streamer_check_delay_ms: monitoringOverrideRead(
      MIN_OVERRIDE_CHECK_DELAY_MS,
      MAX_CHECK_DELAY_MS,
    ),
    offline_check_count: monitoringOverrideRead(MIN_OFFLINE_CHECK_COUNT),
    offline_check_delay_ms: monitoringOverrideRead(
      MIN_OVERRIDE_CHECK_DELAY_MS,
      MAX_CHECK_DELAY_MS,
    ),
  });

/** An override the backend applies even when it is empty, so an empty one is sent as unset. */
const TextOverrideSchema = z
  .string()
  .nullish()
  .overwrite((value) => (value === '' ? null : value));

// Form-specific schema without preprocessors for proper type inference with react-hook-form
export const StreamerSpecificConfigFormSchema = z.object({
  credential_selection: CredentialSelectionSchema.optional(),
  stream_selection_config:
    StreamSelectionConfigObjectSchema.nullable().optional(),
  proxy_route: ProxyRouteSchema.optional(),
  danmu_statistics: DanmuStatisticsOverrideSchema,
  download_retry_policy: DownloadRetryPolicySchema.nullable().optional(),
  pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  session_complete_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  paired_segment_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  output_folder: TextOverrideSchema,
  output_filename_template: TextOverrideSchema,
  output_file_format: TextOverrideSchema,
  min_segment_size_bytes: z.number().nullable().optional(),
  max_download_duration_secs: z.number().nullable().optional(),
  max_part_size_bytes: z.number().nullable().optional(),
  record_danmu: z.boolean().nullable().optional(),
  download_engine: TextOverrideSchema,
  extractor: ExtractorSelectionSchema.nullable().optional(),
  platform_extras: PlatformOptionsFormSchema,
  streamer_check_delay_ms: MonitoringDelayOverrideSchema,
  offline_check_count: MonitoringCountOverrideSchema,
  offline_check_delay_ms: MonitoringDelayOverrideSchema,
});

/**
 * Set while the streamer's latest check, queued start or recovery found no
 * usable account on its platform, so nothing records until one is fixed.
 */
export const CredentialBlockSchema = z.object({
  reason: UnavailableReasonSchema,
  /** The platform whose accounts the streamer selects from. */
  platform_id: z.string(),
  /** Start of the current blocked run. */
  since: z.string(),
});
export type CredentialBlock = z.infer<typeof CredentialBlockSchema>;

export const UnrecordableReasonSchema = z
  .enum([
    'banned',
    'hidden',
    'password_protected',
    'drm_protected',
    'forbidden',
    'permission_restricted',
    'unknown',
  ])
  .catch('unknown');
export type UnrecordableReason = z.infer<typeof UnrecordableReasonSchema>;

/**
 * How the account figured in the check: none is selected, it is not used for
 * live checks, no selected one could be used, or the check used it.
 */
export const CheckAccountSchema = z
  .enum(['none', 'unused', 'unavailable', 'used'])
  .nullable()
  .catch(null);
export type CheckAccount = z.infer<typeof CheckAccountSchema>;

/**
 * Non-fatal diagnostic reported when the room or broadcast cannot currently be
 * recorded (such as a locked, hidden, password-, or DRM-protected room).
 */
export const UnrecordableInfoSchema = z.object({
  reason: UnrecordableReasonSchema,
  /** Optional timestamp when the restriction is scheduled to lift. */
  until: z.string().nullable().optional(),
  /** Absent with an older backend. */
  account: CheckAccountSchema.optional(),
});
export type UnrecordableInfo = z.infer<typeof UnrecordableInfoSchema>;

/** What a streamer needs from the user right now, as the server decides it. */
export const StreamerGroupSchema = z.enum([
  'live',
  'attention',
  'waiting',
  'disabled',
]);
export type StreamerGroup = z.infer<typeof StreamerGroupSchema>;

/** The states each group stands for with an older backend, which has no groups. */
export const STREAMER_GROUP_STATES: Record<
  StreamerGroup,
  readonly z.infer<typeof StreamerStateSchema>[]
> = {
  live: ['LIVE'],
  attention: [
    'ERROR',
    'FATAL_ERROR',
    'OUT_OF_SPACE',
    'NOT_FOUND',
    'TEMPORAL_DISABLED',
  ],
  waiting: ['NOT_LIVE', 'OUT_OF_SCHEDULE', 'INSPECTING_LIVE'],
  disabled: ['DISABLED'],
};

const StreamerResponseSchema = z.object({
  id: z.string(),
  name: z.string(),
  url: z.url(),
  avatar_url: z.string().nullable().optional(),
  platform_config_id: z.string(),
  template_id: z.string().nullable().optional(),
  state: StreamerStateSchema,
  // Absent from older backends.
  group: StreamerGroupSchema.optional(),
  priority: PrioritySchema,
  enabled: z.boolean(),
  consecutive_error_count: z.number(),
  disabled_until: z.string().nullable().optional(),
  last_error: z.string().nullable().optional(),
  last_live_time: z.string().nullable().optional(),
  credential_blocked: CredentialBlockSchema.nullable().optional(),
  unrecordable: UnrecordableInfoSchema.nullable().optional(),
  danmu_down_since: z.string().nullable().optional(),
  // Absent from older backends.
  danmu_signed_out: z.boolean().optional(),
  created_at: z.string(),
  updated_at: z.string(),
  streamer_specific_config:
    StreamerSpecificConfigReadSchema.nullable().optional(),
});

export const StreamerSchema = StreamerResponseSchema.transform((streamer) => ({
  ...streamer,
  group:
    streamer.group ??
    StreamerGroupSchema.options.find((group) =>
      STREAMER_GROUP_STATES[group].includes(streamer.state),
    ) ??
    'waiting',
}));
export type Streamer = z.infer<typeof StreamerSchema>;

export const StreamerGroupCountsSchema = z.record(
  StreamerGroupSchema,
  z.number(),
);
export type StreamerGroupCounts = z.infer<typeof StreamerGroupCountsSchema>;

export const StreamerListSchema = paginated(StreamerSchema).extend({
  /**
   * Streamers matching every filter but the group, counted by group. Absent
   * from older backends, which ignore the group filter too.
   */
  group_counts: StreamerGroupCountsSchema.optional(),
});
export type StreamerList = z.infer<typeof StreamerListSchema>;

// `platform_config_id` is absent by design: the backend derives it from `url`.
export const CreateStreamerSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  url: z.string().refine(isValidStreamerUrl, zodError(msg`Invalid URL`)),
  template_id: z.string().nullable().optional(),
  priority: PrioritySchema.optional(),
  enabled: z.boolean(),
  streamer_specific_config: StreamerSpecificConfigSchema.nullable().optional(),
});

export const UpdateStreamerSchema = CreateStreamerSchema.partial();

export const BatchStreamerActionSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('set_enabled'), enabled: z.boolean() }),
  z.object({
    type: z.literal('set_template'),
    template_id: z.string().nullable(),
  }),
  z.object({
    type: z.literal('set_priority'),
    priority: PrioritySchema.removeDefault(),
  }),
  z.object({ type: z.literal('delete') }),
]);

export type BatchStreamerAction = z.infer<typeof BatchStreamerActionSchema>;

export const BatchStreamerRequestSchema = withUniqueIds(
  z.object({
    ids: BatchIdsSchema,
    action: BatchStreamerActionSchema,
  }),
  'Streamer IDs must be unique',
);

// Form schema without preprocessors for proper type inference with react-hook-form
export const StreamerFormSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  url: z.string().refine(isValidStreamerUrl, zodError(msg`Invalid URL`)),
  template_id: z.string().nullable().optional(),
  priority: PrioritySchema.optional(),
  enabled: z.boolean(),
  streamer_specific_config:
    StreamerSpecificConfigFormSchema.nullable().optional(),
});

export type StreamerFormValues = z.infer<typeof StreamerFormSchema>;
