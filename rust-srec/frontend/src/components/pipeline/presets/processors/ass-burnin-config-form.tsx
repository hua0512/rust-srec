import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import {
  ProcessorFormShell,
  ProcessorListField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorSelectField,
  ProcessorTextField,
} from './processor-form-layout';
import { AssBurninConfigSchema } from '../processor-schemas';
import {
  EncodingPresetField,
  HwaccelFields,
  VideoCodecField,
  useVideoEncodingForm,
} from './video-encoding-fields';
import { z } from 'zod';
import { Video, Type, Settings, Trash2 } from 'lucide-react';

type AssBurninConfig = z.infer<typeof AssBurninConfigSchema>;

const MATCH_STRATEGIES = [
  { value: 'manifest', label: <Trans>Session pairing (same segment)</Trans> },
  { value: 'stem', label: <Trans>Stem (Filename Match)</Trans> },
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

  return (
    <ProcessorFormShell>
      <div className="space-y-6">
        <ProcessorSection
          icon={Video}
          iconClassName="text-blue-500"
          title={<Trans>Encoding Settings</Trans>}
        >
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <HwaccelFields state={encoding} />
            <VideoCodecField state={encoding} />
            <ProcessorTextField
              control={control}
              name={fieldPath('audio_codec')}
              label={<Trans>Audio Codec</Trans>}
              placeholder="copy"
              className="font-mono text-sm"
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
              className="font-mono text-sm"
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
          title={<Trans>Subtitle Matching</Trans>}
        >
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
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
            <FlagFormField
              fieldName={fieldPath('require_ass')}
              title={<Trans>Require Subtitles</Trans>}
            />
          </div>
        </ProcessorSection>

        <ProcessorSection
          icon={Settings}
          iconClassName="text-slate-500"
          title={<Trans>Advanced Settings</Trans>}
        >
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <ProcessorTextField
              control={control}
              name={fieldPath('ffmpeg_path')}
              label={<Trans>FFmpeg Path</Trans>}
              placeholder="ffmpeg"
              className="font-mono text-sm"
            />
            <ProcessorTextField
              control={control}
              name={fieldPath('fonts_dir')}
              label={<Trans>Fonts Directory</Trans>}
              placeholder="/usr/share/fonts"
              className="font-mono text-sm"
            />
          </div>

          <ProcessorListField
            control={control}
            name={fieldPath('output_options')}
            label={<Trans>Output Options</Trans>}
            description={<Trans>Appended before output filename</Trans>}
            placeholder={i18n._(msg`--flag value`)}
          />

          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <FlagFormField
              fieldName={fieldPath('passthrough_inputs')}
              title={<Trans>Passthrough Inputs</Trans>}
            />
            <FlagFormField
              fieldName={fieldPath('exclude_ass_from_passthrough')}
              title={<Trans>Exclude ASS from Passthrough</Trans>}
            />
          </div>
        </ProcessorSection>

        <ProcessorSection
          icon={Trash2}
          iconClassName="text-red-500"
          title={<Trans>Cleanup</Trans>}
        >
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <FlagFormField
              fieldName={fieldPath('delete_source_videos_on_success')}
              title={<Trans>Delete Source Videos</Trans>}
            />
            <FlagFormField
              fieldName={fieldPath('delete_source_ass_on_success')}
              title={<Trans>Delete Source ASS</Trans>}
            />
          </div>
        </ProcessorSection>
      </div>
    </ProcessorFormShell>
  );
}
