import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { RefreshCw } from 'lucide-react';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { ProcessorFormRoot } from './processor-form-context';
import {
  ProcessorNumberField,
  ProcessorSection,
} from './processor-form-layout';
import { DeleteConfigSchema } from '../processor-schemas';

type DeleteConfig = z.infer<typeof DeleteConfigSchema>;

export function DeleteConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const fieldPath = useProcessorFieldPath<DeleteConfig>(pathPrefix);

  return (
    <ProcessorFormRoot
      schema={DeleteConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorSection
        icon={RefreshCw}
        iconClassName="text-red-500"
        title={<Trans>Retry Policy</Trans>}
      >
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <ProcessorNumberField
            control={control}
            name={fieldPath('max_retries')}
            label={<Trans>Max Retries</Trans>}
            description={<Trans>Retries for locked files</Trans>}
            min={0}
            step={1}
            placeholder="3"
          />
          <ProcessorNumberField
            control={control}
            name={fieldPath('retry_delay_ms')}
            label={<Trans>Retry Delay (ms)</Trans>}
            description={<Trans>Base delay between retries</Trans>}
            min={0}
            step={100}
            placeholder="100"
          />
        </div>
      </ProcessorSection>
    </ProcessorFormRoot>
  );
}
