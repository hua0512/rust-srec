import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { Archive, Settings2 } from 'lucide-react';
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
} from './processor-form-layout';
import { CompressionConfigSchema } from '../processor-schemas';

type CompressionConfig = z.infer<typeof CompressionConfigSchema>;

const ARCHIVE_FORMATS = [
  { value: 'zip', label: 'ZIP' },
  { value: 'targz', label: 'TAR.GZ' },
];

export function CompressionConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<CompressionConfig>(pathPrefix);

  return (
    <ProcessorFormRoot
      schema={CompressionConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Archive}
          iconClassName="text-orange-500"
          title={<Trans>Archive Settings</Trans>}
        >
          <ProcessorSelectField
            control={control}
            name={fieldPath('format')}
            label={<Trans>Archive Format</Trans>}
            placeholder={i18n._(msg`Select format`)}
            options={ARCHIVE_FORMATS}
          />
          <ProcessorNumberField
            control={control}
            name={fieldPath('compression_level')}
            label={<Trans>Compression Level</Trans>}
            description={<Trans>0 (None) - 9 (Best)</Trans>}
            min={0}
            max={9}
            step={1}
          />
        </ProcessorSection>

        <ProcessorSection
          icon={Settings2}
          iconClassName="text-muted-foreground"
          title={<Trans>Options</Trans>}
        >
          <ProcessorFlagField
            control={control}
            name={fieldPath('preserve_paths')}
            title={<Trans>Preserve Paths</Trans>}
            description={<Trans>Keep directory structure</Trans>}
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('overwrite')}
            title={<Trans>Overwrite</Trans>}
            description={<Trans>Replace output files</Trans>}
          />
        </ProcessorSection>
      </ProcessorBentoGrid>
    </ProcessorFormRoot>
  );
}
