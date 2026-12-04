import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { AudioWaveform, Music } from 'lucide-react';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { ProcessorFormRoot } from './processor-form-context';
import {
  ProcessorBentoGrid,
  ProcessorFlagField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorSelectField,
  ProcessorTextField,
} from './processor-form-layout';
import { AudioExtractConfigSchema } from '../processor-schemas';

type AudioExtractConfig = z.infer<typeof AudioExtractConfigSchema>;

const AUDIO_FORMATS = [
  { value: 'mp3', label: 'MP3' },
  { value: 'aac', label: 'AAC' },
  { value: 'flac', label: 'FLAC' },
  { value: 'opus', label: 'Opus' },
];

export function AudioExtractConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<AudioExtractConfig>(pathPrefix);

  return (
    <ProcessorFormRoot
      schema={AudioExtractConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Music}
          iconClassName="text-pink-500"
          title={<Trans>Output Settings</Trans>}
        >
          <ProcessorSelectField
            control={control}
            name={fieldPath('format')}
            label={<Trans>Format</Trans>}
            placeholder={i18n._(msg`Copy (Stream Copy)`)}
            description={<Trans>Leave empty for stream copy</Trans>}
            options={AUDIO_FORMATS}
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('bitrate')}
            label={<Trans>Bitrate</Trans>}
            description={<Trans>e.g. 128k, 320k</Trans>}
            placeholder="128k"
            className="font-mono text-xs"
          />
        </ProcessorSection>

        <ProcessorSection
          icon={AudioWaveform}
          iconClassName="text-indigo-500"
          title={<Trans>Audio Properties</Trans>}
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <ProcessorNumberField
              control={control}
              name={fieldPath('sample_rate')}
              label={<Trans>Sample Rate (Hz)</Trans>}
              step={1}
              placeholder="44100"
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('channels')}
              label={<Trans>Channels</Trans>}
              min={1}
              max={8}
              step={1}
              placeholder="2"
            />
          </div>
          <ProcessorFlagField
            control={control}
            name={fieldPath('overwrite')}
            title={<Trans>Overwrite Files</Trans>}
            description={
              <Trans>Replace output files if they already exist</Trans>
            }
          />
        </ProcessorSection>
      </ProcessorBentoGrid>
    </ProcessorFormRoot>
  );
}
