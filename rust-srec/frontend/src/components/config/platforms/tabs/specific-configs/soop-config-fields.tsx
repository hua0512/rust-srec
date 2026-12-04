import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Lock, Scissors } from 'lucide-react';
import { SplitOnTitleChangeField } from '@/components/config/shared/split-on-title-change-field';
import {
  ConfigFieldLabel,
  ConfigSectionHeading,
  CONFIG_DESCRIPTION,
} from '@/components/config/shared/config-field';
import { configPath } from '@/components/config/shared/form-path';

interface SoopConfigFieldsProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  /** Path to the object holding this platform's options. */
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
}

export function SoopConfigFields<TFieldValues extends FieldValues>({
  form,
  fieldName,
  inherited = false,
}: SoopConfigFieldsProps<TFieldValues>) {
  const { i18n } = useLingui();
  return (
    <div className="space-y-12">
      <section className="space-y-6">
        <ConfigSectionHeading icon={Lock} accent="emerald">
          <Trans>Protection Settings</Trans>
        </ConfigSectionHeading>

        <FormField
          control={form.control}
          name={configPath<TFieldValues>(fieldName, 'stream_password')}
          render={({ field }) => (
            <FormItem className="space-y-4 max-w-xl">
              <ConfigFieldLabel accent="emerald">
                <Trans>Stream Password</Trans>
              </ConfigFieldLabel>
              <FormControl>
                <Input
                  type="password"
                  autoComplete="new-password"
                  {...field}
                  value={field.value ?? ''}
                  onChange={(e) =>
                    field.onChange(
                      e.target.value || (inherited ? null : undefined),
                    )
                  }
                  className="bg-background/50 h-10 rounded-xl border-border/50 focus:bg-background transition-all font-mono text-xs shadow-sm"
                  placeholder={i18n._(msg`Password...`)}
                />
              </FormControl>
              <FormDescription className={CONFIG_DESCRIPTION}>
                <Trans>
                  Default password for password-protected rooms (can be
                  overridden per-streamer with ?pwd= in the URL).
                </Trans>
              </FormDescription>
            </FormItem>
          )}
        />
      </section>

      <section className="space-y-6">
        <ConfigSectionHeading icon={Scissors} accent="emerald">
          <Trans>Recording</Trans>
        </ConfigSectionHeading>

        <SplitOnTitleChangeField
          name={configPath<TFieldValues>(fieldName, 'split_on_title_change')}
          inherited={inherited}
        />
      </section>
    </div>
  );
}
