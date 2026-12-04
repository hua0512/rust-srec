import { z } from 'zod';

export const MIN_CLOUD_BACKUP_PASSPHRASE_CHARS = 12;
export const MAX_CLOUD_BACKUP_PASSPHRASE_BYTES = 1024;
export const MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS = 128;

const textEncoder = new TextEncoder();

export function utf8ByteLength(value: string): number {
  return textEncoder.encode(value).length;
}

export function unicodeCharCount(value: string): number {
  return Array.from(value).length;
}

export function hasControlCharacters(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) return true;
  }
  return false;
}

export function isValidCloudBackupInstallLabel(value: string): boolean {
  const trimmed = value.trim();
  return (
    unicodeCharCount(trimmed) <= MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS &&
    !hasControlCharacters(trimmed)
  );
}

export const NewPassphraseSchema = z
  .string()
  .refine(
    (value) =>
      value.trim().length > 0 &&
      unicodeCharCount(value) >= MIN_CLOUD_BACKUP_PASSPHRASE_CHARS,
    {
      message: `Sync passphrase must be at least ${MIN_CLOUD_BACKUP_PASSPHRASE_CHARS} characters`,
    },
  )
  .refine(
    (value) => utf8ByteLength(value) <= MAX_CLOUD_BACKUP_PASSPHRASE_BYTES,
    {
      message: `Sync passphrase must be at most ${MAX_CLOUD_BACKUP_PASSPHRASE_BYTES} bytes`,
    },
  );

export const ExistingPassphraseSchema = z
  .string()
  .min(1, 'Sync passphrase is required')
  .refine(
    (value) => utf8ByteLength(value) <= MAX_CLOUD_BACKUP_PASSPHRASE_BYTES,
    {
      message: `Sync passphrase must be at most ${MAX_CLOUD_BACKUP_PASSPHRASE_BYTES} bytes`,
    },
  );

export const InstallLabelSchema = z
  .string()
  .trim()
  .refine(
    (value) => unicodeCharCount(value) <= MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS,
    {
      message: `Device label must be at most ${MAX_CLOUD_BACKUP_INSTALL_LABEL_CHARS} characters`,
    },
  )
  .refine((value) => !hasControlCharacters(value), {
    message: 'Device label cannot contain control characters',
  });

export const CloudBackupStatusSchema = z.object({
  configured: z.boolean(),
  auto_backup_enabled: z.boolean(),
  install_label: z.string(),
  last_backup_at: z.number().nullable().optional(),
  last_backup_id: z.string().nullable().optional(),
  last_backup_error: z.string().nullable().optional(),
  offline: z.boolean().default(false),
});
export type CloudBackupStatus = z.infer<typeof CloudBackupStatusSchema>;

export const UpdateCloudBackupSettingsRequestSchema = z
  .object({
    auto_backup_enabled: z.boolean().optional(),
    install_label: InstallLabelSchema.optional(),
  })
  .refine(
    (data) =>
      data.auto_backup_enabled !== undefined ||
      data.install_label !== undefined,
    { message: 'Provide auto_backup_enabled or install_label' },
  );
export type UpdateCloudBackupSettingsRequest = z.infer<
  typeof UpdateCloudBackupSettingsRequestSchema
>;

export const SetupCloudBackupRequestSchema = z.discriminatedUnion('mode', [
  z.object({
    mode: z.literal('create'),
    passphrase: NewPassphraseSchema,
    force_overwrite: z.boolean().optional(),
    auto_backup_enabled: z.boolean().optional(),
    install_label: InstallLabelSchema.optional(),
  }),
  z.object({
    mode: z.literal('unlock_passphrase'),
    passphrase: ExistingPassphraseSchema,
    auto_backup_enabled: z.boolean().optional(),
    install_label: InstallLabelSchema.optional(),
  }),
  z.object({
    mode: z.literal('unlock_recovery_key'),
    recovery_key: z.string().trim().min(1, 'Recovery key is required'),
    new_passphrase: NewPassphraseSchema.optional(),
    auto_backup_enabled: z.boolean().optional(),
    install_label: InstallLabelSchema.optional(),
  }),
]);
export type SetupCloudBackupRequest = z.infer<
  typeof SetupCloudBackupRequestSchema
>;

export const SetupCloudBackupResponseSchema = z.object({
  configured: z.boolean(),
  recovery_key: z.string().nullable().optional(),
  auto_backup_enabled: z.boolean(),
  install_label: z.string(),
});
export type SetupCloudBackupResponse = z.infer<
  typeof SetupCloudBackupResponseSchema
>;

export const RotateCloudBackupPassphraseRequestSchema = z.object({
  new_passphrase: NewPassphraseSchema,
});
export type RotateCloudBackupPassphraseRequest = z.infer<
  typeof RotateCloudBackupPassphraseRequestSchema
>;

export const RotateCloudBackupPassphraseResponseSchema = z.object({
  updated: z.boolean(),
});

export const CloudBackupItemSchema = z.object({
  id: z.string(),
  size_bytes: z.number(),
  app_version: z.string(),
  install_label: z.string(),
  created_at: z.number(),
});
export type CloudBackupItem = z.infer<typeof CloudBackupItemSchema>;

export const CloudBackupQuotaSchema = z.object({
  count: z.number(),
  max_versions: z.number(),
  total_bytes: z.number(),
  max_total_bytes: z.number(),
  max_backup_bytes: z.number(),
});
export type CloudBackupQuota = z.infer<typeof CloudBackupQuotaSchema>;

export const CloudBackupListResponseSchema = z.object({
  backups: z.array(CloudBackupItemSchema),
  quota: CloudBackupQuotaSchema,
  read_only: z.boolean().default(false),
  retention_until: z.number().nullable().optional(),
});
export type CloudBackupListResponse = z.infer<
  typeof CloudBackupListResponseSchema
>;

export const CreateCloudBackupRequestSchema = z.object({
  install_label: InstallLabelSchema.optional(),
});
export type CreateCloudBackupRequest = z.infer<
  typeof CreateCloudBackupRequestSchema
>;

export const UploadedCloudBackupSchema = z.object({
  id: z.string(),
  size_bytes: z.number(),
  app_version: z.string(),
  install_label: z.string(),
  created_at: z.number(),
  pruned_count: z.number().default(0),
});
export type UploadedCloudBackup = z.infer<typeof UploadedCloudBackupSchema>;

export const RestoreCloudBackupBodySchema = z.object({
  mode: z.enum(['merge', 'replace']),
  include_users: z.boolean(),
  preserve_output_folder: z.boolean(),
});
export type RestoreCloudBackupBody = z.infer<
  typeof RestoreCloudBackupBodySchema
>;

export const ImportStatsSchema = z.object({
  templates_created: z.number().default(0),
  templates_updated: z.number().default(0),
  templates_deleted: z.number().default(0),
  streamers_created: z.number().default(0),
  streamers_updated: z.number().default(0),
  streamers_deleted: z.number().default(0),
  engines_created: z.number().default(0),
  engines_updated: z.number().default(0),
  engines_deleted: z.number().default(0),
  platforms_updated: z.number().default(0),
  channels_created: z.number().default(0),
  channels_updated: z.number().default(0),
  channels_deleted: z.number().default(0),
  job_presets_created: z.number().optional(),
  job_presets_updated: z.number().optional(),
  job_presets_deleted: z.number().optional(),
  pipeline_presets_created: z.number().optional(),
  pipeline_presets_updated: z.number().optional(),
  pipeline_presets_deleted: z.number().optional(),
  pipeline_recipes_created: z.number().optional(),
  pipeline_recipes_updated: z.number().optional(),
  pipeline_recipes_deleted: z.number().optional(),
  users_created: z.number().optional(),
  users_updated: z.number().optional(),
  users_deleted: z.number().optional(),
});
export type ImportStats = z.infer<typeof ImportStatsSchema>;

export const ImportResultSchema = z.object({
  success: z.boolean(),
  message: z.string(),
  stats: ImportStatsSchema,
});
export type ImportResult = z.infer<typeof ImportResultSchema>;

export const DeleteCloudBackupResponseSchema = z.object({
  deleted: z.boolean(),
  id: z.string(),
});
export type DeleteCloudBackupResponse = z.infer<
  typeof DeleteCloudBackupResponseSchema
>;
