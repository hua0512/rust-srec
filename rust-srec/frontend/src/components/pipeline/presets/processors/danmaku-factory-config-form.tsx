import { useMemo, type ReactNode } from 'react';
import {
  get,
  useFormContext,
  useWatch,
  type Control,
  type FieldPath,
  type FieldValues,
} from 'react-hook-form';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import {
  AlertTriangle,
  Filter,
  LayoutGrid,
  MessageSquare,
  Settings,
  Sparkles,
  Terminal,
  Type,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { cardSurfaceVariants } from '@/components/ui/card';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  CONFIG_DESCRIPTION,
  CONFIG_SELECT_CONTENT,
} from '@/components/config/shared/config-field';
import { cn } from '@/lib/utils';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import {
  ProcessorFormRoot,
  ProcessorOptionsToolbar,
  stripPathPrefix,
  useProcessorFormContext,
} from './processor-form-context';
import {
  PROCESSOR_SELECT_TRIGGER,
  ProcessorBentoGrid,
  ProcessorDisclosure,
  ProcessorFieldLabel,
  ProcessorFilterField,
  ProcessorFlagField,
  ProcessorListField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorSubsectionHeader,
  ProcessorTextField,
  type DisclosureSummaryChip,
} from './processor-form-layout';
import { DanmakuFactoryConfigSchema } from '../processor-schemas';
import { DanmakuLivePreview } from './danmaku-live-preview';

type DanmakuFactoryConfig = z.infer<typeof DanmakuFactoryConfigSchema>;

const INPUT_TOKEN = '{input}';
const OUTPUT_TOKEN = '{output}';
const UNSET_SELECT_VALUE = '__default__';

type StyleFieldKey =
  | 'display_area'
  | 'scroll_area'
  | 'scroll_time'
  | 'scroll_speed'
  | 'fix_time'
  | 'density'
  | 'line_spacing'
  | 'top_margin'
  | 'bottom_margin'
  | 'width_mode'
  | 'font_name'
  | 'font_size'
  | 'font_size_strict'
  | 'font_size_norm'
  | 'bold'
  | 'opacity'
  | 'outline'
  | 'outline_blur'
  | 'outline_opacity'
  | 'shadow'
  | 'block_modes'
  | 'save_blocked'
  | 'show_usernames'
  | 'show_msgbox'
  | 'msgbox_font_size'
  | 'msgbox_duration'
  | 'gift_min_price'
  | 'stat_modes';

const STYLE_FIELDS: ReadonlyArray<StyleFieldKey> = [
  'display_area',
  'scroll_area',
  'scroll_time',
  'scroll_speed',
  'fix_time',
  'density',
  'line_spacing',
  'top_margin',
  'bottom_margin',
  'width_mode',
  'font_name',
  'font_size',
  'font_size_strict',
  'font_size_norm',
  'bold',
  'opacity',
  'outline',
  'outline_blur',
  'outline_opacity',
  'shadow',
  'block_modes',
  'save_blocked',
  'show_usernames',
  'show_msgbox',
  'msgbox_font_size',
  'msgbox_duration',
  'gift_min_price',
  'stat_modes',
];

const TYPOGRAPHY_FIELDS: ReadonlyArray<keyof DanmakuFactoryConfig> = [
  'font_name',
  'font_size',
  'bold',
  'opacity',
  'outline',
  'shadow',
  'outline_blur',
  'outline_opacity',
];

const LAYOUT_FIELDS: ReadonlyArray<keyof DanmakuFactoryConfig> = [
  'resolution_mode',
  'width',
  'height',
  'display_area',
  'scroll_area',
  'scroll_time',
  'scroll_speed',
  'fix_time',
  'density',
  'line_spacing',
  'width_mode',
];

const FILTER_FIELDS: ReadonlyArray<keyof DanmakuFactoryConfig> = [
  'block_modes',
  'show_usernames',
  'font_size_strict',
  'save_blocked',
  'show_msgbox',
  'msgbox_font_size',
  'gift_min_price',
  'stat_modes',
];

const PIPELINE_FIELDS: ReadonlyArray<keyof DanmakuFactoryConfig> = [
  'overwrite',
  'verify_output_exists',
  'prefer_manifest',
  'passthrough_inputs',
  'delete_source_xml_on_success',
];

const EXECUTION_FIELDS: ReadonlyArray<keyof DanmakuFactoryConfig> = [
  'binary_path',
  'args',
  'extra_args',
];

interface DanmakuVisualPreset {
  id: string;
  title: ReactNode;
  description: ReactNode;
  values: Record<StyleFieldKey, DanmakuFactoryConfig[StyleFieldKey]>;
}

const EMPTY_STYLE_VALUES: Record<
  StyleFieldKey,
  DanmakuFactoryConfig[StyleFieldKey]
> = {
  display_area: undefined,
  scroll_area: undefined,
  scroll_time: undefined,
  scroll_speed: undefined,
  fix_time: undefined,
  density: undefined,
  line_spacing: undefined,
  top_margin: undefined,
  bottom_margin: undefined,
  width_mode: undefined,
  font_name: undefined,
  font_size: undefined,
  font_size_strict: undefined,
  font_size_norm: undefined,
  bold: undefined,
  opacity: undefined,
  outline: undefined,
  outline_blur: undefined,
  outline_opacity: undefined,
  shadow: undefined,
  block_modes: [],
  save_blocked: undefined,
  show_usernames: undefined,
  show_msgbox: undefined,
  msgbox_font_size: undefined,
  msgbox_duration: undefined,
  gift_min_price: undefined,
  stat_modes: [],
};

const VISUAL_PRESETS: readonly DanmakuVisualPreset[] = [
  {
    id: 'soft_default',
    title: <Trans>Soft Default</Trans>,
    description: (
      <Trans>
        Engine defaults: 38px light shadow, 70% opacity, full screen, paid cards
        enabled.
      </Trans>
    ),
    values: { ...EMPTY_STYLE_VALUES },
  },
  {
    id: 'bilibili_web',
    title: <Trans>Bilibili Web Style</Trans>,
    description: (
      <Trans>
        Bold SimHei with 1px dark outline, 80% opacity, 75% upper screen, no
        overlap, repeat dedup.
      </Trans>
    ),
    values: {
      ...EMPTY_STYLE_VALUES,
      font_name: 'SimHei',
      font_size: 38,
      bold: true,
      opacity: 204,
      outline: 1,
      shadow: 0,
      display_area: 0.75,
      density: -1,
      block_modes: ['REPEAT'],
    },
  },
  {
    id: 'half_screen_clean',
    title: <Trans>Half-Screen Subtitle Safe</Trans>,
    description: (
      <Trans>
        Top 50% only to keep bottom subtitles clear, blocks bottom & duplicate
        chat, hides paid box.
      </Trans>
    ),
    values: {
      ...EMPTY_STYLE_VALUES,
      font_size: 36,
      bold: true,
      opacity: 190,
      outline: 1.2,
      shadow: 0.5,
      display_area: 0.5,
      density: -1,
      block_modes: ['REPEAT', 'BOTTOM'],
      show_msgbox: false,
    },
  },
  {
    id: 'live_archive',
    title: <Trans>Live Stream Full Archive</Trans>,
    description: (
      <Trans>
        36px outlined chat across full canvas, non-overlapping lanes, SuperChat
        & Guard cards kept.
      </Trans>
    ),
    values: {
      ...EMPTY_STYLE_VALUES,
      font_size: 36,
      bold: false,
      opacity: 180,
      outline: 0.8,
      shadow: 0.8,
      display_area: 1,
      density: -1,
      show_msgbox: true,
      save_blocked: true,
    },
  },
];

const BLOCK_MODE_OPTIONS: ReadonlyArray<{ flag: string; label: ReactNode }> = [
  {
    flag: 'REPEAT',
    label: <Trans context="danmaku block mode">Duplicate text</Trans>,
  },
  {
    flag: 'COLOR',
    label: <Trans context="danmaku block mode">Colored</Trans>,
  },
  {
    flag: 'TOP',
    label: <Trans context="danmaku block mode">Top</Trans>,
  },
  {
    flag: 'BOTTOM',
    label: <Trans context="danmaku block mode">Bottom</Trans>,
  },
  {
    flag: 'R2L',
    label: <Trans context="danmaku block mode">Right-to-left</Trans>,
  },
  {
    flag: 'L2R',
    label: <Trans context="danmaku block mode">Left-to-right</Trans>,
  },
  {
    flag: 'SPECIAL',
    label: <Trans context="danmaku block mode">Mode-7 special</Trans>,
  },
];

const STAT_MODE_OPTIONS: ReadonlyArray<{ flag: string; label: ReactNode }> = [
  {
    flag: 'TABLE',
    label: <Trans context="danmaku stat mode">Summary table</Trans>,
  },
  {
    flag: 'HISTOGRAM',
    label: <Trans context="danmaku stat mode">Density histogram</Trans>,
  },
];

function OptionalBooleanField({
  control,
  name,
  label,
  defaultLabel,
  description,
}: {
  control: Control<FieldValues>;
  name: FieldPath<FieldValues>;
  label: ReactNode;
  defaultLabel: ReactNode;
  description?: ReactNode;
}) {
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);
  const watchedValue = useWatch({ control, name }) as
    | boolean
    | null
    | undefined;

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => {
          const current =
            watchedValue === true
              ? 'true'
              : watchedValue === false
                ? 'false'
                : UNSET_SELECT_VALUE;
          return (
            <FormItem className="gap-1.5">
              <ProcessorFieldLabel label={label} fieldKey={fieldKey} />
              <Select
                value={current}
                onValueChange={(val) => {
                  if (val === 'true') field.onChange(true);
                  else if (val === 'false') field.onChange(false);
                  else field.onChange(undefined);
                }}
              >
                <FormControl>
                  <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                    <SelectValue />
                  </SelectTrigger>
                </FormControl>
                <SelectContent className={CONFIG_SELECT_CONTENT}>
                  <SelectItem value={UNSET_SELECT_VALUE}>
                    {defaultLabel}
                  </SelectItem>
                  <SelectItem value="true">
                    <Trans context="boolean select">Enabled</Trans>
                  </SelectItem>
                  <SelectItem value="false">
                    <Trans context="boolean select">Disabled</Trans>
                  </SelectItem>
                </SelectContent>
              </Select>
              {description && (
                <FormDescription className={CONFIG_DESCRIPTION}>
                  {description}
                </FormDescription>
              )}
              <FormMessage />
            </FormItem>
          );
        }}
      />
    </ProcessorFilterField>
  );
}

function ToggleChipGroupField({
  control,
  name,
  label,
  description,
  options,
}: {
  control: Control<FieldValues>;
  name: FieldPath<FieldValues>;
  label: ReactNode;
  description?: ReactNode;
  options: ReadonlyArray<{ flag: string; label: ReactNode }>;
}) {
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => {
          const selected: string[] = Array.isArray(field.value)
            ? field.value
            : [];
          const toggle = (flag: string) => {
            const exists = selected.includes(flag);
            const next = exists
              ? selected.filter((item) => item !== flag)
              : [...selected, flag];
            field.onChange(next);
          };
          return (
            <FormItem className="gap-1.5">
              <ProcessorFieldLabel label={label} fieldKey={fieldKey} plain />
              <div className="flex flex-wrap gap-1.5 pt-0.5">
                {options.map((opt) => {
                  const active = selected.includes(opt.flag);
                  return (
                    <button
                      key={opt.flag}
                      type="button"
                      aria-pressed={active}
                      onClick={() => toggle(opt.flag)}
                      className={cn(
                        'rounded-lg border px-2.5 py-1 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                        active
                          ? 'border-primary/60 bg-primary/12 text-primary shadow-2xs'
                          : 'border-border/60 bg-background/80 text-muted-foreground hover:border-border hover:text-foreground',
                      )}
                    >
                      {opt.label}
                    </button>
                  );
                })}
              </div>
              {description && (
                <FormDescription className={CONFIG_DESCRIPTION}>
                  {description}
                </FormDescription>
              )}
              <FormMessage />
            </FormItem>
          );
        }}
      />
    </ProcessorFilterField>
  );
}

function sameArray(a: unknown, b: readonly string[]): boolean {
  const arr = Array.isArray(a) ? a : [];
  if (arr.length !== b.length) return false;
  return b.every((item) => arr.includes(item));
}

function matchesPreset(
  current: Record<string, unknown>,
  preset: DanmakuVisualPreset,
): boolean {
  for (const key of STYLE_FIELDS) {
    const target = preset.values[key];
    const actual = current[key] ?? undefined;
    if (Array.isArray(target)) {
      if (!sameArray(actual, target)) return false;
    } else if (actual !== target) {
      return false;
    }
  }
  return true;
}

export function DanmakuFactoryConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const { setValue } = useFormContext();
  const fieldPath = useProcessorFieldPath<DanmakuFactoryConfig>(pathPrefix);

  const allValues = useWatch({ control });
  const watchedConfig = (
    pathPrefix ? get(allValues, pathPrefix) : allValues
  ) as Record<string, unknown> | undefined;

  const applyPreset = (preset: DanmakuVisualPreset) => {
    for (const key of STYLE_FIELDS) {
      setValue(fieldPath(key), preset.values[key], {
        shouldDirty: true,
        shouldTouch: true,
        shouldValidate: true,
      });
    }
  };

  const setStyleField = <K extends StyleFieldKey>(
    key: K,
    value: DanmakuFactoryConfig[K],
  ) => {
    setValue(fieldPath(key), value, {
      shouldDirty: true,
      shouldTouch: true,
      shouldValidate: true,
    });
  };

  const filterSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    const blocks = Array.isArray(watchedConfig?.block_modes)
      ? (watchedConfig.block_modes as string[])
      : [];
    if (blocks.length > 0) {
      chips.push({
        label: i18n._(msg`${blocks.length} blocked`),
        modified: true,
      });
    }
    if (watchedConfig?.show_msgbox === false) {
      chips.push({ label: i18n._(msg`Paid box hidden`), modified: true });
    }
    const stats = Array.isArray(watchedConfig?.stat_modes)
      ? (watchedConfig.stat_modes as string[])
      : [];
    if (stats.length > 0) {
      chips.push({ label: i18n._(msg`Stats overlay`), modified: true });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`Defaults`) });
    }
    return chips;
  }, [i18n, watchedConfig]);

  const pipelineSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (watchedConfig?.delete_source_xml_on_success) {
      chips.push({ label: i18n._(msg`Deletes source XML`), modified: true });
    }
    if (watchedConfig?.passthrough_inputs === false) {
      chips.push({ label: i18n._(msg`Subtitles only`), modified: true });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`Keeps source XML`) });
    }
    return chips;
  }, [i18n, watchedConfig]);

  const externalBinaryPath =
    typeof watchedConfig?.binary_path === 'string'
      ? watchedConfig.binary_path.trim()
      : '';

  const configuredResolutionMode =
    typeof watchedConfig?.resolution_mode === 'string'
      ? (watchedConfig.resolution_mode as DanmakuFactoryConfig['resolution_mode'])
      : undefined;
  const hasExplicitDimensions =
    watchedConfig?.width != null || watchedConfig?.height != null;
  const effectiveResolutionMode =
    configuredResolutionMode ??
    (hasExplicitDimensions ? 'fixed' : 'match_aspect');
  const isImplicitFixed =
    configuredResolutionMode === undefined && hasExplicitDimensions;

  const executionSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (externalBinaryPath) {
      chips.push({ label: externalBinaryPath, modified: true });
      chips.push({ label: i18n._(msg`Deprecated`), modified: true });
    } else {
      chips.push({ label: i18n._(msg`Built-in native engine`) });
    }
    const count = Array.isArray(watchedConfig?.extra_args)
      ? watchedConfig.extra_args.length
      : 0;
    if (count > 0) {
      chips.push({
        label: i18n._(msg`${count} extra args`),
        modified: true,
      });
    }
    return chips;
  }, [externalBinaryPath, i18n, watchedConfig]);

  return (
    <ProcessorFormRoot
      schema={DanmakuFactoryConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <DanmakuLivePreview config={watchedConfig} />

      <div className={cn(cardSurfaceVariants(), 'p-3.5 space-y-2.5')}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Sparkles className="size-4 text-amber-500" />
            <h3 className="text-sm font-semibold">
              <Trans>Style Presets</Trans>
            </h3>
          </div>
          <p className="text-xs text-muted-foreground">
            <Trans>
              Apply a starting style with one click, then fine-tune any field
              below.
            </Trans>
          </p>
        </div>
        <div className="grid grid-cols-1 sm:grid-cols-2 @4xl:grid-cols-4 gap-2.5">
          {VISUAL_PRESETS.map((preset) => {
            const active = watchedConfig
              ? matchesPreset(watchedConfig, preset)
              : preset.id === 'soft_default';
            return (
              <button
                key={preset.id}
                type="button"
                aria-pressed={active}
                onClick={() => applyPreset(preset)}
                className={cn(
                  'flex min-w-0 flex-col items-start gap-1 rounded-lg border p-2.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                  active
                    ? 'border-primary bg-primary/10 shadow-2xs'
                    : 'border-border/50 bg-background/60 hover:border-border hover:bg-muted/30',
                )}
              >
                <span className="text-xs font-semibold text-foreground">
                  {preset.title}
                </span>
                <span className="text-[11px] leading-snug text-muted-foreground">
                  {preset.description}
                </span>
              </button>
            );
          })}
        </div>
      </div>

      <ProcessorOptionsToolbar />

      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Type}
          iconClassName="text-violet-500"
          title={<Trans>Typography & Appearance</Trans>}
          fields={TYPOGRAPHY_FIELDS}
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <ProcessorTextField
              control={control}
              name={fieldPath('font_name')}
              label={<Trans>Font Family</Trans>}
              placeholder="Microsoft YaHei"
              containerClassName="sm:col-span-2"
              description={
                <Trans>
                  Subtitle font name (on Linux/Docker without YaHei, libass
                  falls back to WenQuanYi Micro Hei or Noto Sans CJK).
                </Trans>
              }
              footer={
                <div className="flex flex-wrap gap-1.5">
                  {[
                    { label: 'Microsoft YaHei', value: 'Microsoft YaHei' },
                    { label: 'SimHei', value: 'SimHei' },
                    {
                      label: 'WenQuanYi Micro Hei',
                      value: 'WenQuanYi Micro Hei',
                    },
                    { label: 'Noto Sans CJK SC', value: 'Noto Sans CJK SC' },
                    { label: 'KaiTi', value: 'KaiTi' },
                  ].map((font) => {
                    const active =
                      (watchedConfig?.font_name ?? 'Microsoft YaHei') ===
                      font.value;
                    return (
                      <button
                        key={font.value}
                        type="button"
                        onClick={() =>
                          setStyleField(
                            'font_name',
                            font.value === 'Microsoft YaHei'
                              ? undefined
                              : font.value,
                          )
                        }
                        className={cn(
                          'rounded-md border px-2 py-0.5 text-[11px] transition-colors',
                          active
                            ? 'border-primary/60 bg-primary/15 text-primary font-medium'
                            : 'border-border/50 bg-background/60 text-muted-foreground hover:border-border hover:text-foreground',
                        )}
                      >
                        {font.label}
                      </button>
                    );
                  })}
                </div>
              }
            />

            <ProcessorNumberField
              control={control}
              name={fieldPath('font_size')}
              label={<Trans>Font Size (px)</Trans>}
              placeholder="38"
              min={1}
              max={4096}
              description={
                <Trans>Baseline font height at 1080p (default: 38).</Trans>
              }
            />
            <OptionalBooleanField
              control={control}
              name={fieldPath('bold')}
              label={<Trans>Bold Text</Trans>}
              defaultLabel={<Trans>Default (Off)</Trans>}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('opacity')}
              label={<Trans>Text Opacity (1–255)</Trans>}
              placeholder="180"
              min={1}
              max={255}
              description={
                <Trans>180 ≈ 70% default, 204 = 80%, 255 = opaque.</Trans>
              }
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('outline')}
              label={<Trans>Outline Width (0–4)</Trans>}
              placeholder="0"
              min={0}
              max={4}
              step={0.1}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('shadow')}
              label={<Trans>Drop Shadow (0–4)</Trans>}
              placeholder="1"
              min={0}
              max={4}
              step={0.1}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('outline_blur')}
              label={<Trans>Outline Blur</Trans>}
              placeholder="0"
              min={0}
              max={100}
              step={0.1}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('outline_opacity')}
              label={<Trans>Outline Opacity (0–255)</Trans>}
              placeholder="255"
              min={0}
              max={255}
            />
          </div>
        </ProcessorSection>

        <ProcessorSection
          icon={LayoutGrid}
          iconClassName="text-emerald-500"
          title={<Trans>Canvas & Screen Layout</Trans>}
          fields={LAYOUT_FIELDS}
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <ProcessorFilterField
              fieldKeys={['resolution_mode']}
              className="sm:col-span-2"
            >
              <FormField
                control={control}
                name={fieldPath('resolution_mode')}
                render={({ field }) => (
                  <FormItem className="gap-1.5">
                    <ProcessorFieldLabel
                      label={<Trans>Canvas Resolution</Trans>}
                      fieldKey="resolution_mode"
                    />
                    <Select
                      value={configuredResolutionMode ?? UNSET_SELECT_VALUE}
                      onValueChange={(val) =>
                        field.onChange(
                          val === UNSET_SELECT_VALUE ? undefined : val,
                        )
                      }
                    >
                      <FormControl>
                        <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                          <SelectValue />
                        </SelectTrigger>
                      </FormControl>
                      <SelectContent className={CONFIG_SELECT_CONTENT}>
                        <SelectItem value={UNSET_SELECT_VALUE}>
                          {hasExplicitDimensions ? (
                            <Trans>
                              Fixed resolution (from custom width/height)
                            </Trans>
                          ) : (
                            <Trans>
                              Auto — match video aspect ratio (default)
                            </Trans>
                          )}
                        </SelectItem>
                        <SelectItem value="match_aspect">
                          <Trans>
                            Match video aspect ratio (1080p baseline)
                          </Trans>
                        </SelectItem>
                        <SelectItem value="match_video">
                          <Trans>Match video pixel resolution</Trans>
                        </SelectItem>
                        <SelectItem value="fixed">
                          <Trans>Fixed resolution</Trans>
                        </SelectItem>
                      </SelectContent>
                    </Select>
                    <FormDescription className={CONFIG_DESCRIPTION}>
                      {isImplicitFixed ? (
                        <Trans>
                          Using fixed dimensions because Canvas Width or Height
                          is set. Choose a match mode explicitly to probe the
                          segment video and use those dimensions as the
                          fallback.
                        </Trans>
                      ) : effectiveResolutionMode === 'match_aspect' ? (
                        <Trans>
                          Detects each segment video's orientation and aspect
                          ratio while aligning the short edge to the fallback
                          baseline (1080px by default), keeping font size and
                          borders consistent across landscape, portrait, 720p
                          and 4K.
                        </Trans>
                      ) : effectiveResolutionMode === 'match_video' ? (
                        <Trans>
                          Detects each segment video's display pixel dimensions
                          (including rotation) and applies them directly. Falls
                          back to Canvas Width and Height if no video is
                          available.
                        </Trans>
                      ) : (
                        <Trans>
                          Always uses the configured Canvas Width and Height
                          (1920×1080 by default) without probing the video.
                        </Trans>
                      )}
                    </FormDescription>
                    <FormMessage />
                  </FormItem>
                )}
              />
            </ProcessorFilterField>
            <ProcessorNumberField
              control={control}
              name={fieldPath('width')}
              label={<Trans>Canvas Width</Trans>}
              placeholder="1920"
              min={1}
              max={16384}
              description={
                configuredResolutionMode === 'match_aspect' ||
                configuredResolutionMode === 'match_video' ? (
                  <Trans>Fallback width when no paired video is probed.</Trans>
                ) : configuredResolutionMode === undefined ? (
                  <Trans>
                    Leave empty to auto-detect; entering a value uses fixed
                    resolution unless a match mode is chosen above.
                  </Trans>
                ) : undefined
              }
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('height')}
              label={<Trans>Canvas Height</Trans>}
              placeholder="1080"
              min={1}
              max={16384}
              description={
                configuredResolutionMode === 'match_aspect' ||
                configuredResolutionMode === 'match_video' ? (
                  <Trans>
                    Fallback height (shorter side sets the baseline in aspect
                    mode).
                  </Trans>
                ) : configuredResolutionMode === undefined ? (
                  <Trans>
                    Leave empty to auto-detect; entering a value uses fixed
                    resolution unless a match mode is chosen above.
                  </Trans>
                ) : undefined
              }
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('display_area')}
              label={<Trans>Display Area (0–1)</Trans>}
              placeholder="1.0"
              min={0.05}
              max={1}
              step={0.05}
              description={
                <Trans>
                  Fraction of screen height used (e.g. 0.75 keeps bottom 25%
                  clear).
                </Trans>
              }
              footer={
                <div className="flex flex-wrap gap-1.5">
                  {[
                    {
                      label: msg({ message: '1/4', context: 'danmu area' }),
                      value: 0.25,
                    },
                    {
                      label: msg({ message: 'Half', context: 'danmu area' }),
                      value: 0.5,
                    },
                    {
                      label: msg({ message: '3/4', context: 'danmu area' }),
                      value: 0.75,
                    },
                    {
                      label: msg({ message: 'Full', context: 'danmu area' }),
                      value: 1.0,
                    },
                  ].map((opt) => {
                    const current = Number(watchedConfig?.display_area ?? 1.0);
                    const active = Math.abs(current - opt.value) < 0.01;
                    return (
                      <button
                        key={opt.value}
                        type="button"
                        onClick={() =>
                          setStyleField(
                            'display_area',
                            opt.value === 1.0 ? undefined : opt.value,
                          )
                        }
                        className={cn(
                          'rounded-md border px-2 py-0.5 text-[11px] transition-colors',
                          active
                            ? 'border-primary/60 bg-primary/15 text-primary font-medium'
                            : 'border-border/50 bg-background/60 text-muted-foreground hover:border-border hover:text-foreground',
                        )}
                      >
                        {i18n._(opt.label)}
                      </button>
                    );
                  })}
                </div>
              }
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('scroll_area')}
              label={<Trans>Scrolling Area (0–1)</Trans>}
              placeholder="1.0"
              min={0.05}
              max={1}
              step={0.05}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('scroll_time')}
              label={<Trans>Scroll Duration (s)</Trans>}
              placeholder="12"
              min={0.1}
              max={3600}
              step={0.5}
            />
            <ProcessorFilterField fieldKeys={['scroll_speed']}>
              <FormField
                control={control}
                name={fieldPath('scroll_speed')}
                render={({ field }) => (
                  <FormItem className="gap-1.5">
                    <ProcessorFieldLabel
                      label={<Trans>Scroll Speed Curve</Trans>}
                      fieldKey="scroll_speed"
                    />
                    <Select
                      value={
                        (watchedConfig?.scroll_speed as string | undefined) ??
                        UNSET_SELECT_VALUE
                      }
                      onValueChange={(val) =>
                        field.onChange(
                          val === UNSET_SELECT_VALUE ? undefined : val,
                        )
                      }
                    >
                      <FormControl>
                        <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                          <SelectValue />
                        </SelectTrigger>
                      </FormControl>
                      <SelectContent className={CONFIG_SELECT_CONTENT}>
                        <SelectItem value={UNSET_SELECT_VALUE}>
                          <Trans>Bilibili smooth curve (default)</Trans>
                        </SelectItem>
                        <SelectItem value="bilibili_smooth">
                          <Trans>Bilibili smooth curve</Trans>
                        </SelectItem>
                        <SelectItem value="constant_duration">
                          <Trans>Constant duration (legacy)</Trans>
                        </SelectItem>
                      </SelectContent>
                    </Select>
                    <FormDescription className={CONFIG_DESCRIPTION}>
                      <Trans>
                        Dampens speed on long sentences so viewers have time to
                        read them.
                      </Trans>
                    </FormDescription>
                    <FormMessage />
                  </FormItem>
                )}
              />
            </ProcessorFilterField>
            <ProcessorNumberField
              control={control}
              name={fieldPath('fix_time')}
              label={<Trans>Fixed Duration (s)</Trans>}
              placeholder="5"
              min={0.1}
              max={3600}
              step={0.5}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('density')}
              label={<Trans>Screen Density</Trans>}
              placeholder="0"
              min={-1}
              description={
                <Trans>
                  -1 = non-overlapping, 0 = unlimited, &gt;0 = max on-screen
                  items.
                </Trans>
              }
              footer={
                <div className="flex flex-wrap gap-1.5">
                  {[
                    { label: msg`No Overlap (-1)`, value: -1 },
                    { label: msg`Unlimited (0)`, value: 0 },
                    { label: msg`Max 30`, value: 30 },
                    { label: msg`Max 50`, value: 50 },
                  ].map((opt) => {
                    const current = Number(watchedConfig?.density ?? 0);
                    const active = current === opt.value;
                    return (
                      <button
                        key={opt.value}
                        type="button"
                        onClick={() =>
                          setStyleField(
                            'density',
                            opt.value === 0 ? undefined : opt.value,
                          )
                        }
                        className={cn(
                          'rounded-md border px-2 py-0.5 text-[11px] transition-colors',
                          active
                            ? 'border-primary/60 bg-primary/15 text-primary font-medium'
                            : 'border-border/50 bg-background/60 text-muted-foreground hover:border-border hover:text-foreground',
                        )}
                      >
                        {i18n._(opt.label)}
                      </button>
                    );
                  })}
                </div>
              }
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('line_spacing')}
              label={<Trans>Line Spacing (px)</Trans>}
              placeholder="0"
            />
            <ProcessorFilterField fieldKeys={['width_mode']}>
              <FormField
                control={control}
                name={fieldPath('width_mode')}
                render={({ field }) => (
                  <FormItem className="gap-1.5">
                    <ProcessorFieldLabel
                      label={<Trans>Text Width Estimation</Trans>}
                      fieldKey="width_mode"
                    />
                    <Select
                      value={
                        (watchedConfig?.width_mode as string | undefined) ??
                        UNSET_SELECT_VALUE
                      }
                      onValueChange={(val) =>
                        field.onChange(
                          val === UNSET_SELECT_VALUE ? undefined : val,
                        )
                      }
                    >
                      <FormControl>
                        <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                          <SelectValue />
                        </SelectTrigger>
                      </FormControl>
                      <SelectContent className={CONFIG_SELECT_CONTENT}>
                        <SelectItem value={UNSET_SELECT_VALUE}>
                          <Trans>Proportional Unicode (default)</Trans>
                        </SelectItem>
                        <SelectItem value="proportional">
                          <Trans>Proportional Unicode</Trans>
                        </SelectItem>
                        <SelectItem value="legacy">
                          <Trans>Legacy C formula</Trans>
                        </SelectItem>
                      </SelectContent>
                    </Select>
                    <FormMessage />
                  </FormItem>
                )}
              />
            </ProcessorFilterField>
          </div>
        </ProcessorSection>
      </ProcessorBentoGrid>

      <div className="space-y-3">
        <ProcessorDisclosure<DanmakuFactoryConfig>
          id="danmaku-filtering"
          icon={Filter}
          iconClassName="text-sky-500"
          title={<Trans>Filtering, Paid Events & Stats</Trans>}
          summary={filterSummary}
          fields={FILTER_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <ToggleChipGroupField
            control={control}
            name={fieldPath('block_modes')}
            label={<Trans>Blocked Message Types</Trans>}
            description={
              <Trans>
                Select categories to filter out before track layout.
              </Trans>
            }
            options={BLOCK_MODE_OPTIONS}
          />

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <OptionalBooleanField
              control={control}
              name={fieldPath('show_usernames')}
              label={<Trans>Show Sender Names</Trans>}
              defaultLabel={<Trans>Default (Off)</Trans>}
            />
            <OptionalBooleanField
              control={control}
              name={fieldPath('font_size_strict')}
              label={<Trans>Lock Uniform Font Size</Trans>}
              defaultLabel={<Trans>Default (Off)</Trans>}
            />
            <OptionalBooleanField
              control={control}
              name={fieldPath('save_blocked')}
              label={<Trans>Save Blocked as Comments</Trans>}
              defaultLabel={<Trans>Default (On)</Trans>}
            />
          </div>

          <div className="space-y-3 border-t border-border/40 pt-4">
            <ProcessorSubsectionHeader icon={MessageSquare}>
              <Trans>SuperChat, Gift & Guard Box</Trans>
            </ProcessorSubsectionHeader>
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
              <OptionalBooleanField
                control={control}
                name={fieldPath('show_msgbox')}
                label={<Trans>Paid Message Box</Trans>}
                defaultLabel={<Trans>Default (On)</Trans>}
              />
              <ProcessorNumberField
                control={control}
                name={fieldPath('msgbox_font_size')}
                label={<Trans>Message Box Font Size</Trans>}
                placeholder="38"
                min={1}
                max={4096}
              />
              <ProcessorNumberField
                control={control}
                name={fieldPath('gift_min_price')}
                label={<Trans>Minimum Gift Price (CNY)</Trans>}
                placeholder="0"
                min={0}
                step={0.1}
              />
            </div>
          </div>

          <div className="border-t border-border/40 pt-4">
            <ToggleChipGroupField
              control={control}
              name={fieldPath('stat_modes')}
              label={<Trans>Statistics Overlay</Trans>}
              description={
                <Trans>
                  Optional HUD summary table and live density chart rendered
                  into the subtitle stream.
                </Trans>
              }
              options={STAT_MODE_OPTIONS}
            />
          </div>
        </ProcessorDisclosure>

        <ProcessorDisclosure<DanmakuFactoryConfig>
          id="danmaku-pipeline"
          icon={Settings}
          iconClassName="text-orange-500"
          title={<Trans>Processing Behavior & Cleanup</Trans>}
          summary={pipelineSummary}
          fields={PIPELINE_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-3">
            <ProcessorFlagField
              control={control}
              name={fieldPath('overwrite')}
              title={<Trans>Overwrite Output</Trans>}
              description={<Trans>Overwrite existing .ass files</Trans>}
            />
            <ProcessorFlagField
              control={control}
              name={fieldPath('verify_output_exists')}
              title={<Trans>Verify Output</Trans>}
              description={<Trans>Check if file exists after conversion</Trans>}
            />
            <ProcessorFlagField
              control={control}
              name={fieldPath('prefer_manifest')}
              title={<Trans>Prefer recording pairing</Trans>}
              description={
                <Trans>
                  Convert only the chat files that belong to this recording's
                  segments
                </Trans>
              }
            />
            <ProcessorFlagField
              control={control}
              name={fieldPath('passthrough_inputs')}
              title={<Trans>Passthrough Inputs</Trans>}
              description={<Trans>Include original files in outputs</Trans>}
            />
            <ProcessorFlagField
              control={control}
              name={fieldPath('delete_source_xml_on_success')}
              danger
              title={<Trans>Delete Source XML</Trans>}
              description={
                <Trans>Delete XML files after successful conversion</Trans>
              }
            />
          </div>
        </ProcessorDisclosure>

        <ProcessorDisclosure<DanmakuFactoryConfig>
          id="danmaku-execution"
          icon={Terminal}
          iconClassName="text-blue-500"
          title={<Trans>Execution Settings</Trans>}
          summary={executionSummary}
          fields={EXECUTION_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <ProcessorTextField
            control={control}
            name={fieldPath('binary_path')}
            label={<Trans>External Binary Path</Trans>}
            hint={
              <Badge
                variant="outline"
                className="h-4.5 px-1.5 text-[10px] font-medium border-amber-500/40 bg-amber-500/10 text-amber-700 dark:text-amber-400"
              >
                <Trans>Deprecated</Trans>
              </Badge>
            }
            description={
              <Trans>
                Leave empty to use the built-in Rust engine (default). External
                DanmakuFactory binaries and DANMAKU_FACTORY_PATH are deprecated
                and will be removed in a future release.
              </Trans>
            }
            footer={
              externalBinaryPath ? (
                <div
                  role="status"
                  className="flex items-start gap-2 rounded-lg border border-amber-500/35 bg-amber-500/8 px-3 py-2 text-xs leading-relaxed text-amber-800 dark:text-amber-300"
                >
                  <AlertTriangle
                    aria-hidden="true"
                    className="mt-0.5 size-3.5 shrink-0 text-amber-600 dark:text-amber-400"
                  />
                  <p className="min-w-0">
                    <Trans>
                      This step is configured to run an external DanmakuFactory
                      binary, which is deprecated and will be removed in a
                      future release. Clear this field to switch to the built-in
                      Rust engine.
                    </Trans>
                  </p>
                </div>
              ) : undefined
            }
            placeholder={i18n._(msg`Built-in native engine`)}
            className={cn(
              'font-mono text-xs',
              externalBinaryPath && 'border-amber-500/50',
            )}
          />
          <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-4">
            <ProcessorListField
              control={control}
              name={fieldPath('args')}
              label={<Trans>Command Arguments</Trans>}
              // Tokens are bound values: literal `{...}` inlined into a Lingui message becomes
              // an unbound ICU placeholder and renders as an empty string.
              description={
                <Trans>
                  Command template args. Use {INPUT_TOKEN} and {OUTPUT_TOKEN}{' '}
                  placeholders.
                </Trans>
              }
              placeholder={i18n._(msg`Add argument template`)}
            />
            <ProcessorListField
              control={control}
              name={fieldPath('extra_args')}
              label={<Trans>Extra Arguments</Trans>}
              description={
                <Trans>
                  Additional CLI flags appended last (overrides visual fields
                  above, e.g. --blacklist).
                </Trans>
              }
              placeholder={i18n._(msg`Add extra argument`)}
            />
          </div>
        </ProcessorDisclosure>
      </div>
    </ProcessorFormRoot>
  );
}
