import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { Link, Settings2 } from 'lucide-react';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { OpenListConnectionCard } from './openlist-connection-card';
import { ProcessorFormRoot } from './processor-form-context';
import {
  ProcessorBentoGrid,
  ProcessorFlagField,
  ProcessorSection,
  ProcessorTextField,
  TimeAnchorField,
} from './processor-form-layout';
import { StrmConfigSchema } from '../processor-schemas';
import { PLACEHOLDER_TOKENS } from '../../constants';

type StrmConfig = z.infer<typeof StrmConfigSchema>;

// Per-file tokens of the link template. Bound into the <Trans> messages as values for the same
// reason as `PLACEHOLDER_TOKENS`: literal `{...}` text inlined into a message renders as empty.
const FILENAME_TOKEN = '{filename}';
const STEM_TOKEN = '{stem}';
const EXT_TOKEN = '{ext}';

export function StrmConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const fieldPath = useProcessorFieldPath<StrmConfig>(pathPrefix);

  return (
    <ProcessorFormRoot
      schema={StrmConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorBentoGrid>
        <ProcessorSection icon={Link} title={<Trans>STRM Files</Trans>}>
          <ProcessorTextField
            control={control}
            name={fieldPath('destination')}
            label={<Trans>Destination Folder</Trans>}
            description={
              <Trans>
                Folder your media server scans for the .strm files. Supports
                placeholders: {PLACEHOLDER_TOKENS} and time tokens like
                %Y-%m-%d.
              </Trans>
            }
            placeholder="/media/strm/{streamer}/%Y-%m-%d"
            className="font-mono text-xs"
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('content')}
            label={<Trans>Link Template</Trans>}
            description={
              <Trans>
                Written into each .strm file, usually the address of the
                uploaded recording. Supports the same placeholders and time
                tokens, plus {FILENAME_TOKEN} (file name), {STEM_TOKEN} (name
                without extension) and {EXT_TOKEN} (extension). Names with
                spaces or special characters are encoded in http(s) links.
              </Trans>
            }
            placeholder="https://media.example.com/recordings/{streamer}/%Y-%m-%d/{filename}"
            className="font-mono text-xs"
          />
          <TimeAnchorField
            control={control}
            name={fieldPath('time_anchor')}
            defaultAnchor="session_start"
            description={
              <Trans>
                Set the upload step to stream start time too, so the link
                matches the upload folder.
              </Trans>
            }
          />
        </ProcessorSection>

        <ProcessorSection
          icon={Settings2}
          iconClassName="text-muted-foreground"
          title={<Trans>Options</Trans>}
        >
          <ProcessorFlagField
            control={control}
            name={fieldPath('copy_companions')}
            title={<Trans>Copy thumbnails and chat files</Trans>}
            description={
              <Trans>
                Copy image, chat (.xml) and subtitle (.ass) files it receives
                into the destination folder.
              </Trans>
            }
          />
        </ProcessorSection>
      </ProcessorBentoGrid>

      <OpenListConnectionCard />
    </ProcessorFormRoot>
  );
}
