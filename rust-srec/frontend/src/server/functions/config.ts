import { createServerFn } from '@/server/createServerFn';
import { parseInput, validateWith } from '../validate';
import { fetchBackend, LONG_BACKEND_TIMEOUT_MS } from '../api';
import { fetchAllPages } from '../all-pages';
import {
  backendPath,
  PathIdSchema,
  setPagination,
  withQuery,
} from '../backend-path';
import {
  paginated,
  GlobalConfigSchema,
  GlobalConfigWriteSchema,
  MonitoringCountOverrideSchema,
  MonitoringDelayOverrideSchema,
  PlatformConfigSchema,
  TemplateSchema,
  CreateTemplateRequestSchema,
} from '../../api/schemas';
import { z } from 'zod';
import { CredentialSelectionSchema } from '@/api/schemas/credential-profiles';
import {
  BigoNotificationStatusSchema,
  ExtractorSelectionSchema,
} from '@/api/schemas/platform-configs';

// --- Global Config ---
export const getGlobalConfig = createServerFn({ method: 'GET' }).handler(
  async () => {
    const json = await fetchBackend('/config/global');
    return GlobalConfigSchema.parse(json);
  },
);

// Helper to stringify complex objects for backend (which expects Option<String>)
const jsonToString = z.unknown().transform((val) => {
  if (typeof val === 'string') return val;
  if (typeof val === 'object' && val !== null) return JSON.stringify(val);
  return val;
});

// Extend the write schema to handle stringification
const GlobalConfigUpdateSchema = GlobalConfigWriteSchema.extend({
  danmu_statistics: jsonToString.optional(),
  pipeline: jsonToString.optional(),
  session_complete_pipeline: jsonToString.optional(),
  paired_segment_pipeline: jsonToString.optional(),
});

export const updateGlobalConfig = createServerFn({ method: 'POST' })
  .validator(validateWith(GlobalConfigUpdateSchema))
  .handler(async ({ data }) => {
    // The backend answers with the stored config, which can differ from the request: it skips
    // `null` fields and clamps some values.
    const json = await fetchBackend('/config/global', {
      method: 'PATCH',
      body: JSON.stringify(data),
    });
    return GlobalConfigSchema.parse(json);
  });

// --- Platforms ---
export const listPlatformConfigs = createServerFn({ method: 'GET' }).handler(
  async () => {
    const json = await fetchBackend('/config/platforms');
    return z.array(PlatformConfigSchema).parse(json);
  },
);

export const getPlatformConfig = createServerFn({ method: 'GET' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    const json = await fetchBackend(backendPath`/config/platforms/${id}`);
    return PlatformConfigSchema.parse(json);
  });

/** The Bigo live-notification listener and how each Bigo streamer is monitored. */
export const getBigoNotificationStatus = createServerFn({
  method: 'GET',
}).handler(async () =>
  BigoNotificationStatusSchema.parse(
    await fetchBackend('/config/platforms/bigo/notifications'),
  ),
);

/**
 * Makes the Bigo live-notification listener try to connect now if it is waiting between attempts.
 */
export const reconnectBigoNotifications = createServerFn({
  method: 'POST',
}).handler(async () => {
  await fetchBackend('/config/platforms/bigo/notifications/reconnect', {
    method: 'POST',
  });
});

// Helper to convert empty strings to null
const emptyStringToNull = z
  .string()
  .nullish()
  .transform((val) => (val === '' ? null : val));

// Write-side shape shared by platform configs and templates, which carry the
// same override fields.
const OVERRIDE_WRITE_FIELDS = {
  // Transform empty strings to null for text fields
  output_folder: emptyStringToNull,
  output_filename_template: emptyStringToNull,
  download_engine: emptyStringToNull,
  output_file_format: emptyStringToNull,

  stream_selection_config: jsonToString.optional(),
  download_retry_policy: jsonToString.optional(),
  danmu_statistics: jsonToString.optional(),
  pipeline: jsonToString.optional(),
  session_complete_pipeline: jsonToString.optional(),
  paired_segment_pipeline: jsonToString.optional(),
};

const PlatformConfigWriteSchema = PlatformConfigSchema.partial().extend({
  ...OVERRIDE_WRITE_FIELDS,
  extractor: ExtractorSelectionSchema.nullable().optional(),
  credential_selection: CredentialSelectionSchema.optional().transform(
    (value) => (value === undefined ? undefined : JSON.stringify(value)),
  ),
  platform_specific_config: jsonToString.optional(),
  streamer_check_delay_ms: MonitoringDelayOverrideSchema,
  offline_check_count: MonitoringCountOverrideSchema,
  offline_check_delay_ms: MonitoringDelayOverrideSchema,
});

export const updatePlatformConfig = createServerFn({ method: 'POST' })
  .validator(
    (d: { id: string; data: z.input<typeof PlatformConfigWriteSchema> }) => ({
      id: parseInput(PathIdSchema, d.id),
      data: parseInput(PlatformConfigWriteSchema, d.data),
    }),
  )
  .handler(async ({ data: { id, data } }) => {
    const json = await fetchBackend(backendPath`/config/platforms/${id}`, {
      method: 'PUT',
      body: JSON.stringify(data),
    });
    return PlatformConfigSchema.parse(json);
  });

// --- Templates ---
export const listTemplates = createServerFn({ method: 'GET' }).handler(() =>
  fetchAllPages(async (page) => {
    const params = new URLSearchParams();
    setPagination(params, page);
    const json = await fetchBackend(withQuery('/templates', params));
    return paginated(TemplateSchema).parse(json);
  }),
);

export const getTemplate = createServerFn({ method: 'GET' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    const json = await fetchBackend(backendPath`/templates/${id}`);
    return TemplateSchema.parse(json);
  });

const TemplateWriteSchema = CreateTemplateRequestSchema.extend(
  OVERRIDE_WRITE_FIELDS,
);

export const createTemplate = createServerFn({ method: 'POST' })
  .validator(validateWith(TemplateWriteSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/templates', {
      method: 'POST',
      body: JSON.stringify(data),
    });
    return TemplateSchema.parse(json);
  });

export const updateTemplate = createServerFn({ method: 'POST' })
  .validator(
    (d: { id: string; data: z.input<typeof TemplateWriteSchema> }) => ({
      id: parseInput(PathIdSchema, d.id),
      data: parseInput(TemplateWriteSchema, d.data),
    }),
  )
  .handler(async ({ data: { id, data } }) => {
    const json = await fetchBackend(backendPath`/templates/${id}`, {
      method: 'PUT',
      body: JSON.stringify(data),
    });
    return TemplateSchema.parse(json);
  });

export const deleteTemplate = createServerFn({ method: 'POST' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    await fetchBackend(backendPath`/templates/${id}`, { method: 'DELETE' });
  });

export const cloneTemplate = createServerFn({ method: 'POST' })
  .validator((d: { id: string; new_name: string }) => ({
    id: parseInput(PathIdSchema, d.id),
    new_name: parseInput(z.string().min(1), d.new_name),
  }))
  .handler(async ({ data }) => {
    const { id, new_name } = data;
    const json = await fetchBackend(backendPath`/templates/${id}/clone`, {
      method: 'POST',
      body: JSON.stringify({ new_name }),
    });
    return TemplateSchema.parse(json);
  });

// --- Backup & Restore ---
export const exportConfig = createServerFn({ method: 'GET' }).handler(
  async () => {
    // Returns the raw JSON config object
    return await fetchBackend('/config/backup/export', {
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
    });
  },
);

const ImportConfigSchema = z.object({
  config: z.unknown(),
  mode: z.enum(['merge', 'replace']),
  include_users: z.boolean().optional(),
  preserve_output_folder: z.boolean().optional(),
});

export const importConfig = createServerFn({ method: 'POST' })
  .validator(validateWith(ImportConfigSchema))
  .handler(async ({ data }) => {
    return await fetchBackend('/config/backup/import', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
  });
