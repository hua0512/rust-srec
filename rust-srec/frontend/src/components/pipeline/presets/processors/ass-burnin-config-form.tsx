import { useMemo } from 'react';
import { useWatch } from 'react-hook-form';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { Settings, Type, Video } from 'lucide-react';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import {
  ProcessorFormRoot,
  ProcessorOptionsToolbar,
} from './processor-form-context';
import {
  ProcessorBentoGrid,
  ProcessorDisclosure,
  ProcessorFlagField,
  ProcessorListField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorSelectField,
  ProcessorTextField,
  type DisclosureSummaryChip,
} from './processor-form-layout';
import { AssBurninConfigSchema } from '../processor-schemas';
import {
  EncodingPresetField,
  HwaccelFields,
  VideoCodecField,
  useVideoEncodingForm,
} from './video-encoding-fields';

type AssBurninConfig = z.infer<typeof AssBurninConfigSchema>;

const MATCH_STRATEGIES = [
  { value: 'manifest', label: <Trans>Recording pairing (same segment)</Trans> },
  { value: 'stem', label: <Trans>Stem (Filename Match)</Trans> },
];

const ENCODING_FIELDS: ReadonlyArray<keyof AssBurninConfig> = [
  'hwaccel',
  'hwaccel_device',
  'video_codec',
  'audio_codec',
  'crf',
  'video_bitrate',
  'preset',
];

const MATCHING_CLEANUP_FIELDS: ReadonlyArray<keyof AssBurninConfig> = [
  'match_strategy',
  'require_ass',
  'delete_source_videos_on_success',
  'delete_source_ass_on_success',
];

const ADVANCED_FIELDS: ReadonlyArray<keyof AssBurninConfig> = [
  'ffmpeg_path',
  'fonts_dir',
  'output_options',
  'passthrough_inputs',
  'exclude_ass_from_passthrough',
];

export function AssBurninConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<AssBurninConfig>(pathPrefix);

  const encoding = useVideoEncodingForm({
    control,
    mode: 'burnin',
    paths: {
      hwaccel: fieldPath('hwaccel'),
      hwaccelDevice: fieldPath('hwaccel_device'),
      videoCodec: fieldPath('video_codec'),
      preset: fieldPath('preset'),
      crf: fieldPath('crf'),
    },
  });

  const { qualitySpec } = encoding;

  const [ffmpegPath, fontsDir, outputOptions, passthroughInputs, excludeAss] =
    useWatch({
      control,
      name: [
        fieldPath('ffmpeg_path'),
        fieldPath('fonts_dir'),
        fieldPath('output_options'),
        fieldPath('passthrough_inputs'),
        fieldPath('exclude_ass_from_passthrough'),
      ],
    }) as [
      string | undefined,
      string | undefined,
      string[] | undefined,
      boolean | undefined,
      boolean | undefined,
    ];

  const advancedSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (ffmpegPath?.trim()) {
      chips.push({ label: ffmpegPath.trim(), modified: true });
    }
    if (fontsDir?.trim()) {
      chips.push({ label: i18n._(msg`Custom fonts dir`), modified: true });
    }
    const count = Array.isArray(outputOptions) ? outputOptions.length : 0;
    if (count > 0) {
      chips.push({ label: i18n._(msg`${count} custom flags`), modified: true });
    }
    if (passthroughInputs === false || excludeAss) {
      chips.push({ label: i18n._(msg`Custom passthrough`), modified: true });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`Defaults`) });
    }
    return chips;
  }, [
    i18n,
    ffmpegPath,
    fontsDir,
    outputOptions,
    passthroughInputs,
    excludeAss,
  ]);

  return (
    <ProcessorFormRoot
      schema={AssBurninConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorOptionsToolbar />

      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Video}
          iconClassName="text-blue-500"
          title={<Trans>Encoding Settings</Trans>}
          fields={ENCODING_FIELDS}
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <HwaccelFields state={encoding} />
            <VideoCodecField state={encoding} />
            <ProcessorTextField
              control={control}
              name={fieldPath('audio_codec')}
              label={<Trans>Audio Codec</Trans>}
              placeholder="copy"
              className="font-mono text-xs"
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('crf')}
              label={`${i18n._(qualitySpec.label)} (${qualitySpec.min}-${qualitySpec.max})`}
              description={i18n._(qualitySpec.description)}
              min={qualitySpec.min}
              max={qualitySpec.max}
              step={1}
              placeholder={String(qualitySpec.defaultValue)}
            />
            <ProcessorTextField
              control={control}
              name={fieldPath('video_bitrate')}
              label={<Trans>Video Bitrate</Trans>}
              placeholder={i18n._(msg`e.g. 5000k`)}
              className="font-mono text-xs"
            />
            <EncodingPresetField
              state={encoding}
              label={<Trans>Encoder Preset</Trans>}
              placeholder="veryfast"
            />
          </div>
        </ProcessorSection>

        <ProcessorSection
          icon={Type}
          iconClassName="text-indigo-500"
          title={<Trans>Subtitle Matching & Cleanup</Trans>}
          fields={MATCHING_CLEANUP_FIELDS}
        >
          <ProcessorSelectField
            control={control}
            name={fieldPath('match_strategy')}
            label={<Trans>Match Strategy</Trans>}
            placeholder={i18n._(msg`Select strategy`)}
            description={
              <Trans>How to pair video files with .ass subtitles</Trans>
            }
            options={MATCH_STRATEGIES}
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('require_ass')}
            title={<Trans>Require Subtitles</Trans>}
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('delete_source_videos_on_success')}
            danger
            title={<Trans>Delete Source Videos</Trans>}
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('delete_source_ass_on_success')}
            danger
            title={<Trans>Delete Source ASS</Trans>}
          />
        </ProcessorSection>
      </ProcessorBentoGrid>

      <ProcessorDisclosure<AssBurninConfig>
        id="ass-burnin-advanced"
        icon={Settings}
        iconClassName="text-slate-500"
        title={<Trans>Advanced Settings</Trans>}
        summary={advancedSummary}
        fields={ADVANCED_FIELDS}
        control={control}
        fieldPath={fieldPath}
      >
        <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-4">
          <ProcessorTextField
            control={control}
            name={fieldPath('ffmpeg_path')}
            label={<Trans>FFmpeg Path</Trans>}
            placeholder="ffmpeg"
            className="font-mono text-xs"
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('fonts_dir')}
            label={<Trans>Fonts Directory</Trans>}
            placeholder="/usr/share/fonts"
            className="font-mono text-xs"
          />
        </div>

        <ProcessorListField
          control={control}
          name={fieldPath('output_options')}
          label={<Trans>Output Options</Trans>}
          description={<Trans>Appended before output filename</Trans>}
          placeholder={i18n._(msg`--flag value`)}
        />

        <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-3">
          <ProcessorFlagField
            control={control}
            name={fieldPath('passthrough_inputs')}
            title={<Trans>Passthrough Inputs</Trans>}
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('exclude_ass_from_passthrough')}
            title={<Trans>Exclude ASS from Passthrough</Trans>}
          />
        </div>
      </ProcessorDisclosure>
    </ProcessorFormRoot>
  );
}
