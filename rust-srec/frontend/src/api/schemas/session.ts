import { z } from 'zod';

// --- Lifecycle event types (mirrors `rust-srec/crates/srec-recorder/src/session/events.rs`) ---

// `OfflineSignal` uses adjacent tagging. `ConsecutiveFailures(u32)` carries
// its value as `count`; the timeline currently needs only the discriminator.
export const OfflineSignalSchema = z.object({
  type: z.string(),
  count: z.number().int().nonnegative().optional(),
});
export type OfflineSignal = z.infer<typeof OfflineSignalSchema>;

// `TerminalCauseDto` — `#[serde(tag = "type", rename_all = "snake_case")]`.
// Discriminated union so the rendering switch on `cause.type` is exhaustive.
export const TerminalCauseDtoSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('completed') }),
  z.object({ type: z.literal('failed'), kind: z.string() }),
  z.object({ type: z.literal('cancelled'), cause: z.string() }),
  z.object({ type: z.literal('rejected'), reason: z.string() }),
  z.object({ type: z.literal('streamer_offline') }),
  z.object({
    type: z.literal('definitive_offline'),
    signal: OfflineSignalSchema,
  }),
  z.object({ type: z.literal('user_disabled') }),
  z.object({ type: z.literal('out_of_schedule') }),
]);
export type TerminalCauseDto = z.infer<typeof TerminalCauseDtoSchema>;

// `SessionEventPayload` — `#[serde(tag = "kind", rename_all = "snake_case")]`.
// The discriminator matches the top-level `kind` field on the row, so a
// well-formed row always has `event.kind === event.payload.kind`.
export const SessionEventPayloadSchema = z.discriminatedUnion('kind', [
  z.object({
    kind: z.literal('session_started'),
    from_hysteresis: z.boolean(),
    title: z.string().nullable().optional(),
  }),
  z.object({
    kind: z.literal('hysteresis_entered'),
    cause: TerminalCauseDtoSchema,
    resume_deadline: z.string(),
  }),
  z.object({
    kind: z.literal('session_resumed'),
    hysteresis_duration_secs: z.number(),
  }),
  z.object({
    kind: z.literal('session_ended'),
    cause: TerminalCauseDtoSchema,
    via_hysteresis: z.boolean(),
  }),
]);
export type SessionEventPayload = z.infer<typeof SessionEventPayloadSchema>;

// One row from `session_events`, exposed via `SessionResponse.events`.
// Payload is best-effort: the backend returns `None` if the JSON didn't
// parse, and we accept that here (frontend renders the known lifecycle kind
// with a details-unavailable fallback).
export const SessionEventSchema = z.object({
  kind: z.string(),
  occurred_at: z.string(),
  payload: SessionEventPayloadSchema.nullable().optional(),
});
export type SessionEvent = z.infer<typeof SessionEventSchema>;

// --- Session Schemas ---
export const SessionSchema = z.object({
  id: z.string(),
  // Null once the streamer has been deleted: the recording history outlives
  // the streamer, so there is no streamer page left to link to.
  streamer_id: z.string().nullable(),
  streamer_name: z.string(),
  streamer_avatar: z.string().nullable().optional(),
  titles: z.array(
    z.object({
      title: z.string(),
      timestamp: z.string(),
    }),
  ),
  // Lifecycle audit log; `default([])` keeps the schema backwards-compatible
  // with sessions that ended before the migration ran.
  events: z.array(SessionEventSchema).default([]),
  title: z.string(),
  start_time: z.string(),
  end_time: z.string().nullable().optional(),
  // When the broadcast began according to the platform. Null for platforms
  // that do not report it and for sessions recorded before it was stored.
  stream_start_time: z.string().nullable().optional(),
  duration_secs: z.number().nullable().optional(),
  output_count: z.number(),
  total_size_bytes: z.number(),
  danmu_count: z.number().nullable().optional(),
  thumbnail_url: z.string().nullable().optional(),
  // Absent from older backends and for sessions with nothing to report.
  pipeline_notes: z
    .object({
      paired_skipped: z
        .object({
          segments: z.array(z.number()).default([]),
          total: z.number(),
          reason: z.string(),
        })
        .nullish(),
    })
    .nullish()
    .catch(null),
});
export type Session = z.infer<typeof SessionSchema>;

export const DanmuRatePointSchema = z.object({
  ts: z.number(),
  count: z.number(),
});

export const DanmuTopTalkerSchema = z.object({
  user_id: z.string(),
  username: z.string(),
  message_count: z.number(),
  // Overestimate bound; the true count is at least message_count - error.
  // Zero means exact. Absent on statistics stored before the field existed.
  error: z.number().optional().default(0),
  // What a gift sender paid in total, in the platform's own currency. Absent
  // for chatters, for free gifts and where the platform gives no prices.
  spent: z.object({ coins: z.number(), coin: z.string() }).optional(),
});

export const DanmuPhraseCountSchema = z.object({
  text: z.string(),
  count: z.number(),
  error: z.number().optional().default(0),
});
export type DanmuPhraseCount = z.infer<typeof DanmuPhraseCountSchema>;

export const DanmuHighlightKindSchema = z.enum(['chat', 'gift', 'mixed']);
export type DanmuHighlightKind = z.infer<typeof DanmuHighlightKindSchema>;

export const DanmuHighlightPhraseSchema = z.object({
  text: z.string(),
  count: z.number(),
});
export const DanmuHighlightSchema = z.object({
  start_ts: z.number(),
  end_ts: z.number(),
  peak_ts: z.number(),
  kind: DanmuHighlightKindSchema,
  peak_rate_per_min: z.number(),
  baseline_rate_per_min: z.number(),
  message_count: z.number(),
  unique_senders: z.number(),
  gift_count: z.number(),
  top_phrases: z.array(DanmuHighlightPhraseSchema).default([]),
  sample_messages: z.array(z.string()).default([]),
});
export type DanmuHighlight = z.infer<typeof DanmuHighlightSchema>;

export const DanmuGiftTallySchema = z.object({
  name: z.string(),
  count: z.number(),
});

export const SessionDanmuStatisticsSchema = z.object({
  session_id: z.string(),
  total_danmus: z.number(),
  // Null on statistics rows persisted before the metric existed.
  unique_talkers: z.number().nullable().optional(),
  chat_count: z.number().nullable().optional(),
  gift_count: z.number().nullable().optional(),
  duration_secs: z.number().nullable().optional(),
  start_time: z.string().nullable().optional(),
  end_time: z.string().nullable().optional(),
  // Width of one timeline bucket. The backend halves the resolution of long
  // sessions, so this varies and must not be assumed to be a minute.
  rate_bucket_secs: z.number().nullable().optional(),
  danmu_rate_timeseries: z.array(DanmuRatePointSchema),
  top_talkers: z.array(DanmuTopTalkerSchema),
  top_gifters: z.array(DanmuTopTalkerSchema).optional().default([]),
  top_gifts: z.array(DanmuGiftTallySchema).optional().default([]),
  top_phrases: z.array(DanmuPhraseCountSchema).optional().default([]),
  highlights: z.array(DanmuHighlightSchema).optional().default([]),
});

export const SessionSegmentSchema = z.object({
  id: z.string(),
  session_id: z.string(),
  segment_index: z.number(),
  file_path: z.string(),
  duration_secs: z.number(),
  size_bytes: z.number(),
  split_reason_code: z.string().nullable().optional(),
  split_reason_details: z.any().optional(),
  created_at: z.string().nullable(),
  completed_at: z.string().nullable().optional(),
  persisted_at: z.string(),
});
export type SessionSegment = z.infer<typeof SessionSegmentSchema>;

export type SessionDanmuStatistics = z.infer<
  typeof SessionDanmuStatisticsSchema
>;

/** A stage of a job that is not plain work towards its percent. */
export const JobPhaseSchema = z.enum(['finalizing', 'retrying', 'preparing']);
export type JobPhase = z.infer<typeof JobPhaseSchema>;

export const JobProgressSnapshotSchema = z.object({
  updated_at: z.string(),
  percent: z.number().nullable().optional(),
  bytes_done: z.number().nullable().optional(),
  bytes_total: z.number().nullable().optional(),
  speed_bytes_per_sec: z.number().nullable().optional(),
  eta_secs: z.number().nullable().optional(),
  out_time_ms: z.number().nullable().optional(),
  duration_ms: z.number().nullable().optional(),
  speed_x: z.number().nullable().optional(),
  files_done: z.number().nullable().optional(),
  files_total: z.number().nullable().optional(),
  // A phase this client does not know reads as plain work rather than
  // failing the response that nests the snapshot.
  phase: JobPhaseSchema.nullish().catch(undefined),
  current_file: z.string().nullish(),
  // The processor's own attempt within one job run, such as an upload
  // retried by rclone; unrelated to the job's retry count.
  attempt: z.number().nullish(),
  max_attempts: z.number().nullish(),
  raw: z.any().optional(),
});
export type JobProgressSnapshot = z.infer<typeof JobProgressSnapshotSchema>;
