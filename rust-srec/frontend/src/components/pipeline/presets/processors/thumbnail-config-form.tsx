import { useWatch } from 'react-hook-form';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { Camera } from 'lucide-react';
import { InputWithUnit } from '@/components/ui/input-with-unit';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { CONFIG_DESCRIPTION } from '@/components/config/shared/config-field';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { ProcessorFormRoot } from './processor-form-context';
import {
  ProcessorFieldLabel,
  ProcessorFlagField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorTextField,
} from './processor-form-layout';
import { ThumbnailConfigSchema } from '../processor-schemas';

type ThumbnailConfig = z.infer<typeof ThumbnailConfigSchema>;

export function ThumbnailConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const fieldPath = useProcessorFieldPath<ThumbnailConfig>(pathPrefix);
  const preserveResolution = useWatch({
    control,
    name: fieldPath('preserve_resolution'),
  });

  return (
    <ProcessorFormRoot
      schema={ThumbnailConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorSection
        icon={Camera}
        iconClassName="text-indigo-500"
        title={<Trans>Capture Settings</Trans>}
      >
        <ProcessorFlagField
          control={control}
          name={fieldPath('preserve_resolution')}
          title={<Trans>Native resolution</Trans>}
          description={
            <Trans>
              Keep the original frame size instead of scaling to a width
            </Trans>
          }
        />

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <FormField
            control={control}
            name={fieldPath('timestamp_secs')}
            render={({ field }) => (
              <FormItem className="gap-1.5">
                <ProcessorFieldLabel
                  label={<Trans>Timestamp</Trans>}
                  fieldKey="timestamp_secs"
                />
                <FormControl>
                  <InputWithUnit
                    unitType="duration"
                    min={0}
                    step={1}
                    value={field.value}
                    onChange={(val) => field.onChange(val ?? 0)}
                    className="bg-background/80"
                  />
                </FormControl>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>Time offset to take screenshot from</Trans>
                </FormDescription>
                <FormMessage />
              </FormItem>
            )}
          />

          <ProcessorNumberField
            control={control}
            name={fieldPath('width')}
            label={<Trans>Width</Trans>}
            description={
              preserveResolution ? (
                <Trans>Not used at native resolution</Trans>
              ) : (
                <Trans>Width in pixels (keeps aspect ratio)</Trans>
              )
            }
            min={1}
            step={1}
            placeholder="320"
          />

          <ProcessorNumberField
            control={control}
            name={fieldPath('quality')}
            label={<Trans>Quality (qscale)</Trans>}
            description={<Trans>1 (best) - 31 (worst)</Trans>}
            min={1}
            max={31}
            step={1}
            placeholder="2"
          />
        </div>

        <ProcessorTextField
          control={control}
          name={fieldPath('filename_suffix')}
          label={<Trans>File name suffix (Optional)</Trans>}
          description={
            <Trans>
              Added after the video's name. Give each thumbnail step its own
              when you make several from one video.
            </Trans>
          }
          placeholder="_60s"
        />
      </ProcessorSection>
    </ProcessorFormRoot>
  );
}
