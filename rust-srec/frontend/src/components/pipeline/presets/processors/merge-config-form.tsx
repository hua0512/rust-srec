import { useMemo } from 'react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { useWatch } from 'react-hook-form';
import { z } from 'zod';
import { Combine, Settings2, Sliders } from 'lucide-react';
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
  ProcessorTextField,
  type DisclosureSummaryChip,
} from './processor-form-layout';
import { MergeConfigSchema } from '../processor-schemas';

type MergeConfig = z.infer<typeof MergeConfigSchema>;

const STREAMER_TOKEN = '{streamer}';
const TITLE_TOKEN = '{title}';

const EXTRA_ARGS_FIELDS: ReadonlyArray<keyof MergeConfig> = ['extra_args'];

export function MergeConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<MergeConfig>(pathPrefix);

  const [format, extraArgs, mergeChat] = useWatch({
    control,
    name: [
      fieldPath('format'),
      fieldPath('extra_args'),
      fieldPath('merge_chat'),
    ],
  }) as [string | undefined, string[] | undefined, boolean | undefined];
  const mergesChat = mergeChat ?? true;

  // The backend adds `-movflags +faststart` only for MP4-family containers;
  // for other formats the switch shows off and is locked while keeping its value.
  const trimmedFormat = typeof format === 'string' ? format.trim() : '';
  const faststartSupported =
    !trimmedFormat ||
    ['mp4', 'mov', 'm4v'].includes(trimmedFormat.toLowerCase());

  const extraArgsSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const count = Array.isArray(extraArgs) ? extraArgs.length : 0;
    return [
      count > 0
        ? { label: i18n._(msg`${count} custom flags`), modified: true }
        : { label: i18n._(msg`None`) },
    ];
  }, [i18n, extraArgs]);

  return (
    <ProcessorFormRoot
      schema={MergeConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Combine}
          iconClassName="text-violet-500"
          title={<Trans>Output Settings</Trans>}
        >
          <ProcessorTextField
            control={control}
            name={fieldPath('format')}
            label={<Trans>Output Format</Trans>}
            description={
              <Trans>
                Leave empty to keep the first video part's container format.
              </Trans>
            }
            placeholder="mp4"
            className="font-mono text-xs"
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('output_path')}
            label={<Trans>Output Path (Optional)</Trans>}
            // Tokens are bound values: literal `{...}` inlined into a Lingui message becomes
            // an unbound ICU placeholder and renders as an empty string.
            description={
              <Trans>
                Custom output file template (supports {STREAMER_TOKEN},{' '}
                {TITLE_TOKEN}, %Y%m%d). Defaults to *_merged next to the first
                part.
              </Trans>
            }
            placeholder={i18n._(msg`Leave empty for automatic naming`)}
            className="font-mono text-xs"
          />
        </ProcessorSection>

        <ProcessorSection
          icon={Settings2}
          iconClassName="text-muted-foreground"
          title={<Trans>Options</Trans>}
        >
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
            name={fieldPath('merge_chat')}
            title={<Trans>Merge Chat Files</Trans>}
            description={
              <Trans>
                Also join the parts' chat and gifts into one XML file with the
                times of the merged video
              </Trans>
            }
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('passthrough_non_video')}
            title={<Trans>Pass Non-Video Files On</Trans>}
            description={
              <Trans>
                Forward companion chat, subtitle, and thumbnail files to later
                steps
              </Trans>
            }
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('remove_input_on_success')}
            danger
            title={<Trans>Remove Input on Success</Trans>}
            description={
              <Trans>
                Delete the merged source video parts after the merged video is
                written
              </Trans>
            }
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('delete_source_xml_on_success')}
            danger
            disabled={!mergesChat}
            checked={(val) => mergesChat && Boolean(val)}
            title={<Trans>Delete Merged Chat Files</Trans>}
            description={
              <Trans>
                Delete the parts' chat files once the merged one has all of
                their content
              </Trans>
            }
          />
        </ProcessorSection>
      </ProcessorBentoGrid>

      <ProcessorDisclosure<MergeConfig>
        id="merge-extra-args"
        icon={Sliders}
        iconClassName="text-amber-500"
        title={<Trans>Custom Flags</Trans>}
        summary={extraArgsSummary}
        fields={EXTRA_ARGS_FIELDS}
        control={control}
        fieldPath={fieldPath}
      >
        <ProcessorListField
          control={control}
          name={fieldPath('extra_args')}
          label={<Trans>Extra Arguments</Trans>}
          description={
            <Trans>
              Additional FFmpeg arguments appended before the output.
            </Trans>
          }
          placeholder={i18n._(msg`Add extra argument`)}
        />
      </ProcessorDisclosure>
    </ProcessorFormRoot>
  );
}
