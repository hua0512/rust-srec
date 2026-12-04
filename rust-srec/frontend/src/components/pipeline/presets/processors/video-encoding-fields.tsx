import { useState, type ReactNode } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { RefreshCw } from 'lucide-react';
import {
  useFormContext,
  useWatch,
  type Control,
  type FieldPath,
  type FieldValues,
} from 'react-hook-form';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { CONFIG_SELECT_CONTENT } from '@/components/config/shared/config-field';
import { queryKeys } from '@/api/query-keys';
import { getFfmpegCapabilities } from '@/server/functions/ffmpeg';
import { cn } from '@/lib/utils';
import {
  stripPathPrefix,
  useProcessorFormContext,
} from './processor-form-context';
import {
  PROCESSOR_INPUT,
  PROCESSOR_SELECT_TRIGGER,
  ProcessorFieldLabel,
  ProcessorFilterField,
  ProcessorTextField,
} from './processor-form-layout';
import {
  HWACCEL_OPTIONS,
  getCodecFamily,
  getDefaultPresetForCodecFamily,
  getHardwareCodecsForHwaccel,
  getHwaccelDevicePlaceholder,
  getPresetsForCodecFamily,
  getQualityControlSpec,
  getRequiredHwaccelForFamily,
  getSoftwareCodecs,
  isCodecAvailable,
  isCodecCompatibleWithHwaccel,
  isHwaccelAvailable,
  isKnownCodecOption,
  normalizeFormCodecValue,
  normalizeHwaccel,
  shouldResetQualityOnCodecChange,
  type VideoEncodingMode,
} from './video-encoding';

const CUSTOM_CODEC_SENTINEL = '__custom__';

function AvailableBadge() {
  return (
    <span className="shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium leading-none bg-emerald-500/15 text-emerald-700 dark:text-emerald-400">
      <Trans context="encoder">Available</Trans>
    </span>
  );
}

interface VideoEncodingPaths {
  hwaccel: FieldPath<FieldValues>;
  hwaccelDevice: FieldPath<FieldValues>;
  videoCodec: FieldPath<FieldValues>;
  preset: FieldPath<FieldValues>;
  crf: FieldPath<FieldValues>;
}

export function useVideoEncodingForm({
  control,
  paths,
  mode,
}: {
  control: Control<FieldValues>;
  paths: VideoEncodingPaths;
  mode: VideoEncodingMode;
}) {
  const { setValue, getValues } = useFormContext();
  const queryClient = useQueryClient();
  const [customCodecSource, setCustomCodecSource] = useState<string | null>(
    null,
  );
  const [isRefreshingCapabilities, setIsRefreshingCapabilities] =
    useState(false);

  const capabilitiesQuery = useQuery({
    queryKey: queryKeys.ffmpeg.capabilities(),
    queryFn: () => getFfmpegCapabilities({ data: {} }),
    staleTime: 5 * 60_000,
    refetchOnWindowFocus: false,
    retry: false,
  });
  const capabilities = capabilitiesQuery.data;

  const refreshCapabilities = async () => {
    setIsRefreshingCapabilities(true);
    try {
      const fresh = await getFfmpegCapabilities({ data: { refresh: true } });
      queryClient.setQueryData(queryKeys.ffmpeg.capabilities(), fresh);
    } catch {
      // Keep the previously cached capabilities if re-probing fails.
    } finally {
      setIsRefreshingCapabilities(false);
    }
  };

  const videoCodec = useWatch({ control, name: paths.videoCodec });
  const hwaccel = useWatch({ control, name: paths.hwaccel });

  const rawCodec = typeof videoCodec === 'string' ? videoCodec : '';
  const normalizedHwaccel = normalizeHwaccel(hwaccel);
  const normalizedCodec = normalizeFormCodecValue(videoCodec, mode);
  const isVideoCopy =
    mode === 'remux' && (!normalizedCodec || normalizedCodec === 'copy');
  const codecFamily = getCodecFamily(normalizedCodec);
  const presetOptions = getPresetsForCodecFamily(codecFamily);
  const qualitySpec = getQualityControlSpec(normalizedCodec);
  const hwCodecs = getHardwareCodecsForHwaccel(normalizedHwaccel, mode);
  const devicePlaceholder = getHwaccelDevicePlaceholder(
    normalizedHwaccel,
    capabilities?.dri_devices,
  );
  const isCustomCodecMode =
    customCodecSource === rawCodec ||
    !isKnownCodecOption(normalizedCodec, normalizedHwaccel, mode);
  const hasKnownHwaccel = HWACCEL_OPTIONS.some(
    (opt) => opt.value === normalizedHwaccel,
  );

  // Sync dependent fields only on explicit user changes so loading a saved
  // config via `form.reset` never overwrites stored presets or quality values.
  const handleVideoCodecChange = (newCodec: string) => {
    const nextFamily = getCodecFamily(newCodec);
    const nextQualitySpec = getQualityControlSpec(newCodec);
    if (nextFamily !== codecFamily) {
      const nextPreset = getDefaultPresetForCodecFamily(nextFamily);
      if (mode === 'remux' || nextPreset !== undefined) {
        setValue(paths.preset, nextPreset);
      }
    }
    if (
      shouldResetQualityOnCodecChange(
        qualitySpec,
        nextQualitySpec,
        getValues(paths.crf),
      )
    ) {
      setValue(paths.crf, nextQualitySpec.defaultValue);
    }
    const requiredHw = getRequiredHwaccelForFamily(nextFamily);
    if (requiredHw && !isCodecCompatibleWithHwaccel(newCodec, hwaccel)) {
      setValue(paths.hwaccel, requiredHw);
    }
  };

  const handleHwaccelChange = (newHwaccel: string) => {
    if (!isCodecCompatibleWithHwaccel(normalizedCodec, newHwaccel)) {
      setCustomCodecSource(null);
      if (mode === 'remux') {
        setValue(paths.videoCodec, 'copy');
        setValue(paths.preset, undefined);
      } else {
        setValue(paths.videoCodec, 'libx264');
        setValue(paths.preset, 'veryfast');
      }
    }
    if (!getHwaccelDevicePlaceholder(newHwaccel, capabilities?.dri_devices)) {
      setValue(paths.hwaccelDevice, undefined);
    }
  };

  return {
    control,
    paths,
    mode,
    capabilities,
    isProbingCapabilities:
      capabilitiesQuery.isPending || isRefreshingCapabilities,
    refreshCapabilities,
    normalizedHwaccel,
    normalizedCodec,
    rawCodec,
    isVideoCopy,
    codecFamily,
    presetOptions,
    qualitySpec,
    hwCodecs,
    devicePlaceholder,
    isCustomCodecMode,
    hasKnownHwaccel,
    setCustomCodecSource,
    handleVideoCodecChange,
    handleHwaccelChange,
  };
}

type VideoEncodingFormState = ReturnType<typeof useVideoEncodingForm>;

export function HwaccelFields({ state }: { state: VideoEncodingFormState }) {
  const { i18n } = useLingui();
  const ctx = useProcessorFormContext();
  const {
    control,
    paths,
    capabilities,
    isProbingCapabilities,
    refreshCapabilities,
    normalizedHwaccel,
    hasKnownHwaccel,
    devicePlaceholder,
    handleHwaccelChange,
  } = state;
  const selectedHwaccelAvailable = isHwaccelAvailable(
    normalizedHwaccel,
    capabilities,
  );
  const hwaccelKey = stripPathPrefix(paths.hwaccel, ctx?.pathPrefix);

  return (
    <>
      <ProcessorFilterField fieldKeys={[hwaccelKey]}>
        <FormField
          control={control}
          name={paths.hwaccel}
          render={({ field }) => (
            <FormItem className="gap-1.5">
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0 flex-1">
                  <ProcessorFieldLabel
                    label={<Trans>Hardware Acceleration</Trans>}
                    fieldKey={hwaccelKey}
                  />
                </div>
                {capabilities && (
                  <button
                    type="button"
                    onClick={() => void refreshCapabilities()}
                    disabled={isProbingCapabilities}
                    title={i18n._(msg`Re-detect host hardware encoders`)}
                    aria-label={i18n._(msg`Re-detect host hardware encoders`)}
                    className="inline-flex items-center gap-1 text-[11px] text-muted-foreground hover:text-foreground disabled:opacity-50 transition-colors"
                  >
                    <RefreshCw
                      className={cn(
                        'size-3',
                        isProbingCapabilities && 'animate-spin',
                      )}
                    />
                  </button>
                )}
              </div>
              <Select
                onValueChange={(v) => {
                  if (!v) return;
                  handleHwaccelChange(v);
                  field.onChange(v === 'none' ? undefined : v);
                }}
                value={normalizedHwaccel}
              >
                <FormControl>
                  <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                    <SelectValue placeholder={i18n._(msg`None (CPU)`)} />
                  </SelectTrigger>
                </FormControl>
                <SelectContent className={CONFIG_SELECT_CONTENT}>
                  {HWACCEL_OPTIONS.map((opt) => (
                    <SelectItem key={opt.value} value={opt.value}>
                      <span className="truncate">{i18n._(opt.label)}</span>
                      {isHwaccelAvailable(opt.value, capabilities) === true && (
                        <AvailableBadge />
                      )}
                    </SelectItem>
                  ))}
                  {!hasKnownHwaccel && (
                    <SelectItem value={normalizedHwaccel}>
                      {normalizedHwaccel}
                    </SelectItem>
                  )}
                </SelectContent>
              </Select>
              {selectedHwaccelAvailable === false && (
                <FormDescription className="text-[11px] text-amber-600 dark:text-amber-400">
                  <Trans>
                    Not detected as available on this host. You can still save
                    this configuration.
                  </Trans>
                </FormDescription>
              )}
              <FormMessage />
            </FormItem>
          )}
        />
      </ProcessorFilterField>

      {devicePlaceholder && (
        <ProcessorTextField
          control={control}
          name={paths.hwaccelDevice}
          label={<Trans>Hardware Device</Trans>}
          placeholder={devicePlaceholder}
          description={
            <Trans>
              Optional device path or GPU index (leave blank for default)
            </Trans>
          }
          className="font-mono text-xs"
        />
      )}
    </>
  );
}

export function VideoCodecField({ state }: { state: VideoEncodingFormState }) {
  const { i18n } = useLingui();
  const ctx = useProcessorFormContext();
  const {
    control,
    paths,
    mode,
    capabilities,
    normalizedCodec,
    rawCodec,
    hwCodecs,
    isCustomCodecMode,
    setCustomCodecSource,
    handleVideoCodecChange,
  } = state;
  const softwareCodecs = getSoftwareCodecs(mode);
  const selectedCodecAvailable = isCustomCodecMode
    ? undefined
    : isCodecAvailable(normalizedCodec, capabilities);
  const codecKey = stripPathPrefix(paths.videoCodec, ctx?.pathPrefix);

  return (
    <ProcessorFilterField fieldKeys={[codecKey]}>
      <FormField
        control={control}
        name={paths.videoCodec}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <ProcessorFieldLabel
              label={<Trans>Video Codec</Trans>}
              fieldKey={codecKey}
            />
            <Select
              onValueChange={(v) => {
                // Radix can emit '' while a reset mounts the options.
                if (!v) return;
                if (v === CUSTOM_CODEC_SENTINEL) {
                  setCustomCodecSource(rawCodec);
                  return;
                }
                setCustomCodecSource(null);
                handleVideoCodecChange(v);
                field.onChange(v);
              }}
              value={
                isCustomCodecMode ? CUSTOM_CODEC_SENTINEL : normalizedCodec
              }
            >
              <FormControl>
                <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                  <SelectValue
                    placeholder={
                      mode === 'remux' ? i18n._(msg`Select codec`) : 'libx264'
                    }
                  />
                </SelectTrigger>
              </FormControl>
              <SelectContent className={CONFIG_SELECT_CONTENT}>
                {mode === 'remux' && (
                  <SelectItem value="copy">
                    <Trans>Copy (Passthrough)</Trans>
                  </SelectItem>
                )}
                {hwCodecs.length > 0 && (
                  <SelectGroup>
                    <SelectLabel>
                      <Trans>Hardware Encoders</Trans>
                    </SelectLabel>
                    {hwCodecs.map((codec) => (
                      <SelectItem key={codec.value} value={codec.value}>
                        <span className="truncate">{codec.label}</span>
                        {isCodecAvailable(codec.value, capabilities) ===
                          true && <AvailableBadge />}
                      </SelectItem>
                    ))}
                  </SelectGroup>
                )}
                <SelectGroup>
                  <SelectLabel>
                    <Trans>Software (CPU)</Trans>
                  </SelectLabel>
                  {softwareCodecs.map((codec) => (
                    <SelectItem key={codec.value} value={codec.value}>
                      <span className="truncate">{codec.label}</span>
                      {isCodecAvailable(codec.value, capabilities) === true && (
                        <AvailableBadge />
                      )}
                    </SelectItem>
                  ))}
                </SelectGroup>
                <SelectItem value={CUSTOM_CODEC_SENTINEL}>
                  <Trans>Custom FFmpeg encoder…</Trans>
                </SelectItem>
              </SelectContent>
            </Select>
            {selectedCodecAvailable === false && (
              <FormDescription className="text-[11px] text-amber-600 dark:text-amber-400">
                <Trans>
                  This encoder was not detected as working on this host.
                </Trans>
              </FormDescription>
            )}
            {isCustomCodecMode && (
              <Input
                value={rawCodec}
                aria-label={i18n._(msg`Custom FFmpeg encoder`)}
                onChange={(e) => {
                  setCustomCodecSource(e.target.value);
                  field.onChange(e.target.value);
                }}
                placeholder={mode === 'remux' ? 'h264_v4l2m2m' : 'libx264'}
                className={cn(PROCESSOR_INPUT, 'mt-1.5 font-mono text-xs')}
              />
            )}
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

export function EncodingPresetField({
  state,
  label,
  placeholder,
  showActiveBadge = false,
}: {
  state: VideoEncodingFormState;
  label: ReactNode;
  placeholder: string;
  showActiveBadge?: boolean;
}) {
  const { i18n } = useLingui();
  const ctx = useProcessorFormContext();
  const { control, paths, isVideoCopy, codecFamily, presetOptions } = state;
  const watchedPreset = useWatch({ control, name: paths.preset }) as
    | string
    | undefined;

  if (isVideoCopy || presetOptions.length === 0) {
    return null;
  }

  const fallbackPreset = getDefaultPresetForCodecFamily(codecFamily) || '';
  const presetKey = stripPathPrefix(paths.preset, ctx?.pathPrefix);

  return (
    <ProcessorFilterField fieldKeys={[presetKey]}>
      <FormField
        control={control}
        name={paths.preset}
        render={({ field }) => {
          const currentValue = watchedPreset || fallbackPreset;
          const hasCurrentOption =
            !currentValue ||
            presetOptions.some((p) => p.value === currentValue);
          return (
            <FormItem className="gap-1.5">
              {showActiveBadge ? (
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    <ProcessorFieldLabel label={label} fieldKey={presetKey} />
                  </div>
                  <span className="text-[10px] uppercase tracking-wider text-muted-foreground/70">
                    {currentValue || 'medium'}
                  </span>
                </div>
              ) : (
                <ProcessorFieldLabel label={label} fieldKey={presetKey} />
              )}
              <Select
                onValueChange={(v) => {
                  if (!v) return;
                  field.onChange(v);
                }}
                value={currentValue}
              >
                <FormControl>
                  <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                    <SelectValue placeholder={placeholder} />
                  </SelectTrigger>
                </FormControl>
                <SelectContent className={CONFIG_SELECT_CONTENT}>
                  {presetOptions.map((p) => (
                    <SelectItem key={p.value} value={p.value}>
                      {p.hint ? `${p.label} (${i18n._(p.hint)})` : p.label}
                    </SelectItem>
                  ))}
                  {!hasCurrentOption && (
                    <SelectItem value={currentValue}>
                      {currentValue.toUpperCase()}
                    </SelectItem>
                  )}
                </SelectContent>
              </Select>
              <FormMessage />
            </FormItem>
          );
        }}
      />
    </ProcessorFilterField>
  );
}
