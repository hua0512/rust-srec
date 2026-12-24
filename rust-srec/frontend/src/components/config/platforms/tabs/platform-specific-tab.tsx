import {
  useWatch,
  type FieldValues,
  type Path,
  type UseFormReturn,
} from 'react-hook-form';
import type { ReactElement } from 'react';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Textarea } from '@/components/ui/textarea';
import { SettingsCard } from '@/components/config/settings-card';
import { Trans } from '@lingui/react/macro';
import { Boxes, Code, List } from 'lucide-react';
import { useState, useEffect, useRef } from 'react';
import { Button } from '@/components/ui/button';
import {
  isEmptyPlatformOptions,
  rawPlatformOptionsSchema,
} from '@/api/schemas/platform-configs';
import { HuyaConfigFields } from './specific-configs/huya-config-fields';
import { DouyinConfigFields } from './specific-configs/douyin-config-fields';
import { BilibiliConfigFields } from './specific-configs/bilibili-config-fields';
import { DouyuConfigFields } from './specific-configs/douyu-config-fields';
import { TwitchConfigFields } from './specific-configs/twitch-config-fields';
import { TikTokConfigFields } from './specific-configs/tiktok-config-fields';
import { TwitcastingConfigFields } from './specific-configs/twitcasting-config-fields';
import { SoopConfigFields } from './specific-configs/soop-config-fields';
import { BigoConfigFields } from './specific-configs/bigo-config-fields';
import { WeiboConfigFields } from './specific-configs/weibo-config-fields';
import { RedBookConfigFields } from './specific-configs/redbook-config-fields';
import { configPath } from '@/components/config/shared/form-path';
import { formatPlatformName } from '@/lib/platform';
import { platformOptionsFormValue } from '../platform-options-value';

/**
 * A per-platform field group. Each one renders the options stored under
 * `fieldName`, so they are interchangeable from this tab's point of view.
 */
type PlatformConfigFields = <TFieldValues extends FieldValues>(props: {
  form: UseFormReturn<TFieldValues>;
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
  /** The platform row's ID, on the platform's own editor. */
  platformId?: string;
}) => ReactElement;

const SPECIFIC_CONFIG_COMPONENTS: Record<string, PlatformConfigFields> = {
  huya: HuyaConfigFields,
  douyin: DouyinConfigFields,
  bilibili: BilibiliConfigFields,
  douyu: DouyuConfigFields,
  twitch: TwitchConfigFields,
  tiktok: TikTokConfigFields,
  twitcasting: TwitcastingConfigFields,
  soop: SoopConfigFields,
  bigo: BigoConfigFields,
  weibo: WeiboConfigFields,
  redbook: RedBookConfigFields,
};

function toJsonText(value: unknown): string {
  if (value === null || value === undefined) return '';
  // Text that is not valid options yet; anything else is printed as JSON.
  if (typeof value === 'string') return value;
  // Form state seeds unset keys as `undefined`; show an unconfigured object as empty rather than `{}`.
  if (isEmptyPlatformOptions(value)) return '';
  return JSON.stringify(value, null, 2) ?? '';
}

/**
 * Identity of a form value for change detection.
 *
 * The form hands back a fresh deep copy on every update, so references say
 * nothing about whether the options actually changed.
 */
function identityOf(value: unknown): string {
  return value === undefined ? '' : (JSON.stringify(value) ?? '');
}

/** The options `text` holds, or why it holds none. */
function parseOptions(
  platformName: string | undefined,
  text: string,
): { options: Record<string, unknown> | null } | { error: string } {
  if (!text.trim()) return { options: null };
  let json: unknown;
  try {
    json = JSON.parse(text);
  } catch (error) {
    return { error: (error as Error).message };
  }
  const result = rawPlatformOptionsSchema(platformName).safeParse(json);
  if (result.success) return { options: result.data };
  return {
    error: result.error.issues
      .map(({ path, message }) =>
        path.length > 0 ? `${path.join('.')}: ${message}` : message,
      )
      .join('; '),
  };
}

/**
 * Raw JSON view of the platform options.
 *
 * The textarea owns its text. Re-deriving it from the parsed form value would
 * reprint what is being typed as indented JSON and send the caret to the end, so
 * the form value is only adopted when it differs from what this editor last
 * emitted — a config load or a form reset, never a keystroke.
 *
 * Text that is not valid options becomes the form value as it is, a string, which the form schemas
 * refuse. So the form cannot be saved without it, and it is still there when the editor is shown
 * again.
 */
function RawJsonEditor<TFieldValues extends FieldValues>({
  form,
  fieldName,
  platformName,
  value,
  onChange,
}: {
  form: UseFormReturn<TFieldValues>;
  fieldName: Path<TFieldValues>;
  platformName?: string;
  value: unknown;
  onChange: (value: unknown) => void;
}) {
  const [text, setText] = useState(() => toJsonText(value));
  const lastEmitted = useRef(identityOf(value));

  useEffect(() => {
    const identity = identityOf(value);
    if (identity === lastEmitted.current) return;
    lastEmitted.current = identity;
    setText(toJsonText(value));
  }, [value]);

  const handleChange = (e: React.ChangeEvent<HTMLTextAreaElement>) => {
    const newText = e.target.value;
    setText(newText);

    const parsed = parseOptions(platformName, newText);
    const next =
      'error' in parsed
        ? newText
        : platformOptionsFormValue(platformName, parsed.options);
    lastEmitted.current = identityOf(next);
    onChange(next);
    // Marks the tab at once, or clears the mark.
    void form.trigger(fieldName);
  };

  const invalid =
    typeof value === 'string' && parseOptions(platformName, value);
  const error = invalid && 'error' in invalid ? invalid.error : null;

  return (
    <div className="space-y-4">
      <div className="flex items-center gap-2 text-indigo-500">
        <Code className="w-4 h-4" />
        <span className="text-sm font-bold uppercase tracking-wider">
          <Trans>Raw JSON Editor</Trans>
        </span>
      </div>
      <FormItem>
        <div className="space-y-2">
          <FormControl>
            <Textarea
              value={text}
              onChange={handleChange}
              className="font-mono text-sm min-h-[500px] bg-background/50 focus:bg-background border-border/50 focus-visible:ring-indigo-500 rounded-2xl shadow-inner scrollbar-none"
              placeholder="{ ... }"
            />
          </FormControl>
          {error ? (
            <div className="p-3 rounded-lg bg-destructive/10 border border-destructive/20 text-xs font-semibold text-destructive animate-in shake duration-300">
              <Trans>Invalid JSON: {error}</Trans>
            </div>
          ) : (
            <FormMessage />
          )}
        </div>
        <FormDescription className="text-xs font-medium">
          <Trans>
            Expert mode: Edit the raw platform-specific configuration directly.
          </Trans>
        </FormDescription>
      </FormItem>
    </div>
  );
}

interface PlatformSpecificTabProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  basePath?: string;
  platformName?: string;
  /**
   * Field under `basePath` holding the options. Defaults to `platform_specific_config`, which is
   * what the platform and template rows use; a streamer stores the same shape under
   * `platform_extras`, which is the key its config resolver reads.
   */
  field?: string;
  inherited?: boolean;
  /** The platform row's ID, on the platform's own editor. */
  platformId?: string;
}

export function PlatformSpecificTab<TFieldValues extends FieldValues>({
  form,
  basePath,
  platformName,
  field: fieldKey = 'platform_specific_config',
  inherited = false,
  platformId,
}: PlatformSpecificTabProps<TFieldValues>) {
  const fieldName = configPath<TFieldValues>(basePath, fieldKey);

  // Text the raw editor could not read. A field of the form view would replace all of it.
  const hasInvalidJson =
    typeof useWatch({ control: form.control, name: fieldName }) === 'string';
  const [viewMode, setViewMode] = useState<'form' | 'json'>(
    hasInvalidJson ? 'json' : 'form',
  );

  // Automatically switch to JSON view if no specific platform fields are available
  const hasSpecificFields =
    platformName && !!SPECIFIC_CONFIG_COMPONENTS[platformName.toLowerCase()];

  useEffect(() => {
    if (!hasSpecificFields) {
      setViewMode('json');
    }
  }, [hasSpecificFields]);

  const displayName = platformName
    ? formatPlatformName(platformName.toLowerCase())
    : undefined;

  const renderPlatformFields = () => {
    if (!platformName) return null;

    const name = platformName.toLowerCase();
    const SpecificFields = SPECIFIC_CONFIG_COMPONENTS[name];

    if (!SpecificFields) return null;

    return (
      <SpecificFields
        form={form}
        fieldName={fieldName}
        inherited={inherited}
        platformId={platformId}
      />
    );
  };

  return (
    <SettingsCard
      title={
        displayName ? (
          <Trans>{displayName} Configuration</Trans>
        ) : (
          <Trans>Platform Specific Configuration</Trans>
        )
      }
      description={
        <Trans>Manage specialized extraction and identification options.</Trans>
      }
      icon={Boxes}
      iconColor="text-indigo-600 dark:text-indigo-400"
      iconBgColor="bg-indigo-500/10"
      action={
        hasSpecificFields && (
          <div className="flex items-center p-1 bg-background/50 backdrop-blur-sm rounded-lg border border-border/50 shrink-0 self-start sm:self-auto">
            <Button
              type="button"
              variant={viewMode === 'form' ? 'secondary' : 'ghost'}
              size="sm"
              className={`h-8 px-4 gap-2 rounded-md transition-all shadow-none ${
                viewMode === 'form'
                  ? 'bg-background hover:bg-background border-border/50'
                  : ''
              }`}
              disabled={hasInvalidJson}
              onClick={() => setViewMode('form')}
            >
              <List className="w-4 h-4" />
              <span className="text-xs font-bold uppercase tracking-wide">
                <Trans>Form</Trans>
              </span>
            </Button>
            <Button
              type="button"
              variant={viewMode === 'json' ? 'secondary' : 'ghost'}
              size="sm"
              className={`h-8 px-4 gap-2 rounded-md transition-all shadow-none ${
                viewMode === 'json'
                  ? 'bg-background hover:bg-background border-border/50'
                  : ''
              }`}
              onClick={() => setViewMode('json')}
            >
              <Code className="w-4 h-4" />
              <span className="text-xs font-bold uppercase tracking-wide">
                <Trans>JSON</Trans>
              </span>
            </Button>
          </div>
        )
      }
    >
      <div className="animate-in fade-in slide-in-from-bottom-2 duration-300">
        {viewMode === 'form' ? (
          renderPlatformFields() || (
            <div className="text-center py-16 text-muted-foreground border-2 border-dashed rounded-2xl bg-muted/20">
              <Trans>No specialized options available for this platform.</Trans>
            </div>
          )
        ) : (
          <FormField
            control={form.control}
            name={fieldName}
            render={({ field }) => (
              <RawJsonEditor
                form={form}
                fieldName={fieldName}
                platformName={platformName}
                value={field.value}
                onChange={field.onChange}
              />
            )}
          />
        )}
      </div>
    </SettingsCard>
  );
}
