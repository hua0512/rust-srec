import { useMemo } from 'react';
import { useWatch } from 'react-hook-form';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { Copy, Settings2, Terminal } from 'lucide-react';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { ProcessorFormRoot } from './processor-form-context';
import {
  ProcessorBentoGrid,
  ProcessorDisclosure,
  ProcessorFlagField,
  ProcessorListField,
  ProcessorSection,
  ProcessorSelectField,
  ProcessorTextField,
  TimeAnchorField,
  type DisclosureSummaryChip,
} from './processor-form-layout';
import { CopyMoveConfigSchema } from '../processor-schemas';
import { PLACEHOLDER_TOKENS } from '../../constants';

type CopyMoveConfig = z.infer<typeof CopyMoveConfigSchema>;

const OPERATIONS = [
  { value: 'copy', label: <Trans>Copy Files</Trans> },
  { value: 'move', label: <Trans>Move Files</Trans> },
];

const EXCLUDE_FIELDS: ReadonlyArray<keyof CopyMoveConfig> = [
  'exclude_patterns',
];

export function CopyMoveConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<CopyMoveConfig>(pathPrefix);
  const excludePatterns = useWatch({
    control,
    name: fieldPath('exclude_patterns'),
  }) as string[] | undefined;

  const excludeSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const count = Array.isArray(excludePatterns) ? excludePatterns.length : 0;
    return [
      count > 0
        ? { label: i18n._(msg`${count} patterns`), modified: true }
        : { label: i18n._(msg`None`) },
    ];
  }, [i18n, excludePatterns]);

  return (
    <ProcessorFormRoot
      schema={CopyMoveConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Copy}
          iconClassName="text-blue-500"
          title={<Trans>Operation</Trans>}
        >
          <ProcessorSelectField
            control={control}
            name={fieldPath('operation')}
            label={<Trans>Operation Type</Trans>}
            placeholder={i18n._(msg`Select operation`)}
            options={OPERATIONS}
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('destination')}
            label={<Trans>Destination Directory</Trans>}
            description={
              <Trans>
                Supports placeholders: {PLACEHOLDER_TOKENS} and time tokens like
                %Y/%m/%d.
              </Trans>
            }
            placeholder="/path/to/destination/{platform}/{streamer}/%Y-%m-%d"
            className="font-mono text-xs"
          />
          <TimeAnchorField
            control={control}
            name={fieldPath('time_anchor')}
            executionTime
            description={
              <Trans>
                Use stream start time to keep a midnight-crossing stream in one
                dated folder. Execution time preserves the existing copy/move
                behavior.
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
            name={fieldPath('create_dirs')}
            title={<Trans>Create Directories</Trans>}
            description={<Trans>Create missing folders</Trans>}
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('verify_integrity')}
            title={<Trans>Verify Integrity</Trans>}
            description={<Trans>Check size after copy</Trans>}
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('overwrite')}
            title={<Trans>Overwrite Existing</Trans>}
            description={<Trans>Replace destination files if they exist</Trans>}
          />
        </ProcessorSection>
      </ProcessorBentoGrid>

      <ProcessorDisclosure<CopyMoveConfig>
        id="copy-move-exclude"
        icon={Terminal}
        iconClassName="text-orange-500"
        title={<Trans>Exclude Patterns</Trans>}
        summary={excludeSummary}
        fields={EXCLUDE_FIELDS}
        control={control}
        fieldPath={fieldPath}
      >
        <ProcessorListField
          control={control}
          name={fieldPath('exclude_patterns')}
          description={
            <Trans>
              Regex patterns to exclude files. Matched against full path and
              filename.
            </Trans>
          }
          placeholder={i18n._(msg`Add exclude regex pattern`)}
        />
      </ProcessorDisclosure>
    </ProcessorFormRoot>
  );
}
