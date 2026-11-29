import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { useWatch } from 'react-hook-form';
import { z } from 'zod';
import { Combine, Settings2, Sliders } from 'lucide-react';
import { cn } from '@/lib/utils';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
} from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { SETTING_ROW_CLASS } from '@/components/ui/switch-card';
import { FlagFormField } from '@/components/ui/flag-form-field';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import {
  ProcessorFormShell,
  ProcessorListField,
  ProcessorSection,
  ProcessorTextField,
} from './processor-form-layout';
import { MergeConfigSchema } from '../processor-schemas';

type MergeConfig = z.infer<typeof MergeConfigSchema>;

const STREAMER_TOKEN = '{streamer}';
const TITLE_TOKEN = '{title}';

export function MergeConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<MergeConfig>(pathPrefix);

  const format = useWatch({
    control,
    name: fieldPath('format'),
  });

  // The backend adds `-movflags +faststart` only for MP4-family containers;
  // for other formats the switch shows off and is locked while keeping its value.
  const trimmedFormat = typeof format === 'string' ? format.trim() : '';
  const faststartSupported =
    !trimmedFormat ||
    ['mp4', 'mov', 'm4v'].includes(trimmedFormat.toLowerCase());

  return (
    <ProcessorFormShell>
      <div className="space-y-6">
        <ProcessorSection
          icon={Combine}
          iconClassName="text-violet-500"
          title={<Trans>Output Settings</Trans>}
        >
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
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
              className="font-mono text-sm"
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
              className="font-mono text-sm"
            />
          </div>
        </ProcessorSection>

        <ProcessorSection
          icon={Settings2}
          iconClassName="text-gray-500"
          title={<Trans>Options</Trans>}
        >
          <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
            <FormField
              control={control}
              name={fieldPath('faststart')}
              render={({ field }) => (
                <FormItem
                  className={cn(
                    SETTING_ROW_CLASS,
                    !faststartSupported && 'opacity-50',
                  )}
                >
                  <div className="min-w-0 space-y-1">
                    <FormLabel>
                      <Trans>Web Optimize</Trans>
                    </FormLabel>
                    <FormDescription className="text-xs leading-relaxed">
                      <Trans>
                        Use <code>-movflags +faststart</code>
                      </Trans>
                      {!faststartSupported && (
                        <span className="block text-destructive/70 mt-1">
                          <Trans>Only supported for MP4/MOV/M4V</Trans>
                        </span>
                      )}
                    </FormDescription>
                  </div>
                  <FormControl>
                    <Switch
                      className="shrink-0"
                      checked={faststartSupported && field.value}
                      onCheckedChange={field.onChange}
                      disabled={!faststartSupported}
                    />
                  </FormControl>
                </FormItem>
              )}
            />
            <FlagFormField
              fieldName={fieldPath('overwrite')}
              title={<Trans>Overwrite Files</Trans>}
              description={<Trans>Force overwrite if output exists</Trans>}
            />
            <FlagFormField
              fieldName={fieldPath('passthrough_non_video')}
              title={<Trans>Pass Non-Video Files On</Trans>}
              description={
                <Trans>
                  Forward companion chat, subtitle, and thumbnail files to later
                  steps
                </Trans>
              }
            />
            <FlagFormField
              fieldName={fieldPath('remove_input_on_success')}
              title={<Trans>Remove Input on Success</Trans>}
              description={
                <Trans>
                  Delete the merged source video parts after the merged video is
                  written
                </Trans>
              }
            />
          </div>
        </ProcessorSection>

        <ProcessorSection
          icon={Sliders}
          iconClassName="text-amber-500"
          title={<Trans>Custom Flags</Trans>}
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
        </ProcessorSection>
      </div>
    </ProcessorFormShell>
  );
}
