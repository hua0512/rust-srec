import { z } from 'zod';
import { msg } from '@lingui/core/macro';
import { zodError, zodText } from '@/lib/zod-i18n';

import { jsonTextField } from './common';
import { ProxyRouteSchema } from './proxies';
import { TimestampMsSchema } from './pipeline';

const ChannelTypeSchema = z.enum([
  'Discord',
  'Email',
  'Gotify',
  'Telegram',
  'Webhook',
]);
export type ChannelType = z.infer<typeof ChannelTypeSchema>;

/**
 * Language a channel renders its notifications in. Empty means "follow the server", which is
 * what the backend's `parse_channel_locale` normalizes to no override.
 */
const NotificationLocaleSchema = z
  .enum(['', 'en', 'zh-CN'])
  .default('')
  .catch('');

/** Request timeout of an HTTP channel. The backend clamps anything longer to 300 s. */
const ChannelTimeoutSchema = z.number().int().positive().max(300).default(30);

// Settings schemas
const DiscordSettingsSchema = z.object({
  webhook_url: z.url(),
  username: z.string().optional(),
  avatar_url: z.url().optional(),
  min_priority: z.number().int().min(0).max(10).default(5),
  locale: NotificationLocaleSchema,
  enabled: z.boolean().default(true),
});

export const EmailSettingsSchema = z
  .object({
    smtp_host: z.string().min(1),
    smtp_port: z.number().int().positive().max(65535),
    // Always sent, empty when the relay needs no credentials: `EmailChannelSettings` declares
    // both as plain `String`, and `NotificationService::build_channel` maps "" to `None`.
    username: z.string(),
    password: z.string(),
    from_address: z.email(),
    to_addresses: z.array(z.email()).min(1),
    use_tls: z.boolean().default(true),
    min_priority: z.number().int().min(0).max(10).default(8),
    locale: NotificationLocaleSchema,
    enabled: z.boolean().default(true),
  })
  // `EmailChannel::build_transport` rejects a half-configured credential pair, so catch it here
  // instead of letting the channel fail at delivery time.
  .superRefine((data, ctx) => {
    const hasUsername = data.username.trim().length > 0;
    const hasPassword = data.password.length > 0;
    if (hasUsername === hasPassword) return;
    ctx.addIssue({
      code: 'custom',
      path: [hasUsername ? 'password' : 'username'],
      message: zodText(
        msg`Set both a username and a password, or leave both empty`,
      ),
    });
  });

const WebhookAuthTypeSchema = z.enum(['None', 'Bearer', 'Basic', 'Header']);
export type WebhookAuthType = z.infer<typeof WebhookAuthTypeSchema>;

const WebhookAuthSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('None') }),
  z.object({ type: z.literal('Bearer'), token: z.string() }),
  z.object({
    type: z.literal('Basic'),
    username: z.string(),
    password: z.string(),
  }),
  z.object({ type: z.literal('Header'), name: z.string(), value: z.string() }),
]);
export type WebhookAuth = z.infer<typeof WebhookAuthSchema>;

const WebhookSettingsSchema = z.object({
  url: z.url(),
  headers: z.array(z.tuple([z.string(), z.string()])).optional(),
  method: z.string().default('POST'),
  auth: WebhookAuthSchema.optional(),
  min_priority: z.number().int().min(0).max(10).default(2),
  locale: NotificationLocaleSchema,
  enabled: z.boolean().default(true),
  timeout_secs: ChannelTimeoutSchema,
});

const OptionalTopicIdSchema = z.preprocess(
  (value) => {
    if (value === '' || value === null || value === undefined) return null;
    if (typeof value === 'string') {
      const trimmed = value.trim();
      if (!trimmed) return null;
      return Number(trimmed);
    }
    return value;
  },
  z
    .number()
    .int(zodError(msg`Topic ID must be a whole number`))
    .positive(zodError(msg`Topic ID must be greater than zero`))
    .nullable(),
);

export const TelegramMessageStyleSchema = z.enum(['card', 'compact', 'plain']);
export type TelegramMessageStyle = z.infer<typeof TelegramMessageStyleSchema>;

export const TelegramTopicRoutesSchema = z.object({
  stream: OptionalTopicIdSchema.optional(),
  download: OptionalTopicIdSchema.optional(),
  pipeline: OptionalTopicIdSchema.optional(),
  system: OptionalTopicIdSchema.optional(),
});

export const TelegramSilentBelowSchema = z.union([
  z.literal('none'),
  z.number().int().min(0).max(10),
]);

export const TelegramSettingsSchema = z.object({
  bot_token: z.string().min(1),
  chat_id: z.string().min(1),
  parse_mode: z.enum(['', 'HTML', 'Markdown', 'MarkdownV2']).default('HTML'),
  style: TelegramMessageStyleSchema.default('card'),
  min_priority: z.number().int().min(0).max(10).default(5),
  locale: NotificationLocaleSchema,
  enabled: z.boolean().default(true),
  message_thread_id: OptionalTopicIdSchema.optional(),
  topic_routes: TelegramTopicRoutesSchema.optional(),
  silent_below_priority: TelegramSilentBelowSchema.default(5),
  disable_link_preview: z.boolean().default(true),
  send_cover_photo: z.boolean().default(true),
  session_live_card: z.boolean().default(true),
  show_action_buttons: z.boolean().default(true),
});

const GotifySettingsSchema = z.object({
  server_url: z.string().url(),
  app_token: z.string().min(1),
  min_priority: z.number().int().min(0).max(10).default(5),
  locale: NotificationLocaleSchema,
  enabled: z.boolean().default(true),
  timeout_secs: ChannelTimeoutSchema,
});

export const NotificationChannelSchema = z.object({
  id: z.uuid(),
  name: z.string().min(1),
  channel_type: ChannelTypeSchema,
  settings: jsonTextField(
    'notification channel settings',
    z.record(z.string(), z.json()),
  ),
  /** How deliveries connect; email channels always connect directly. */
  proxy_route: ProxyRouteSchema.default({ kind: 'inherit' }),
});

export type NotificationChannel = z.infer<typeof NotificationChannelSchema>;

export const CreateChannelRequestSchema = z.object({
  name: z.string().min(1),
  channel_type: ChannelTypeSchema,
  settings: z.string(),
  proxy_route: ProxyRouteSchema.optional(),
});

export const UpdateChannelRequestSchema = z.object({
  name: z.string().min(1),
  settings: z.string(),
  /** Omitted keeps the stored route. */
  proxy_route: ProxyRouteSchema.optional(),
});

export const NotificationEventTypeInfoSchema = z.object({
  event_type: z.string(),
  label: z.string(),
  priority: z.number().int(),
});

export type NotificationEventTypeInfo = z.infer<
  typeof NotificationEventTypeInfoSchema
>;

export const NotificationEventLogSchema = z.object({
  id: z.uuid(),
  event_type: z.string(),
  priority: z.number().int(),
  payload: z.string(),
  streamer_id: z.string().optional().nullable(),
  created_at: TimestampMsSchema,
});

export type NotificationEventLog = z.infer<typeof NotificationEventLogSchema>;

export const WebPushSubscriptionSchema = z.object({
  id: z.uuid(),
  endpoint: z.string().url(),
  min_priority: z.number().int(),
  created_at: TimestampMsSchema,
  updated_at: TimestampMsSchema,
});
export type WebPushSubscription = z.infer<typeof WebPushSubscriptionSchema>;

// Form-specific schemas for each channel type (used for runtime validation)
const DiscordChannelFormSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  channel_type: z.literal('Discord'),
  settings: DiscordSettingsSchema,
});

const EmailChannelFormSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  channel_type: z.literal('Email'),
  settings: EmailSettingsSchema,
});

const GotifyChannelFormSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  channel_type: z.literal('Gotify'),
  settings: GotifySettingsSchema,
});

const WebhookChannelFormSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  channel_type: z.literal('Webhook'),
  settings: WebhookSettingsSchema,
});

const TelegramChannelFormSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  channel_type: z.literal('Telegram'),
  settings: TelegramSettingsSchema,
});

// Base schema using discriminated union for type-safe settings validation
export const ChannelFormSchema = z.discriminatedUnion('channel_type', [
  DiscordChannelFormSchema,
  EmailChannelFormSchema,
  GotifyChannelFormSchema,
  TelegramChannelFormSchema,
  WebhookChannelFormSchema,
]);

export type ChannelFormData = z.infer<typeof ChannelFormSchema>;
