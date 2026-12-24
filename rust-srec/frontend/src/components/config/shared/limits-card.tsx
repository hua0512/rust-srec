import {
  FormControl,
  FormDescription,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { InheritableFormField } from '@/components/ui/inheritable-form-field';
import { SettingsCard } from '../settings-card';
import { Trans } from '@lingui/react/macro';
import { Shield } from 'lucide-react';
import type { FieldValues, UseFormReturn } from 'react-hook-form';
import { InputWithUnit } from '@/components/ui/input-with-unit';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  ConfigFieldLabel,
} from './config-field';
import { configPath } from './form-path';
import { genericMemo } from '@/lib/generic-component';

interface LimitsCardProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  basePath?: string;
}

function LimitsCardImpl<TFieldValues extends FieldValues>({
  form,
  basePath,
}: LimitsCardProps<TFieldValues>) {
  const { i18n } = useLingui();
  return (
    <SettingsCard
      title={<Trans>Limits & Validation</Trans>}
      description={<Trans>Set constraints on downloads.</Trans>}
      icon={Shield}
      iconColor="text-red-600 dark:text-red-400"
      iconBgColor="bg-red-500/10"
      contentClassName="grid grid-cols-1 gap-6 @sm:grid-cols-2 @2xl:grid-cols-3"
    >
      <InheritableFormField
        control={form.control}
        name={configPath<TFieldValues>(basePath, 'max_download_duration_secs')}
        render={({ field }) => (
          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Max Duration</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <InputWithUnit
                value={field.value ?? null}
                onChange={field.onChange}
                unitType="whole-seconds"
                placeholder={i18n._(msg`Global Default`)}
                className={CONFIG_INPUT}
              />
            </FormControl>
            <FormDescription className={CONFIG_DESCRIPTION}>
              <Trans>Split after duration.</Trans>
            </FormDescription>
            <FormMessage />
          </FormItem>
        )}
      />
      <InheritableFormField
        control={form.control}
        name={configPath<TFieldValues>(basePath, 'min_segment_size_bytes')}
        render={({ field }) => (
          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Min Segment Size</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <InputWithUnit
                value={field.value ?? null}
                onChange={field.onChange}
                unitType="size"
                placeholder={i18n._(msg`Global Default`)}
                className={CONFIG_INPUT}
              />
            </FormControl>
            <FormDescription className={CONFIG_DESCRIPTION}>
              <Trans>
                Smaller files are deleted unless they end because the resolution
                or codec changed.
              </Trans>
            </FormDescription>
            <FormMessage />
          </FormItem>
        )}
      />
      <InheritableFormField
        control={form.control}
        name={configPath<TFieldValues>(basePath, 'max_part_size_bytes')}
        render={({ field }) => (
          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Max Part Size</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <InputWithUnit
                value={field.value ?? null}
                onChange={field.onChange}
                unitType="size"
                placeholder={i18n._(msg`Global Default`)}
                className={CONFIG_INPUT}
              />
            </FormControl>
            <FormDescription className={CONFIG_DESCRIPTION}>
              <Trans>Split after size.</Trans>
            </FormDescription>
            <FormMessage />
          </FormItem>
        )}
      />
    </SettingsCard>
  );
}

export const LimitsCard = genericMemo(LimitsCardImpl, 'LimitsCard');
