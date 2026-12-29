import { z } from 'zod';

// Huya platform-specific configuration
export const HuyaPlatformValues = [
  'huya_pc_exe',
  'huya_adr',
  'huya_ios',
  'tv_huya_nftv',
  'huya_webh5',
  'tars_mp',
  'tars_mobile',
  'huya_liveshareh5',
  'random',
] as const;

export const HuyaConfigSchema = z
  .object({
    api_mode: z.enum(['WUP', 'MP', 'WEB']).nullable().optional(),
    platform: z.enum(HuyaPlatformValues).nullable().optional(),
    force_origin_quality: z.boolean().nullable().optional(),
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
  })
  .strict();

// Douyin platform-specific configuration.
//
// Every field is optional with no schema default: this shape is also an override layer on a
// streamer or template, where an absent key means "inherit" and a present one wins over the
// platform row. A schema default would turn any save into an override of every option.
export const DouyinConfigSchema = z
  .object({
    force_origin_quality: z.boolean().nullable().optional(),
    double_screen: z.boolean().nullable().optional(),
    ttwid_management_mode: z.string().nullable().optional(),
    force_mobile_api: z.boolean().nullable().optional(),
    skip_interactive_games: z.boolean().nullable().optional(),
    use_account_cookies: z.boolean().nullable().optional(),
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
  })
  .strict();

/**
 * What the extractor assumes for the Douyin switches that no configuration layer sets.
 *
 * Mirrors the extractor's own fallbacks so the platform editor can show the effective value
 * instead of an unset switch. Display only: the override layers leave an unset option absent.
 */
export const DOUYIN_CONFIG_DISPLAY_DEFAULTS = {
  force_origin_quality: false,
  double_screen: true,
  force_mobile_api: false,
  skip_interactive_games: true,
  use_account_cookies: false,
  batch_detection: false,
} as const;

// Bilibili platform-specific configuration
export const BilibiliConfigSchema = z
  .object({
    quality: z.number().nullable().optional(),
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
    split_on_title_change: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
  })
  .strict();

// Douyu platform-specific configuration
export const DouyuConfigSchema = z
  .object({
    api_mode: z.enum(['app', 'web']).nullable().optional(),
    codec: z.enum(['avc', 'hevc']).nullable().optional(),
    device_name: z.string().nullable().optional(),
    os_version: z.string().nullable().optional(),
    device_id_mode: z
      .enum(['local', 'server', 'default'])
      .nullable()
      .optional(),
    cdn: z.string().nullable().optional(),
    force_hs: z.boolean().nullable().optional(),
    disable_interactive_game: z.boolean().nullable().optional(),
    only_audio: z.boolean().nullable().optional(),
    rate: z.number().int().nonnegative().nullable().optional(),
    request_retries: z.number().int().nullable().optional(),
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
  })
  .strict();

// Twitch platform-specific configuration
export const TwitchCodecValues = ['av1', 'h265', 'h264'] as const;

export const TwitchConfigSchema = z
  .object({
    // Codecs announced to Twitch; unset means H.264 only.
    supported_codecs: z.array(z.enum(TwitchCodecValues)).nullable().optional(),
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
  })
  .strict();

// TikTok platform-specific configuration
const TikTokApiModeValues = ['auto', 'web', 'html'] as const;

export const TikTokConfigSchema = z
  .object({
    api_mode: z.enum(TikTokApiModeValues).nullable().optional(),
    force_origin_quality: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
  })
  .strict();

// Twitcasting platform-specific configuration
export const TwitcastingConfigSchema = z
  .object({
    password: z.string().nullable().optional(),
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
  })
  .strict();

// SOOP platform-specific configuration
export const SoopConfigSchema = z
  .object({
    stream_password: z.string().nullable().optional(),
    split_on_title_change: z.boolean().nullable().optional(),
  })
  .strict();

// Bigo Live platform-specific configuration. `batch_detection` enables anonymous batch checks
// (up to 500 streamers per request); choosing `notification_account` layers instant live
// notifications on top, pausing routine checks between `notification_safety_check_secs` safety
// checks (default 10 minutes) and falling back to batch polling whenever notifications fail.
// `native_stream` (on unless `false`) records the broadcaster's original stream.
export const BigoConfigSchema = z
  .object({
    stream_password: z.string().nullable().optional(),
    native_stream: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
    notification_account: z.string().nullable().optional(),
    notification_safety_check_secs: z
      .number()
      .int()
      .min(1)
      .max(86_400)
      .nullable()
      .optional(),
  })
  .strict();

/** Why the Bigo notification listener is not connected. */
export const BigoListenerReasonValues = [
  'notifications_off',
  'no_account',
  'account_unusable',
  'signed_out',
  'disconnected',
] as const;

/**
 * Why a Bigo streamer is polled instead of using notifications: the listener's reason, or one of
 * the streamer's own. `unknown` stands in for a reason this version does not know.
 */
export const BigoStreamerReasonSchema = z
  .enum([
    ...BigoListenerReasonValues,
    'streamer_disabled',
    'batch_detection_off',
    'streamlink_extractor',
    'uid_unknown',
    'subscribing',
    'follow_refused',
    'notifications_not_arriving',
    'unknown',
  ])
  .catch('unknown');
export type BigoStreamerReason = z.infer<typeof BigoStreamerReasonSchema>;

/** The Bigo live-notification listener and how each Bigo streamer is monitored. */
export const BigoNotificationStatusSchema = z.object({
  /** The Bigo platform's ID, for links to its settings; `null` without a Bigo platform. */
  platform_id: z.string().nullable(),
  state: z
    .enum(['disabled', 'connecting', 'connected', 'error'])
    .catch('error'),
  /**
   * Why the listener is not connected, or `notifications_not_arriving` while it is connected but
   * BIGO sends no notifications.
   */
  reason: BigoStreamerReasonSchema.nullable(),
  /** The listener's last error, as the server wrote it. */
  message: z.string().nullable(),
  /** Streamers whose follow and live notices BIGO confirmed on the current connection. */
  subscribed: z.number().int(),
  /** Enabled Bigo streamers that use notifications. */
  total: z.number().int(),
  /** Every Bigo streamer, disabled ones included. */
  streamers: z.array(
    z.object({
      streamer_id: z.string(),
      method: z.enum(['notifications', 'polling']).catch('polling'),
      reason: BigoStreamerReasonSchema.nullable(),
    }),
  ),
  /** Starts a check found on a subscribed streamer without a notification from BIGO. */
  missed_pushes: z.number().int(),
  /** When the latest of those was found. */
  last_missed_at: z.string().nullable(),
  /**
   * When the listener lost its connection, set only once the server's grace period for brief drops
   * has passed.
   */
  down_since: z.string().nullable(),
});
export type BigoNotificationStatus = z.infer<
  typeof BigoNotificationStatusSchema
>;

// Weibo platform-specific configuration
export const WeiboConfigSchema = z
  .object({
    batch_detection: z.boolean().nullable().optional(),
  })
  .strict();

// Redbook platform-specific configuration
export const RedBookConfigSchema = z
  .object({
    end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
    batch_detection: z.boolean().nullable().optional(),
  })
  .strict();

/** Per-platform option schemas, keyed by the lowercase platform name the backend stores. */
export const PLATFORM_CONFIG_SCHEMAS = {
  huya: HuyaConfigSchema,
  douyin: DouyinConfigSchema,
  bilibili: BilibiliConfigSchema,
  douyu: DouyuConfigSchema,
  twitch: TwitchConfigSchema,
  tiktok: TikTokConfigSchema,
  twitcasting: TwitcastingConfigSchema,
  soop: SoopConfigSchema,
  bigo: BigoConfigSchema,
  weibo: WeiboConfigSchema,
  redbook: RedBookConfigSchema,
} as const;

/** Options the recorder reads for every platform, also where the platform's form has no field. */
const CommonPlatformOptions = {
  end_stream_on_danmu_stream_closed: z.boolean().nullable().optional(),
  split_on_title_change: z.boolean().nullable().optional(),
  batch_detection: z.boolean().nullable().optional(),
  // Read when the Streamlink extractor looks up the stream, which any platform can select.
  streamlink: z
    .object({
      binary_path: z.string().nullable().optional(),
      quality: z.string().nullable().optional(),
      extra_args: z.array(z.string()).nullable().optional(),
    })
    .strict()
    .nullable()
    .optional(),
};

/** Second names the extractors read for an option that has a field under its first name. */
const PlatformOptionAliases: Record<string, z.ZodRawShape> = {
  bigo: { password: z.string().nullable().optional() },
  douyu: { onlyAudio: z.boolean().nullable().optional() },
};

/**
 * The options the raw JSON editor accepts for a platform. Unknown keys of a known platform are
 * refused: they are typing mistakes, or account fields such as `ttwid` and `device_id`, which the
 * server only takes from credential profiles.
 */
export function rawPlatformOptionsSchema(
  platformName: string | undefined,
): z.ZodType<Record<string, unknown>> {
  const key = platformName?.toLowerCase();
  if (!key || !Object.hasOwn(PLATFORM_CONFIG_SCHEMAS, key)) {
    return z.record(z.string(), z.unknown());
  }
  const schema: z.ZodObject =
    PLATFORM_CONFIG_SCHEMAS[key as keyof typeof PLATFORM_CONFIG_SCHEMAS];
  return schema.extend({
    ...CommonPlatformOptions,
    ...PlatformOptionAliases[key],
  });
}

// Union of all platform configs
export const AllPlatformConfigsSchema = z.union([
  HuyaConfigSchema,
  DouyinConfigSchema,
  BilibiliConfigSchema,
  DouyuConfigSchema,
  TwitchConfigSchema,
  TikTokConfigSchema,
  TwitcastingConfigSchema,
  SoopConfigSchema,
  BigoConfigSchema,
  WeiboConfigSchema,
  RedBookConfigSchema,
  z.record(z.string(), z.any()), // Fallback for other platforms
]);

/** Whether `value` is a plain object carrying no defined option values. */
export function isEmptyPlatformOptions(value: unknown): boolean {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return false;
  }
  return Object.values(value).every((field) => field === undefined);
}

/**
 * Platform-specific options as a form submits them.
 *
 * Editors seed every schema key with `undefined` so registering nested fields
 * does not mark the form dirty; an all-undefined object collapses back to
 * `null` so an unconfigured layer stays unset instead of storing `{}`.
 */
export const PlatformOptionsFormSchema = AllPlatformConfigsSchema.nullable()
  .optional()
  .overwrite((value) => (isEmptyPlatformOptions(value) ? null : value));

/**
 * Per-platform form schema for `platform_specific_config`.
 *
 * Enforces the known platform's field constraints (instead of falling through
 * `AllPlatformConfigsSchema`'s open fallback branch) while keeping unknown or
 * alias keys intact on existing records.
 */
export function platformOptionsFormSchema(platformName: string | undefined) {
  const key = platformName?.toLowerCase();
  const base: z.ZodType<Record<string, unknown>> =
    key && Object.hasOwn(PLATFORM_CONFIG_SCHEMAS, key)
      ? PLATFORM_CONFIG_SCHEMAS[
          key as keyof typeof PLATFORM_CONFIG_SCHEMAS
        ].loose()
      : AllPlatformConfigsSchema;
  return base
    .nullable()
    .optional()
    .overwrite((value) => (isEmptyPlatformOptions(value) ? null : value));
}

/**
 * Same collapse for a template's per-platform override entry, where omitting
 * the key keeps `platform_overrides` free of empty `platform_specific_config: null` entries.
 */
export const PlatformOptionsOverrideSchema = AllPlatformConfigsSchema.nullable()
  .optional()
  .overwrite((value) => (isEmptyPlatformOptions(value) ? undefined : value));

/**
 * Extractor selection, mirroring `ExtractorSelection` on the backend.
 *
 * `auto` dispatches on the URL; `streamlink` forces the streamlink CLI even for a URL a built-in
 * platform would otherwise handle. Independent of the download engine.
 */
export const ExtractorSelectionSchema = z.enum(['auto', 'streamlink']);
export type ExtractorSelection = z.infer<typeof ExtractorSelectionSchema>;

/**
 * A stored extractor name as the backend resolves it: matched case-insensitively, and `null`
 * (inherit) when it is unknown, so one bad row cannot fail a whole response. `trim` matches the
 * layers whose names the backend trims first. Requests and forms keep the strict
 * `ExtractorSelectionSchema`.
 */
export const extractorSelectionRead = ({ trim }: { trim: boolean }) =>
  z
    .preprocess((value) => {
      if (typeof value !== 'string') return null;
      const name = trim ? value.trim() : value;
      const selection = ExtractorSelectionSchema.safeParse(name.toLowerCase());
      return selection.success ? selection.data : null;
    }, ExtractorSelectionSchema.nullable())
    .optional();
