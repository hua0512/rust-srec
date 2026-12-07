import {
  DOUYIN_CONFIG_DISPLAY_DEFAULTS,
  PLATFORM_CONFIG_SCHEMAS,
} from '@/api/schemas/platform-configs';

type PlatformOptions = Record<string, unknown>;

const UNSET_BY_PLATFORM: Record<string, PlatformOptions> = Object.fromEntries(
  Object.entries(PLATFORM_CONFIG_SCHEMAS).map(([platform, schema]) => [
    platform,
    Object.fromEntries(
      Object.keys(schema.shape).map((key) => [key, undefined]),
    ),
  ]),
);

function isRecord(value: unknown): value is PlatformOptions {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/**
 * The form value a layer's platform-specific options start from: every key of the
 * platform's schema present as `undefined`, overlaid with any stored values.
 *
 * The platform option fields register a controller per schema key. Under a
 * `null` or partial object, react-hook-form writes those missing keys into the
 * form values on mount and after `reset()`, and since its dirty check compares
 * key counts, the form immediately flips back to dirty — including straight
 * after a save. Declaring every key up front keeps the form clean on mount and
 * after every save.
 *
 * Pass `includeDisplayDefaults: true` only on the base platform editor so
 * Douyin shows the extractor's own fallbacks rather than unset switches;
 * override layers (templates, streamers) leave unset options absent to inherit.
 */
export function platformOptionsFormValue(
  platformName: string | undefined,
  stored: PlatformOptions | null | undefined,
  options?: { includeDisplayDefaults?: boolean },
): PlatformOptions | null | undefined {
  const key = platformName?.toLowerCase();
  const seed =
    key && Object.hasOwn(UNSET_BY_PLATFORM, key)
      ? UNSET_BY_PLATFORM[key]
      : undefined;
  const existing = isRecord(stored) ? stored : undefined;
  if (!seed) {
    return existing ?? stored;
  }
  const displayDefaults =
    options?.includeDisplayDefaults && key === 'douyin'
      ? DOUYIN_CONFIG_DISPLAY_DEFAULTS
      : undefined;
  return { ...seed, ...displayDefaults, ...existing };
}

/**
 * Normalizes a template's `platform_overrides` map for form state so each
 * platform entry's nested `platform_specific_config` and `credential_selection`
 * keys exist before `PlatformOverrideCard` mounts its controllers.
 */
export function platformOverridesFormValue(
  overrides: Record<string, unknown> | null | undefined,
): Record<string, Record<string, unknown>> | null | undefined {
  if (!isRecord(overrides)) return overrides;
  return Object.fromEntries(
    Object.entries(overrides).map(([platformName, rawEntry]) => {
      const entry = isRecord(rawEntry) ? rawEntry : {};
      return [
        platformName,
        {
          ...entry,
          credential_selection: entry.credential_selection,
          platform_specific_config: platformOptionsFormValue(
            platformName,
            isRecord(entry.platform_specific_config)
              ? entry.platform_specific_config
              : undefined,
          ),
        },
      ];
    }),
  );
}
