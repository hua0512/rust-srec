import { z } from 'zod';

import { JobProgressSnapshotSchema } from './session';
import { paginated } from './common';

/**
 * Epoch milliseconds as the backend serialises them: a number, a numeric
 * string, or an RFC3339 timestamp depending on the endpoint.
 */
export const TimestampMsSchema = z
  .union([z.number(), z.string()])
  .transform((v, ctx) => {
    if (typeof v === 'number') return v;

    const s = v.trim();
    if (!s) {
      ctx.addIssue({ code: z.ZodIssueCode.custom, message: 'Empty timestamp' });
      return z.NEVER;
    }

    // Accept numeric strings (epoch ms).
    if (/^\d+$/.test(s)) {
      const ms = Number(s);
      if (Number.isFinite(ms)) return ms;
    }

    // Accept RFC3339/ISO strings.
    const ms = Date.parse(s);
    if (!Number.isFinite(ms)) {
      ctx.addIssue({
        code: z.ZodIssueCode.custom,
        message: `Invalid timestamp: ${s}`,
      });
      return z.NEVER;
    }
    return ms;
  });

// --- Pipeline Schemas ---
export const JobLogEntrySchema = z.object({
  timestamp: z.string(),
  level: z.string(),
  message: z.string(),
});

/**
 * Why a processor passed over an input. Kept as a string so a reason added by a newer backend
 * still parses; `components/pipeline/skip-reasons.ts` localises the known ones.
 */
export const SkipReasonSchema = z.string();

export const SkippedInputSchema = z.object({
  path: z.string(),
  reason: SkipReasonSchema,
  detail: z.string().nullish(),
  /** The input still went on to later steps unchanged. */
  passed_on: z.boolean().default(false),
});
export type SkippedInput = z.infer<typeof SkippedInputSchema>;

/** Unknown outcome values read as unset, which shows the plain status. */
const StepOutcomeSchema = z
  .enum(['nothing_to_do', 'partially_skipped'])
  .nullish()
  .catch(null);

export const JobExecutionInfoSchema = z.object({
  current_processor: z.string().nullable().optional(),
  items_produced: z.array(z.string()),
  input_size_bytes: z.number().nullable().optional(),
  output_size_bytes: z.number().nullable().optional(),
  logs: z.array(JobLogEntrySchema),
  log_lines_total: z.number().default(0),
  log_warn_count: z.number().default(0),
  log_error_count: z.number().default(0),
  // Absent for runs recorded before skipped inputs were stored.
  skipped_inputs: z.array(SkippedInputSchema).default([]),
});

export const JobStatusSchema = z.enum([
  'PENDING',
  'PROCESSING',
  'COMPLETED',
  'FAILED',
  'CANCELLED',
]);

export const JobSchema = z.object({
  id: z.string(),
  session_id: z.string(),
  streamer_id: z.string(),
  streamer_name: z.string().nullable().optional(),
  pipeline_id: z.string().nullable().optional(),
  // Older backends omit this; treat a missing value as a standalone job.
  belongs_to_workflow: z.boolean().default(false),
  status: JobStatusSchema,
  processor_type: z.string(),
  input_path: z.array(z.string()),
  output_path: z.array(z.string()).nullish(),
  error_message: z.string().nullable().optional(),
  created_at: z.string(),
  started_at: z.string().nullable().optional(),
  completed_at: z.string().nullable().optional(),
  execution_info: JobExecutionInfoSchema.nullable().optional(),
  duration_secs: z.number().nullable().optional(),
  queue_wait_secs: z.number().nullable().optional(),
  // Set while a failed workflow step job waits for its automatic retry.
  retry_after: z.string().nullable().optional(),
  // Runs after the first; the latest run is attempt retry_count + 1.
  retry_count: z.number().default(0),
  // The step's attempt budget; only the job detail endpoint fills it.
  max_attempts: z.number().nullable().optional(),
  // `processed` or absent shows the plain status.
  outcome: z
    .enum(['processed', 'nothing_to_do', 'partially_skipped'])
    .nullish()
    .catch(null),
});
export type Job = z.infer<typeof JobSchema>;

/**
 * A job that already ended while a file operation it started, typically on an
 * unresponsive disk or network share, still holds a worker.
 */
export const StalledOperationSchema = z.object({
  job_id: z.string(),
  job_type: z.string(),
  processor: z.string(),
  worker_type: z.string(),
  streamer_id: z.string(),
  input_file_name: z.string().nullable().optional(),
  input_count: z.number(),
  ended_at: z.string(),
  stalled_secs: z.number(),
});
export type StalledOperation = z.infer<typeof StalledOperationSchema>;

export const StalledOperationListSchema = z.object({
  items: z.array(StalledOperationSchema),
});

export const JobLogsResponseSchema = paginated(JobLogEntrySchema);

// Durable per-file upload result (upload_records row) from
// GET /pipeline/jobs/{id}/uploads.
export const UploadRecordStatusSchema = z.enum([
  'COMPLETED',
  'FAILED',
  'SKIPPED',
]);
export type UploadRecordStatus = z.infer<typeof UploadRecordStatusSchema>;

export const UploadRecordSchema = z.object({
  id: z.string(),
  job_id: z.string().nullable().optional(),
  uploader: z.string(),
  local_path: z.string(),
  remote_path: z.string().nullable().optional(),
  status: UploadRecordStatusSchema,
  size_bytes: z.number().nullable().optional(),
  error: z.string().nullable().optional(),
  created_at: z.string(),
  updated_at: z.string(),
  completed_at: z.string().nullable().optional(),
});
export type UploadRecord = z.infer<typeof UploadRecordSchema>;

export const UploadRecordListSchema = z.object({
  items: z.array(UploadRecordSchema),
});

/**
 * A configuration or workflow whose stored pipeline has a matching step: one
 * naming a job preset or workflow, or an upload step choosing a saved proxy.
 */
export const StepUserSchema = z.object({
  kind: z.enum([
    'global',
    'platform',
    'template',
    'streamer',
    'workflow',
    'recipe',
  ]),
  id: z.string(),
  name: z.string(),
  removing: z.boolean(),
});
export type StepUser = z.infer<typeof StepUserSchema>;

export const JobPresetSchema = z.object({
  id: z.string(),
  name: z.string(),
  description: z.string().nullable().optional(),
  category: z.string().nullable().optional(),
  processor: z.string(),
  config: z.string().transform((str) => {
    try {
      return JSON.parse(str);
    } catch {
      return {};
    }
  }),
  /** Stored pipelines referencing this preset by name; absent from older backends. */
  used_by: z.array(StepUserSchema).optional(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type JobPreset = z.infer<typeof JobPresetSchema>;

// --- DAG Pipeline Schemas ---

export const DagStatusSchema = z.enum([
  'PENDING',
  'PROCESSING',
  'COMPLETED',
  'FAILED',
  'CANCELLED',
]);
export type DagStatus = z.infer<typeof DagStatusSchema>;

export const DagStepStatusSchema = z.enum([
  'BLOCKED',
  'PENDING',
  'PROCESSING',
  'COMPLETED',
  'FAILED',
  'CANCELLED',
]);
export type DagStepStatus = z.infer<typeof DagStepStatusSchema>;

export const DagStepSchema = z.object({
  step_id: z.string(),
  status: DagStepStatusSchema,
  job_id: z.string().nullable().optional(),
  // Null while the step has no job. A PROCESSING step whose job is PENDING is
  // queued for a worker, and one whose job is FAILED waits for its automatic
  // retry when `retry_after` is set.
  job_status: JobStatusSchema.nullish(),
  // When the job's latest attempt started.
  started_at: TimestampMsSchema.nullish(),
  // When a step waiting for its automatic retry runs again; null when no
  // retry will run.
  retry_after: TimestampMsSchema.nullish(),
  // Only while the step's job runs and has reported progress; null does not
  // mean 0%.
  progress: JobProgressSnapshotSchema.nullish(),
  depends_on: z.array(z.string()),
  outputs: z.array(z.string()),
  processor: z.string().nullish(),
  outcome: StepOutcomeSchema,
  // Set for a step that completed without a job, such as one that received no files.
  skip_reason: SkipReasonSchema.nullish(),
  // The step failed and the workflow went on without it; `outputs` are the
  // files the steps after it still received from it.
  continued_after_failure: z.boolean().optional(),
});
export type DagStep = z.infer<typeof DagStepSchema>;

/** DAG-level outcome: every step had nothing to do. */
const DagOutcomeFields = {
  steps_nothing_to_do: z.number().nullish(),
  outcome: z.enum(['nothing_to_do']).nullish().catch(null),
};

export const DagExecutionSchema = z.object({
  id: z.string(),
  name: z.string(),
  status: DagStatusSchema,
  streamer_id: z.string().nullable().optional(),
  session_id: z.string().nullable().optional(),
  total_steps: z.number(),
  completed_steps: z.number(),
  failed_steps: z.number(),
  progress_percent: z.number(),
  steps: z.array(DagStepSchema),
  error: z.string().nullable().optional(),
  created_at: TimestampMsSchema,
  updated_at: TimestampMsSchema,
  completed_at: TimestampMsSchema.nullable().optional(),
  ...DagOutcomeFields,
});

export const DagSummarySchema = z.object({
  id: z.string(),
  name: z.string(),
  status: DagStatusSchema,
  streamer_id: z.string().nullable().optional(),
  streamer_name: z.string().nullable().optional(),
  session_id: z.string().nullable().optional(),
  total_steps: z.number(),
  completed_steps: z.number(),
  failed_steps: z.number(),
  progress_percent: z.number(),
  created_at: TimestampMsSchema,
  updated_at: TimestampMsSchema,
  ...DagOutcomeFields,
});
export type DagSummary = z.infer<typeof DagSummarySchema>;

export const DagListResponseSchema = z.object({
  dags: z.array(DagSummarySchema),
  total: z.number(),
  limit: z.number(),
  offset: z.number(),
});

export const StepRetryPolicySchema = z.object({
  // Attempts in total, including the first run; 1 means no retry.
  max_attempts: z.number().int().min(1),
  // Wait before the second attempt, doubled per further attempt; the backend
  // defaults it when omitted.
  backoff_secs: z.number().int().min(0).optional(),
});

export const DagStepDefinitionSchema = z.object({
  id: z.string(),
  step: PipelineStepSchema,
  depends_on: z.array(z.string()).optional(),
  // `Option`s on the backend `DagStep`, which reads `null` as unset.
  retry: StepRetryPolicySchema.nullish(),
  timeout_secs: z.number().int().min(1).nullish(),
  /** The workflow goes on when this step fails for good. */
  continue_on_failure: z.boolean().optional(),
  /** The next stage also receives this step's files, as it does those of the last steps. */
  pass_to_next_stage: z.boolean().optional(),
});
export type DagStepDefinition = z.infer<typeof DagStepDefinitionSchema>;

export const DagPipelineDefinitionSchema = z.object({
  name: z.string(),
  steps: z.array(DagStepDefinitionSchema),
});
export type DagPipelineDefinition = z.infer<typeof DagPipelineDefinitionSchema>;

// --- Processor contracts and stage fit ---

/** A post-processing slot as the backend names it: every part, part + chat ready, stream ended. */
export const STAGES = ['segment', 'paired', 'session'] as const;
export const StageSchema = z.enum(STAGES);
export type Stage = z.infer<typeof StageSchema>;

/**
 * Stage lists drop values this build does not know, so a stage added by a newer backend leaves
 * the rest of the response readable.
 */
export const StageListSchema = z
  .array(z.string())
  .transform((values) =>
    values.filter((value): value is Stage =>
      (STAGES as readonly string[]).includes(value),
    ),
  );

export const FILE_KINDS = [
  'video',
  'audio',
  'chat',
  'subtitle',
  'image',
  'archive',
  'other',
] as const;
/** Unknown kinds read as `other` for the same reason as stage lists. */
export const FileKindSchema = z.enum(FILE_KINDS).catch('other');
export type FileKind = z.infer<typeof FileKindSchema>;

/** What a processor accepts and produces, from `GET /pipeline/processors`. */
export const ProcessorContractSchema = z.object({
  processor: z.string(),
  aliases: z.array(z.string()).default([]),
  /** Empty means any kind. */
  accepts: z.array(FileKindSchema).default([]),
  needs: z.string().optional(),
  produces: z
    .object({
      type: z.string(),
      kinds: z.array(FileKindSchema).optional(),
    })
    .optional(),
  tools: z.array(z.string()).default([]),
  checked: z.boolean().default(true),
  /** Stages the processor fits. */
  stages: StageListSchema.default([...STAGES]),
  /** Kinds the processor skips when it runs for every part. */
  skips_at_segment: z.array(FileKindSchema).default([]),
  /** Whether later steps get files it made or copied, rather than the ones it received. */
  writes_files: z.boolean().default(false),
});
export type ProcessorContract = z.infer<typeof ProcessorContractSchema>;

/**
 * A coded finding from `POST /pipeline/validate` or the lint report. `message` is the backend's
 * English text, used for codes this build has no translation for.
 */
export const ValidationIssueSchema = z.object({
  code: z.string(),
  severity: z.enum(['warning', 'info']).catch('warning'),
  step_id: z.string().nullish(),
  params: z
    .object({
      suggested_stage: StageSchema.nullish().catch(null),
      kinds: z.array(FileKindSchema).nullish(),
      tool: z.string().nullish(),
      upstream: z.array(z.string()).nullish(),
      setting: z.string().nullish(),
      detail: z.string().nullish(),
    })
    .nullish(),
  message: z.string(),
});
export type ValidationIssue = z.infer<typeof ValidationIssueSchema>;

/** One stored stage or workflow with warnings, from `GET /pipeline/lint-report`. */
export const LintReportEntrySchema = z.object({
  scope_kind: z.enum([
    'global',
    'platform',
    'template',
    'streamer',
    'workflow',
  ]),
  scope_id: z.string(),
  scope_name: z.string(),
  /** Set for a template's per-platform override pipeline. */
  platform: z.string().optional(),
  /** Null for a workflow, which is checked without a stage. */
  stage: StageSchema.nullish().catch(null),
  issues: z.array(ValidationIssueSchema),
});
export type LintReportEntry = z.infer<typeof LintReportEntrySchema>;

export const LintReportSchema = z.object({
  // An entry of a kind this build cannot open is dropped instead of failing the report.
  entries: z
    .array(LintReportEntrySchema.nullable().catch(null))
    .transform((entries) =>
      entries.filter((entry): entry is LintReportEntry => entry !== null),
    ),
});

// --- Pipeline Presets (Workflows) ---

import { PipelineStepSchema } from './common';

export const PipelinePresetSchema = z.object({
  id: z.string(),
  name: z.string(),
  description: z.string().nullable().optional(),
  dag: DagPipelineDefinitionSchema,
  created_at: z.string(),
  updated_at: z.string(),
  /**
   * Stages every step of the workflow fits. Absent from older backends; an empty list means
   * it fits none or could not be resolved, and either way nothing is suggested.
   */
  compatible_stages: StageListSchema.optional(),
  /** Stored pipelines referencing this workflow by name; absent from older backends. */
  used_by: z.array(StepUserSchema).optional(),
});
export type PipelinePreset = z.infer<typeof PipelinePresetSchema>;

export const CreatePipelinePresetRequestSchema = z.object({
  name: z.string().min(1),
  description: z.string().nullable().optional(),
  dag: DagPipelineDefinitionSchema,
});

export const UpdatePipelinePresetRequestSchema =
  CreatePipelinePresetRequestSchema;

export const PipelinePresetListResponseSchema = z.object({
  presets: z.array(PipelinePresetSchema),
  total: z.number(),
  limit: z.number(),
  offset: z.number(),
});

// --- What a simulated stream leaves behind ---

/** How far a video is from the one that was recorded. */
export const VideoRoleSchema = z.enum([
  'original',
  'converted',
  'merged',
  'burned',
]);

/** `links` is a folder of link files that point at the recording, which are no copies of it. */
export const DestinationKindSchema = z.enum(['remote', 'folder', 'links']);

export const FileBucketSchema = z.object({
  kind: FileKindSchema,
  /** Lowercase extension; empty when it cannot be told in advance. */
  format: z.string(),
  role: VideoRoleSchema.nullish(),
  /** For removed files, where a copy of them went; absent when they are gone. */
  copied_to: DestinationKindSchema.nullish(),
  count: z.number(),
});
export type FileBucket = z.infer<typeof FileBucketSchema>;

export const DestinationSummarySchema = z.object({
  kind: DestinationKindSchema,
  processor: z.string(),
  destination: z.string().nullish(),
  count: z.number(),
});
export type DestinationSummary = z.infer<typeof DestinationSummarySchema>;

export const PipelineOutcomeSchema = z.object({
  kept_local: z.array(FileBucketSchema),
  uploaded: z.array(DestinationSummarySchema),
  removed_local: z.array(FileBucketSchema),
  /** Whether a custom command runs, whose effects cannot be told in advance. */
  has_uncertain_steps: z.boolean(),
});
export type PipelineOutcome = z.infer<typeof PipelineOutcomeSchema>;

// --- Pipeline Recipes (multi-stage outcome bundles) ---

/** What a recipe makes of a sample stream of two parts. */
export const RecipeOutcomeSchema = PipelineOutcomeSchema.extend({
  /** What each stage it uses hands on of the video. */
  videos: z
    .array(
      z.object({
        stage: StageSchema,
        hands_on: z.enum(['new', 'unchanged', 'none']),
      }),
    )
    .default([]),
});

export const PipelineRecipeSchema = z.object({
  id: z.string(),
  name: z.string(),
  description: z.string().nullable().optional(),
  segment_workflow: z.string().nullable().optional(),
  paired_workflow: z.string().nullable().optional(),
  session_workflow: z.string().nullable().optional(),
  segment_dag: DagPipelineDefinitionSchema.nullable().optional(),
  paired_dag: DagPipelineDefinitionSchema.nullable().optional(),
  session_dag: DagPipelineDefinitionSchema.nullable().optional(),
  stages: StageListSchema.default([]),
  requires_danmu: z.boolean().default(false),
  required_tools: z.array(z.string()).default([]),
  missing_tools: z.array(z.string()).default([]),
  used_by: z.array(StepUserSchema).optional(),
  /** Absent while one of its workflows is missing or has errors. */
  outcome: RecipeOutcomeSchema.nullish(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type PipelineRecipe = z.infer<typeof PipelineRecipeSchema>;

export const CreatePipelineRecipeRequestSchema = z.object({
  name: z.string().min(1),
  description: z.string().nullable().optional(),
  segment_workflow: z.string().nullable().optional(),
  paired_workflow: z.string().nullable().optional(),
  session_workflow: z.string().nullable().optional(),
  requires_danmu: z.boolean().optional(),
});

export const UpdatePipelineRecipeRequestSchema =
  CreatePipelineRecipeRequestSchema;

export const PipelineRecipeListResponseSchema = z.object({
  recipes: z.array(PipelineRecipeSchema),
  total: z.number(),
  limit: z.number(),
  offset: z.number(),
});

// Batch endpoints share one item-result shape across DAGs and media outputs: the
// backend applies items sequentially without rolling back, so a request can be
// partially applied and `results` is how callers learn which IDs failed.
export const BatchItemResultSchema = z.object({
  id: z.string(),
  success: z.boolean(),
  code: z.string().optional(),
  error: z.string().optional(),
});

export const BatchResponseSchema = z.object({
  requested: z.number(),
  succeeded: z.number(),
  failed: z.number(),
  results: z.array(BatchItemResultSchema),
});
export type BatchResponse = z.infer<typeof BatchResponseSchema>;

// Mirrors the Rust `#[serde(tag = "type", rename_all = "snake_case")]` enum.
export const BatchDagActionSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('cancel') }),
  z.object({ type: z.literal('retry') }),
  z.object({ type: z.literal('delete') }),
]);
export type BatchDagAction = z.infer<typeof BatchDagActionSchema>;

/**
 * The most IDs one batch request accepts. Matches the backend's batch size
 * limits (e.g. MAX_DAG_BATCH_SIZE), so an oversized selection is rejected
 * before it reaches the network.
 */
export const MAX_BATCH_IDS = 100;

export const BatchIdsSchema = z
  .array(z.string().min(1))
  .min(1)
  .max(MAX_BATCH_IDS);

/** Rejects repeated IDs, reported against `ids`. */
export function withUniqueIds<T extends z.ZodType<{ ids: string[] }>>(
  schema: T,
  message: string,
): T {
  return schema.refine((data) => new Set(data.ids).size === data.ids.length, {
    message,
    path: ['ids'],
  });
}

export const BatchDagRequestSchema = withUniqueIds(
  z.object({
    ids: BatchIdsSchema,
    action: BatchDagActionSchema,
  }),
  'Pipeline IDs must be unique',
);

export const BatchDeleteOutputsRequestSchema = withUniqueIds(
  z.object({
    ids: BatchIdsSchema,
    delete_file: z.boolean(),
  }),
  'Output IDs must be unique',
);

export const DeleteOutputResponseSchema = z.object({
  id: z.string(),
  file_deleted: z.boolean(),
  message: z.string(),
});

// A partial temporary file an interrupted job may have left next to its
// destination. `exists` is null when the folder is unavailable, the file
// system did not answer in time, or an earlier check is still waiting on it.
export const InterruptedOutputSchema = z.object({
  id: z.string(),
  path: z.string(),
  output_path: z.string(),
  job_id: z.string(),
  created_at: z.string(),
  interrupted_at: z.string(),
  size_bytes: z.number().nullable().optional(),
  exists: z.boolean().nullable().optional(),
});
export type InterruptedOutput = z.infer<typeof InterruptedOutputSchema>;

export const InterruptedOutputListSchema = z.object({
  outputs: z.array(InterruptedOutputSchema),
  total_size_bytes: z.number(),
});
export const DeleteInterruptedOutputResponseSchema = z.object({
  id: z.string(),
  file_deleted: z.boolean(),
});

export const BatchDeleteInterruptedOutputsRequestSchema = withUniqueIds(
  z.object({
    ids: BatchIdsSchema,
    keep_files: z.boolean(),
  }),
  'Interrupted output IDs must be unique',
);

// --- Pipeline simulation (`POST /api/pipeline/preview`) ---

export const PreviewPipelineDraftSchema = z.object({
  segment_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  paired_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  session_pipeline: DagPipelineDefinitionSchema.nullable().optional(),
  record_danmu: z.boolean().nullable().optional(),
});
export type PreviewPipelineDraft = z.infer<typeof PreviewPipelineDraftSchema>;

export const PreviewStepRefSchema = z.object({
  stage: StageSchema,
  step_id: z.string(),
});
export type PreviewStepRef = z.infer<typeof PreviewStepRefSchema>;

/** Without `streamer_id`, both `sample` and `draft` are required. */
export const PreviewPipelineRequestSchema = z.object({
  streamer_id: z.string().min(1).optional(),
  session_id: z.string().min(1).optional(),
  /** A made-up stream to use instead of a recorded one. */
  sample: z
    .object({ parts: z.number().int().min(1).max(20), chat: z.boolean() })
    .optional(),
  draft: PreviewPipelineDraftSchema.optional(),
  /** The step to simulate a failure of. */
  fail: PreviewStepRefSchema.optional(),
});
export type PreviewPipelineRequest = z.infer<
  typeof PreviewPipelineRequestSchema
>;

export const PreviewStageDisabledReasonSchema = z
  .enum(['record_danmu_off', 'platform_unsupported', 'no_chat_files'])
  .catch('no_chat_files');
export type PreviewStageDisabledReason = z.infer<
  typeof PreviewStageDisabledReasonSchema
>;

export const PreviewStepSkipSchema = z.object({
  reason: SkipReasonSchema,
  detail: z.string().nullish(),
  count: z.number(),
});

/** One recorded or written file of a simulation. */
export const PreviewTracedFileSchema = z.object({
  name: z.string(),
  kind: FileKindSchema,
  format: z.string(),
  role: VideoRoleSchema.nullish(),
  made_by: PreviewStepRefSchema.nullish(),
  is_copy: z.boolean(),
  removed_by: PreviewStepRefSchema.nullish(),
  copied_to: DestinationKindSchema.nullish(),
  elsewhere: z.boolean(),
});
export type PreviewTracedFile = z.infer<typeof PreviewTracedFileSchema>;

/** `files` holds the first of `total` files, as positions in the response's `files`. */
export const PreviewFileListSchema = z.object({
  total: z.number(),
  files: z.array(z.number()),
});
export type PreviewFileList = z.infer<typeof PreviewFileListSchema>;

export const PreviewSkippedFileListSchema = z.object({
  total: z.number(),
  files: z.array(
    z.object({
      file: z.number(),
      reason: SkipReasonSchema,
      detail: z.string().nullish(),
    }),
  ),
});

export const PreviewStepFailureSchema = z.object({
  /** `assumed` when the request asked for it; otherwise what is wrong with `file`. */
  reason: z.string(),
  file: z.string().nullish(),
});
export type PreviewStepFailure = z.infer<typeof PreviewStepFailureSchema>;

export const PreviewStepSchema = z.object({
  id: z.string(),
  /** The submitted step it came from: itself, or the workflow step that embeds it. */
  submitted_id: z.string(),
  depends_on: z.array(z.string()),
  processor: z.string(),
  preset_name: z.string().nullish(),
  run_count: z.number(),
  skip_count: z.number(),
  skips: z.array(PreviewStepSkipSchema).default([]),
  destination: z.string().nullish(),
  removes_local: z.boolean(),
  uncertain: z.boolean(),
  outputs_unknown: z.boolean(),
  continue_on_failure: z.boolean(),
  /** Why it fails, if it does. */
  failure: PreviewStepFailureSchema.nullish(),
  /** Whether the failure of a step before it kept it from running. */
  stopped: z.boolean(),
  files: z.object({
    received: PreviewFileListSchema,
    written: PreviewFileListSchema,
    handed_on: PreviewFileListSchema,
    removed: PreviewFileListSchema,
    skipped: PreviewSkippedFileListSchema,
  }),
});
export type PreviewStep = z.infer<typeof PreviewStepSchema>;

export const PreviewStageSchema = z.object({
  stage: StageSchema,
  configured: z.boolean(),
  invocations: z.number(),
  disabled_reason: PreviewStageDisabledReasonSchema.nullish(),
  steps: z.array(PreviewStepSchema).default([]),
  handed_on: PreviewFileListSchema,
  issues: z.array(ValidationIssueSchema).default([]),
  errors: z.array(z.string()).default([]),
});
export type PreviewStage = z.infer<typeof PreviewStageSchema>;

/** The session fields are absent for a sample stream. */
export const PipelinePreviewResponseSchema = PipelineOutcomeSchema.extend({
  streamer_id: z.string().nullish(),
  streamer_name: z.string().nullish(),
  session_id: z.string().nullish(),
  session_start_time: z.number().nullish(),
  session_title: z.string().nullish(),
  segment_count: z.number(),
  chat_count: z.number(),
  paired_count: z.number(),
  total_size_bytes: z.number(),
  record_danmu: z.boolean(),
  danmu_unsupported: z.boolean(),
  stages: z.array(PreviewStageSchema),
  files: z.array(PreviewTracedFileSchema),
  missing_tools: z.array(z.string()).default([]),
});
export type PipelinePreviewResponse = z.infer<
  typeof PipelinePreviewResponseSchema
>;
