import { memo, useMemo, type ReactNode } from 'react';
import { useWatch, type FieldPath, type FieldValues } from 'react-hook-form';
import { z } from 'zod';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import {
  Film,
  Layers,
  Music,
  Play,
  Plus,
  Sliders,
  Square,
  Tags,
  Timer,
  Trash2,
  type LucideIcon,
} from 'lucide-react';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { Button } from '@/components/ui/button';
import { Slider } from '@/components/ui/slider';
import { InputWithUnit } from '@/components/ui/input-with-unit';
import { useRowKeys } from '@/hooks/use-row-keys';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import {
  ProcessorFormRoot,
  ProcessorOptionsToolbar,
  useProcessorFormContext,
} from './processor-form-context';
import {
  ProcessorBentoGrid,
  ProcessorDisclosure,
  ProcessorFieldLabel,
  ProcessorFilterField,
  ProcessorFlagField,
  ProcessorListField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorSelectField,
  ProcessorSubsectionHeader,
  ProcessorTextField,
  type DisclosureSummaryChip,
} from './processor-form-layout';
import { RemuxConfigSchema } from '../processor-schemas';
import {
  EncodingPresetField,
  HwaccelFields,
  VideoCodecField,
  useVideoEncodingForm,
} from './video-encoding-fields';

type RemuxConfig = z.infer<typeof RemuxConfigSchema>;

const AUDIO_CODECS = [
  { value: 'copy', label: <Trans>Copy (Passthrough)</Trans> },
  { value: 'aac', label: 'AAC' },
  { value: 'mp3', label: 'MP3' },
  { value: 'opus', label: 'Opus' },
  { value: 'flac', label: 'FLAC' },
  { value: 'none', label: <Trans>None (Strip Audio)</Trans> },
];

const VIDEO_CORE_FIELDS: ReadonlyArray<keyof RemuxConfig> = [
  'format',
  'hwaccel',
  'hwaccel_device',
  'video_codec',
  'preset',
  'crf',
];

const AUDIO_DIM_FIELDS: ReadonlyArray<keyof RemuxConfig> = [
  'audio_codec',
  'audio_bitrate',
  'resolution',
  'fps',
  'video_bitrate',
];

const CONTAINER_CLEANUP_FIELDS: ReadonlyArray<keyof RemuxConfig> = [
  'faststart',
  'overwrite',
  'remove_input_on_success',
  'include_recording_metadata',
];

const TRIM_FILTER_FIELDS: ReadonlyArray<keyof RemuxConfig> = [
  'start_time',
  'duration',
  'end_time',
  'video_filter',
  'audio_filter',
];

const STREAMS_FLAGS_FIELDS: ReadonlyArray<keyof RemuxConfig> = [
  'map_streams',
  'metadata',
  'input_options',
  'output_options',
];

function MetadataTagRows({
  value,
  onChange,
}: {
  value: Array<[string, string]>;
  onChange: (next: Array<[string, string]>) => void;
}) {
  const { i18n } = useLingui();
  const rowKeys = useRowKeys(value.length);

  if (value.length === 0) {
    return (
      <div className="rounded-lg border border-dashed border-border/50 py-3.5 text-center text-xs text-muted-foreground/70">
        <Trans>No metadata tags added</Trans>
      </div>
    );
  }

  return (
    <div className="space-y-2">
      {value.map(([key, tagValue], index) => (
        <div key={rowKeys.keyAt(index)} className="flex items-center gap-2">
          <div className="relative flex-1 group/input">
            <Tags className="absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground/50 group-focus-within/input:text-primary transition-colors" />
            <Input
              placeholder={i18n._(msg`Key`)}
              aria-label={i18n._(msg`Key`)}
              value={key}
              onChange={(e) =>
                onChange(
                  value.map((pair, i) =>
                    i === index ? [e.target.value, tagValue] : pair,
                  ),
                )
              }
              className="h-9 bg-background/80 pl-8 border-border/60 text-xs"
            />
          </div>
          <Input
            placeholder={i18n._(msg`Value`)}
            aria-label={i18n._(msg`Value`)}
            value={tagValue}
            onChange={(e) =>
              onChange(
                value.map((pair, i) =>
                  i === index ? [key, e.target.value] : pair,
                ),
              )
            }
            className="h-9 flex-1 bg-background/80 border-border/60 text-xs"
          />
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-9 shrink-0 text-muted-foreground/50 hover:bg-destructive/10 hover:text-destructive"
            onClick={() => {
              rowKeys.removeAt(index);
              onChange(value.filter((_, i) => i !== index));
            }}
            aria-label={i18n._(msg`Remove custom tag`)}
          >
            <Trash2 className="size-4" />
          </Button>
        </div>
      ))}
    </div>
  );
}

/** Start, duration and end of the trimmed range; clearing one leaves the bound unset. */
function TrimTimeField({
  control,
  name,
  fieldKey,
  icon: Icon,
  label,
}: {
  control: ProcessorConfigFormProps['control'];
  name: FieldPath<FieldValues>;
  fieldKey: string;
  icon: LucideIcon;
  label: ReactNode;
}) {
  const watchedValue = useWatch({ control, name }) as number | null | undefined;
  return (
    <ProcessorFilterField fieldKeys={[fieldKey]}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <ProcessorFieldLabel
              label={
                <span className="inline-flex items-center gap-1.5">
                  <Icon className="size-3.5 text-muted-foreground" />
                  {label}
                </span>
              }
              fieldKey={fieldKey}
            />
            <FormControl>
              <InputWithUnit
                unitType="duration"
                value={watchedValue}
                onChange={(val: number | null) =>
                  field.onChange(val ?? undefined)
                }
                className="bg-background/80"
              />
            </FormControl>
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

/** Informational callout hidden while a search or modified-only filter is active. */
function VideoCopyHint() {
  const ctx = useProcessorFormContext();
  if (ctx?.isFiltering) return null;
  return (
    <div className="rounded-lg border border-border/50 bg-muted/25 px-3 py-2.5 text-xs text-muted-foreground">
      <Trans>
        Video is set to Copy (Passthrough). Choose a video codec to configure
        quality, resolution, framerate, or bitrate.
      </Trans>
    </div>
  );
}

export const RemuxConfigForm = memo(function RemuxConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<RemuxConfig>(pathPrefix);

  const [
    audioCodec,
    format,
    crf,
    faststart,
    removeInput,
    includeMeta,
    startTime,
    duration,
    endTime,
    videoFilter,
    audioFilter,
    mapStreams,
    metadata,
    inputOptions,
    outputOptions,
  ] = useWatch({
    control,
    name: [
      fieldPath('audio_codec'),
      fieldPath('format'),
      fieldPath('crf'),
      fieldPath('faststart'),
      fieldPath('remove_input_on_success'),
      fieldPath('include_recording_metadata'),
      fieldPath('start_time'),
      fieldPath('duration'),
      fieldPath('end_time'),
      fieldPath('video_filter'),
      fieldPath('audio_filter'),
      fieldPath('map_streams'),
      fieldPath('metadata'),
      fieldPath('input_options'),
      fieldPath('output_options'),
    ],
  }) as [
    string | undefined,
    string | undefined,
    number | undefined,
    boolean | undefined,
    boolean | undefined,
    boolean | undefined,
    number | undefined,
    number | undefined,
    number | undefined,
    string | undefined,
    string | undefined,
    string[] | undefined,
    Array<[string, string]> | undefined,
    string[] | undefined,
    string[] | undefined,
  ];

  const encoding = useVideoEncodingForm({
    control,
    mode: 'remux',
    paths: {
      hwaccel: fieldPath('hwaccel'),
      hwaccelDevice: fieldPath('hwaccel_device'),
      videoCodec: fieldPath('video_codec'),
      preset: fieldPath('preset'),
      crf: fieldPath('crf'),
    },
  });

  const { isVideoCopy, qualitySpec } = encoding;
  const isAudioCopy = !audioCodec || audioCodec === 'copy';

  // The backend adds `-movflags +faststart` only for these containers, so for any other format
  // the switch shows off and is locked while the stored choice is kept for a later switch back.
  const faststartSupported =
    !format || ['mp4', 'mov', 'm4v'].includes(format.toLowerCase());

  const containerSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (faststartSupported && faststart !== false) {
      chips.push({ label: '+faststart' });
    } else if (faststart === false) {
      chips.push({ label: i18n._(msg`No faststart`), modified: true });
    }
    if (removeInput) {
      chips.push({ label: i18n._(msg`Deletes original`), modified: true });
    }
    if (includeMeta) {
      chips.push({ label: i18n._(msg`Recording metadata`), modified: true });
    }
    return chips;
  }, [i18n, faststartSupported, faststart, removeInput, includeMeta]);

  const trimFilterSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (startTime || duration || endTime) {
      chips.push({ label: i18n._(msg`Trimmed`), modified: true });
    }
    if (videoFilter?.trim() || audioFilter?.trim()) {
      chips.push({ label: i18n._(msg`Custom filters`), modified: true });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`Full stream`) });
    }
    return chips;
  }, [i18n, startTime, duration, endTime, videoFilter, audioFilter]);

  const streamsFlagsSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    const maps = Array.isArray(mapStreams) ? mapStreams.length : 0;
    const tags = Array.isArray(metadata) ? metadata.length : 0;
    const count =
      (Array.isArray(inputOptions) ? inputOptions.length : 0) +
      (Array.isArray(outputOptions) ? outputOptions.length : 0);
    if (maps > 0) {
      chips.push({ label: i18n._(msg`${maps} stream maps`), modified: true });
    }
    if (tags > 0) {
      chips.push({ label: i18n._(msg`${tags} tags`), modified: true });
    }
    if (count > 0) {
      chips.push({ label: i18n._(msg`${count} custom flags`), modified: true });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`Defaults`) });
    }
    return chips;
  }, [i18n, mapStreams, metadata, inputOptions, outputOptions]);

  return (
    <ProcessorFormRoot
      schema={RemuxConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorOptionsToolbar />

      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Film}
          iconClassName="text-purple-500"
          title={<Trans>Video & Container</Trans>}
          fields={VIDEO_CORE_FIELDS}
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <ProcessorTextField
              control={control}
              name={fieldPath('format')}
              label={<Trans>Output Format</Trans>}
              placeholder="mp4"
              className="font-mono text-xs"
            />
            <HwaccelFields state={encoding} />
            <VideoCodecField state={encoding} />
            <EncodingPresetField
              state={encoding}
              label={<Trans>Encoding Preset</Trans>}
              placeholder={i18n._(msg`Select preset`)}
              showActiveBadge
            />
          </div>

          {!isVideoCopy && (
            <ProcessorFilterField fieldKeys={['crf']}>
              <FormField
                control={control}
                name={fieldPath('crf')}
                render={({ field }) => (
                  <FormItem className="gap-1.5 border-t border-border/40 pt-3">
                    <div className="flex items-center justify-between gap-2">
                      <ProcessorFieldLabel
                        label={i18n._(qualitySpec.label)}
                        fieldKey="crf"
                      />
                      <span className="rounded border border-border/60 bg-background px-2 py-0.5 font-mono text-xs font-semibold tabular-nums">
                        {crf ?? qualitySpec.defaultValue}
                      </span>
                    </div>
                    <div className="flex items-center gap-3 pt-1">
                      <span
                        aria-hidden="true"
                        className="w-8 text-right text-[10px] font-medium text-muted-foreground"
                      >
                        {qualitySpec.higherIsBetter ? (
                          <Trans context="quality">Worst</Trans>
                        ) : (
                          <Trans context="quality">Best</Trans>
                        )}
                      </span>
                      <FormControl>
                        <Slider
                          aria-label={i18n._(qualitySpec.label)}
                          min={qualitySpec.min}
                          max={qualitySpec.max}
                          step={1}
                          value={[
                            Math.min(
                              qualitySpec.max,
                              Math.max(
                                qualitySpec.min,
                                crf ?? qualitySpec.defaultValue,
                              ),
                            ),
                          ]}
                          onValueChange={(val: number[]) =>
                            field.onChange(val[0])
                          }
                          className="flex-1"
                        />
                      </FormControl>
                      <span
                        aria-hidden="true"
                        className="w-8 text-[10px] font-medium text-muted-foreground"
                      >
                        {qualitySpec.higherIsBetter ? (
                          <Trans context="quality">Best</Trans>
                        ) : (
                          <Trans context="quality">Worst</Trans>
                        )}
                      </span>
                    </div>
                    <FormDescription className="text-[11px] text-right">
                      {i18n._(qualitySpec.description)}
                    </FormDescription>
                    <FormMessage />
                  </FormItem>
                )}
              />
            </ProcessorFilterField>
          )}
        </ProcessorSection>

        <ProcessorSection
          icon={Music}
          iconClassName="text-pink-500"
          title={<Trans>Audio & Dimensions</Trans>}
          fields={AUDIO_DIM_FIELDS}
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <ProcessorSelectField
              control={control}
              name={fieldPath('audio_codec')}
              label={<Trans>Audio Codec</Trans>}
              placeholder={i18n._(msg`Select codec`)}
              options={AUDIO_CODECS}
            />
            {!isAudioCopy && audioCodec !== 'none' && (
              <ProcessorTextField
                control={control}
                name={fieldPath('audio_bitrate')}
                label={<Trans>Audio Bitrate</Trans>}
                placeholder={i18n._(msg`e.g. 192k`)}
                className="font-mono text-xs"
              />
            )}
          </div>

          {!isVideoCopy ? (
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-3.5 border-t border-border/40 pt-3">
              <ProcessorTextField
                control={control}
                name={fieldPath('resolution')}
                label={<Trans>Resolution (Scale)</Trans>}
                placeholder={i18n._(msg`e.g. 1920:1080`)}
                className="font-mono text-xs"
              />
              <ProcessorNumberField
                control={control}
                name={fieldPath('fps')}
                label={<Trans>Framerate (FPS)</Trans>}
                placeholder={i18n._(msg`e.g. 60`)}
                className="font-mono text-xs"
              />
              <ProcessorTextField
                control={control}
                name={fieldPath('video_bitrate')}
                label={<Trans>Video Bitrate</Trans>}
                placeholder={i18n._(msg`e.g. 5000k`)}
                className="font-mono text-xs"
              />
            </div>
          ) : (
            <VideoCopyHint />
          )}
        </ProcessorSection>
      </ProcessorBentoGrid>

      <div className="space-y-3">
        <ProcessorDisclosure<RemuxConfig>
          id="remux-container-cleanup"
          icon={Sliders}
          title={<Trans>Container & Cleanup</Trans>}
          summary={containerSummary}
          fields={CONTAINER_CLEANUP_FIELDS}
          control={control}
          fieldPath={fieldPath}
          defaultOpen
        >
          <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-3">
            <ProcessorFlagField
              control={control}
              name={fieldPath('faststart')}
              disabled={!faststartSupported}
              checked={(val) => faststartSupported && Boolean(val)}
              title={<Trans>Web Optimize</Trans>}
              description={
                <>
                  <Trans>
                    Use <code>-movflags +faststart</code>
                  </Trans>
                  {!faststartSupported && (
                    <span className="mt-0.5 block text-destructive/80">
                      <Trans>Only supported for MP4/MOV/M4V</Trans>
                    </span>
                  )}
                </>
              }
            />

            <ProcessorFlagField
              control={control}
              name={fieldPath('overwrite')}
              title={<Trans>Overwrite Files</Trans>}
              description={<Trans>Force overwrite if output exists</Trans>}
            />
            <ProcessorFlagField
              control={control}
              name={fieldPath('include_recording_metadata')}
              title={<Trans>Include Recording Metadata</Trans>}
              description={
                <Trans>
                  Add the recorded title, streamer, and UTC recording date
                  during remux.
                </Trans>
              }
            />
            <ProcessorFlagField
              control={control}
              name={fieldPath('remove_input_on_success')}
              danger
              title={<Trans>Remove Input on Success</Trans>}
              description={
                <Trans>Delete original file after successful remux</Trans>
              }
            />
          </div>
        </ProcessorDisclosure>

        <ProcessorDisclosure<RemuxConfig>
          id="remux-trim-filters"
          icon={Timer}
          iconClassName="text-indigo-500"
          title={<Trans>Trimming & Filters</Trans>}
          summary={trimFilterSummary}
          fields={TRIM_FILTER_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <TrimTimeField
              control={control}
              name={fieldPath('start_time')}
              fieldKey="start_time"
              icon={Play}
              label={<Trans>Start Time</Trans>}
            />
            <TrimTimeField
              control={control}
              name={fieldPath('duration')}
              fieldKey="duration"
              icon={Timer}
              label={<Trans>Duration</Trans>}
            />
            <TrimTimeField
              control={control}
              name={fieldPath('end_time')}
              fieldKey="end_time"
              icon={Square}
              label={<Trans>End Time</Trans>}
            />
          </div>

          {(!isVideoCopy || !isAudioCopy) && (
            <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-4 border-t border-border/40 pt-4">
              {!isVideoCopy && (
                <ProcessorTextField
                  control={control}
                  name={fieldPath('video_filter')}
                  label={<Trans>FFmpeg Video Filter</Trans>}
                  placeholder={i18n._(msg`e.g. hflip,noise=alls=20:allf=t+u`)}
                  className="font-mono text-xs"
                />
              )}
              {!isAudioCopy && (
                <ProcessorTextField
                  control={control}
                  name={fieldPath('audio_filter')}
                  label={<Trans>FFmpeg Audio Filter (-af)</Trans>}
                  placeholder={i18n._(msg`e.g. volume=0.5`)}
                  className="font-mono text-xs"
                />
              )}
            </div>
          )}
        </ProcessorDisclosure>

        <ProcessorDisclosure<RemuxConfig>
          id="remux-streams-flags"
          icon={Layers}
          iconClassName="text-blue-500"
          title={<Trans>Streams, Tags & Custom Flags</Trans>}
          summary={streamsFlagsSummary}
          fields={STREAMS_FLAGS_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-4">
            <ProcessorListField
              control={control}
              name={fieldPath('input_options')}
              label={<Trans>Input Options (-i flags)</Trans>}
              placeholder={i18n._(msg`--flag value`)}
            />
            <ProcessorListField
              control={control}
              name={fieldPath('output_options')}
              label={<Trans>Output Options</Trans>}
              description={<Trans>Appended before output filename</Trans>}
              placeholder={i18n._(msg`--flag value`)}
            />
          </div>

          <div className="space-y-4 border-t border-border/40 pt-4">
            <ProcessorSubsectionHeader icon={Layers}>
              <Trans>Streams & Metadata</Trans>
            </ProcessorSubsectionHeader>

            <ProcessorListField
              control={control}
              name={fieldPath('map_streams')}
              label={<Trans>Stream Mapping (-map)</Trans>}
              description={<Trans>e.g. 0:v:0, 0:a:0</Trans>}
              placeholder="0:v:0"
            />

            <ProcessorFilterField fieldKeys={['metadata']}>
              <FormField
                control={control}
                name={fieldPath('metadata')}
                render={({ field }) => (
                  <FormItem className="gap-2">
                    <div className="flex items-center justify-between">
                      <ProcessorFieldLabel
                        label={<Trans>Metadata Tags</Trans>}
                        fieldKey="metadata"
                        plain
                      />
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        className="h-7 px-2 text-xs text-primary hover:bg-primary/10 hover:text-primary"
                        onClick={() => {
                          const current = metadata ?? [];
                          field.onChange([...current, ['', '']]);
                        }}
                      >
                        <Plus className="mr-1 size-3" />
                        <Trans>Add Tag</Trans>
                      </Button>
                    </div>
                    <MetadataTagRows
                      value={metadata ?? []}
                      onChange={field.onChange}
                    />
                    <FormMessage />
                  </FormItem>
                )}
              />
            </ProcessorFilterField>
          </div>
        </ProcessorDisclosure>
      </div>
    </ProcessorFormRoot>
  );
});
