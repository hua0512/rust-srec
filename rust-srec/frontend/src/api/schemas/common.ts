import { z } from 'zod';

/**
 * Read a field the backend stores as JSON text, reporting an unusable value as
 * `null` instead of failing the surrounding parse.
 *
 * A row written by an earlier version, or edited by hand in the database, can
 * hold text that is not JSON or no longer matches `schema`. These fields are
 * parsed as part of list responses, so rejecting one row would blank the whole
 * page; degrading that single field to "not configured" keeps the rest of the
 * response usable. A value that arrives already decoded is accepted as is,
 * which is what the write paths and the config forms hand back.
 *
 * `field` names the column in the warning logged whenever a value degrades:
 * saving the row afterwards overwrites whatever was there, so the discarded
 * value has to be visible somewhere.
 */
export function jsonTextField<Schema extends z.ZodType>(
  field: string,
  schema: Schema,
) {
  return z
    .unknown()
    .transform((value): z.output<Schema> | null => {
      if (value === null) return null;
      let decoded: unknown = value;
      if (typeof value === 'string') {
        if (value.trim() === '') return null;
        try {
          decoded = JSON.parse(value);
        } catch (error) {
          console.warn(`Discarding unreadable JSON in "${field}":`, error);
          return null;
        }
      }
      // The backend writes the JSON text `null` for a column that is not
      // configured, so a decoded null is the expected value rather than a row
      // worth warning about.
      if (decoded === null) return null;
      const result = schema.safeParse(decoded);
      if (!result.success) {
        console.warn(
          `Discarding "${field}", which does not match its schema:`,
          result.error.issues,
        );
        return null;
      }
      return result.data;
    })
    .optional();
}

/**
 * `z.preprocess` step for a JSON-text column whose value must still match its
 * schema strictly: text that is not JSON becomes `null` instead of throwing,
 * so one unreadable row no longer fails a whole list response. The backend
 * cannot use such text either, so nothing is lost when a save overwrites it.
 * Valid JSON that fails the schema still fails the parse, unlike
 * `jsonTextField`, because degrading it would let the next whole-object save
 * delete a value the backend accepts.
 */
export function decodeJsonText(field: string) {
  return (value: unknown): unknown => {
    if (typeof value !== 'string') return value;
    if (value.trim() === '') return null;
    try {
      return JSON.parse(value);
    } catch (error) {
      console.warn(`Discarding unreadable JSON in "${field}":`, error);
      return null;
    }
  };
}

// --- Priority Enum ---
/** One page of a list endpoint: its items and the window and total they come from. */
export function paginated<Item extends z.ZodType>(item: Item) {
  return z.object({
    items: z.array(item),
    total: z.number(),
    limit: z.number(),
    offset: z.number(),
  });
}

export const PrioritySchema = z
  .enum(['HIGH', 'NORMAL', 'LOW'])
  .default('NORMAL');
export type Priority = z.infer<typeof PrioritySchema>;

// --- Monitoring Override Bounds ---
// Mirrors `srec_recorder::config::{MIN_OVERRIDE_CHECK_DELAY_MS, MAX_CHECK_DELAY_MS, MIN_OFFLINE_CHECK_COUNT}`.
export const MIN_OVERRIDE_CHECK_DELAY_MS = 1_000;
export const MAX_CHECK_DELAY_MS = 30 * 24 * 60 * 60 * 1_000;
export const MIN_OFFLINE_CHECK_COUNT = 1;

export const MonitoringDelayOverrideSchema = z
  .number()
  .int()
  .min(MIN_OVERRIDE_CHECK_DELAY_MS)
  .max(MAX_CHECK_DELAY_MS)
  .nullable()
  .optional();

export const MonitoringCountOverrideSchema = z
  .number()
  .int()
  .min(MIN_OFFLINE_CHECK_COUNT)
  .nullable()
  .optional();

// --- Shared Config Objects ---

// Mirrors `StreamSelectionConfig`: only `preferred_formats` is an `Option`, which the backend
// writes as `null` when unset. The other fields reject `null` there too.
export const StreamSelectionConfigObjectSchema = z.object({
  preferred_formats: z.array(z.string()).nullish(),
  preferred_media_formats: z.array(z.string()).optional(),
  preferred_qualities: z.array(z.string()).optional(),
  preferred_cdns: z.array(z.string()).optional(),
  blacklisted_cdns: z.array(z.string()).optional(),
  min_bitrate: z.number().optional(),
  max_bitrate: z.number().optional(),
});

// Every field is optional so a partial override round-trips: the backend fills
// unspecified fields from its defaults.
export const DanmuStatisticsObjectSchema = z.object({
  enabled: z.boolean().nullish(),
  top_talkers: z.number().nullish(),
  top_phrases: z.number().nullish(),
  top_gifts: z.number().nullish(),
  talker_capacity: z.number().nullish(),
  phrase_capacity: z.number().nullish(),
  gift_capacity: z.number().nullish(),
  rate_bucket_secs: z.number().nullish(),
  max_highlights: z.number().nullish(),
});
type DanmuStatisticsObject = z.infer<typeof DanmuStatisticsObjectSchema>;

/** `value` without its unset fields: the backend refuses a `null` one and discards the object. */
function setDanmuStatistics(
  value: DanmuStatisticsObject,
): DanmuStatisticsObject {
  return Object.fromEntries(
    Object.entries(value).filter(([, field]) => field != null),
  );
}

/** Danmu statistics as the global form submits them. An unset field uses the backend's default. */
export const DanmuStatisticsFormSchema =
  DanmuStatisticsObjectSchema.nullish().overwrite(
    (value) => value && setDanmuStatistics(value),
  );

/**
 * Danmu statistics as an override layer's form submits them. A layer's object replaces the
 * inherited one as a whole, so one with nothing set is sent as `null` and the layer inherits.
 */
export const DanmuStatisticsOverrideSchema =
  DanmuStatisticsObjectSchema.nullish().overwrite((value) => {
    const set = value && setDanmuStatistics(value);
    return set && Object.keys(set).length === 0 ? null : set;
  });

const DownloadRetryPolicyObjectSchema = z.object({
  max_retries: z.number().optional(),
  initial_delay_ms: z.number().optional(),
  max_delay_ms: z.number().optional(),
  backoff_multiplier: z.number().optional(),
  use_jitter: z.boolean().optional(),
});
export type DownloadRetryPolicy = z.infer<
  typeof DownloadRetryPolicyObjectSchema
>;

/** The serde defaults of the backend's `RetryPolicy`, which fill the fields a policy leaves out. */
export const DEFAULT_DOWNLOAD_RETRY_POLICY: Required<DownloadRetryPolicy> = {
  max_retries: 3,
  initial_delay_ms: 1000,
  max_delay_ms: 30000,
  backoff_multiplier: 2,
  use_jitter: true,
};

/**
 * A retry policy, stored or entered in a form. A partial one is a complete policy to the backend,
 * so the absent fields are filled in with the values it applies.
 */
export const DownloadRetryPolicySchema =
  DownloadRetryPolicyObjectSchema.overwrite((policy) => ({
    ...DEFAULT_DOWNLOAD_RETRY_POLICY,
    ...Object.fromEntries(
      Object.entries(policy).filter(([, field]) => field !== undefined),
    ),
  }));

// --- Pipeline Step Schemas ---
// Preset step: references a job preset by name
export const PresetPipelineStepSchema = z.object({
  type: z.literal('preset'),
  name: z.string(),
});

// Workflow step: references a pipeline workflow by name (expands to multiple steps)
export const WorkflowPipelineStepSchema = z.object({
  type: z.literal('workflow'),
  name: z.string(),
});

// Inline step: directly defines a processor with optional config
export const InlinePipelineStepSchema = z.object({
  type: z.literal('inline'),
  processor: z.string(),
  config: z.any().default({}).optional(),
});

// Union of all step types using discriminated union
export const PipelineStepSchema = z.discriminatedUnion('type', [
  PresetPipelineStepSchema,
  WorkflowPipelineStepSchema,
  InlinePipelineStepSchema,
]);
export type PipelineStep = z.infer<typeof PipelineStepSchema>;
