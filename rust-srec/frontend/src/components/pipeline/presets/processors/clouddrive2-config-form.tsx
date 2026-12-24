import { z } from 'zod';
import { Cloud, CloudUpload, Info } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { CloudDrive2ConfigSchema } from '../processor-schemas';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { FieldHint } from './field-hint';
import { PLACEHOLDER_TOKENS } from '../../constants';
import { CloudDrive2ConnectionCard } from './clouddrive2-connection-card';
import {
  ProcessorFormRoot,
  ProcessorOptionsToolbar,
} from './processor-form-context';
import {
  ProcessorBentoGrid,
  ProcessorFlagField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorTextField,
  TimeAnchorField,
} from './processor-form-layout';

type CloudDrive2Config = z.infer<typeof CloudDrive2ConfigSchema>;

// Kept out of the message catalogue: Lingui would read `{streamer}` as a
// message argument and render it empty.
const DESTINATION_PLACEHOLDER = '/115/Recordings/{streamer}/%Y-%m';

const DESTINATION_FIELDS: ReadonlyArray<keyof CloudDrive2Config> = [
  'destination_root',
  'time_anchor',
];

const BEHAVIOR_FIELDS: ReadonlyArray<keyof CloudDrive2Config> = [
  'max_retries',
  'remove_source_after_upload',
];

export function CloudDrive2ConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<CloudDrive2Config>(pathPrefix);

  return (
    <ProcessorFormRoot
      schema={CloudDrive2ConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <CloudDrive2ConnectionCard />

      <ProcessorOptionsToolbar />

      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Cloud}
          title={<Trans>Destination</Trans>}
          fields={DESTINATION_FIELDS}
        >
          <ProcessorTextField
            control={control}
            name={fieldPath('destination_root')}
            label={<Trans>Destination Folder</Trans>}
            hint={
              <FieldHint label={i18n._(msg`Destination Folder help`)}>
                <p>
                  <Trans>
                    Supports placeholders: {PLACEHOLDER_TOKENS} and time tokens
                    like %Y/%m/%d.
                  </Trans>
                </p>
                <p>
                  <Trans>
                    The folders below the drive are created during upload; the
                    drive itself is never created.
                  </Trans>
                </p>
              </FieldHint>
            }
            description={
              <Trans>
                Starts with the name of a drive as CloudDrive2 lists it, such as
                /115/Recordings. That drive must already be added in
                CloudDrive2.
              </Trans>
            }
            placeholder={DESTINATION_PLACEHOLDER}
            className="font-mono text-xs"
          />
          <TimeAnchorField
            control={control}
            name={fieldPath('time_anchor')}
            description={
              <Trans>
                Use stream start time to keep a midnight-crossing stream in one
                dated folder and group all segments of a recording together.
              </Trans>
            }
          />
        </ProcessorSection>

        <ProcessorSection
          icon={CloudUpload}
          title={<Trans>Upload Behavior</Trans>}
          fields={BEHAVIOR_FIELDS}
        >
          <ProcessorNumberField
            control={control}
            name={fieldPath('max_retries')}
            label={<Trans>Max Attempts</Trans>}
            hint={
              <FieldHint label={i18n._(msg`Max Attempts help`)}>
                <p>
                  <Trans>
                    Upload attempts per job before failing. Retries only re-send
                    files without a confirmed result. Ignored when the workflow
                    step sets Attempts above 1.
                  </Trans>
                </p>
              </FieldHint>
            }
            min={1}
            max={10}
            step={1}
            placeholder="3"
            containerClassName="max-w-[160px]"
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('remove_source_after_upload')}
            danger
            title={<Trans>Delete local files after upload</Trans>}
            description={
              <Trans>
                Removes each local file once CloudDrive2 confirms its upload.
                Skipped files stay on this disk. Keep this off unless
                CloudDrive2 is the final destination.
              </Trans>
            }
          />
          <div className="flex items-start gap-1.5 rounded-lg border border-border/50 bg-muted/25 px-3 py-2.5 text-xs text-muted-foreground">
            <Info className="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
            <p>
              <Trans>
                Files already in the destination folder are never replaced: a
                file with the same name and size is skipped, and one with the
                same name but a different size fails. Only one CloudDrive2
                upload runs at a time; other CloudDrive2 jobs wait their turn.
              </Trans>
            </p>
          </div>
        </ProcessorSection>
      </ProcessorBentoGrid>
    </ProcessorFormRoot>
  );
}
