import type { ReactNode } from 'react';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { Switch } from '@/components/ui/switch';
import { SETTING_ROW_CLASS } from '@/components/ui/switch-card';
import { Trans } from '@lingui/react/macro';
import { ChartColumn } from 'lucide-react';
import type { FieldValues, UseFormReturn } from 'react-hook-form';
import { SettingsCard } from '../settings-card';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  ConfigFieldLabel,
} from './config-field';
import { configPath } from './form-path';
import { genericMemo } from '@/lib/generic-component';

interface DanmuStatisticsCardProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  basePath?: string;
}

/**
 * Per-session danmu statistics settings.
 *
 * A layer either states the whole object or inherits it, so an empty numeric
 * input leaves that field to the backend's default rather than writing a zero.
 * Values are clamped server-side, which is why the hints give ranges rather than
 * the inputs enforcing them.
 */
function DanmuStatisticsCardImpl<TFieldValues extends FieldValues>({
  form,
  basePath,
}: DanmuStatisticsCardProps<TFieldValues>) {
  const path = (field: string) =>
    configPath<TFieldValues>(basePath, `danmu_statistics.${field}`);

  const numberField = (
    field: string,
    label: ReactNode,
    description: ReactNode,
    placeholder: string,
    min = 1,
  ) => (
    <FormField
      control={form.control}
      name={path(field)}
      render={({ field: formField }) => (
        <FormItem className="space-y-2">
          <ConfigFieldLabel>{label}</ConfigFieldLabel>
          <FormControl>
            <Input
              type="number"
              min={min}
              className={CONFIG_INPUT}
              placeholder={placeholder}
              value={formField.value ?? ''}
              onChange={(event) =>
                formField.onChange(
                  event.target.value === ''
                    ? undefined
                    : Number(event.target.value),
                )
              }
            />
          </FormControl>
          <FormDescription className={CONFIG_DESCRIPTION}>
            {description}
          </FormDescription>
          <FormMessage />
        </FormItem>
      )}
    />
  );

  return (
    <SettingsCard
      title={<Trans>Danmu Statistics</Trans>}
      description={
        <Trans>How chat activity is summarised on the session page.</Trans>
      }
      icon={ChartColumn}
      iconColor="text-blue-600 dark:text-blue-400"
      iconBgColor="bg-blue-500/10"
    >
      <div className="space-y-5">
        <FormField
          control={form.control}
          name={path('enabled')}
          render={({ field }) => (
            <FormItem className={SETTING_ROW_CLASS}>
              <div className="min-w-0 space-y-1">
                <ConfigFieldLabel>
                  <Trans>Collect statistics</Trans>
                </ConfigFieldLabel>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>
                    Chat files are still recorded when this is off; only the
                    per-session summary, which stores viewer names, is skipped.
                  </Trans>
                </FormDescription>
              </div>
              <FormControl>
                <Switch
                  className="shrink-0"
                  checked={field.value ?? true}
                  onCheckedChange={field.onChange}
                />
              </FormControl>
            </FormItem>
          )}
        />

        <div className="grid grid-cols-1 @md:grid-cols-2 gap-5">
          {numberField(
            'max_highlights',
            <Trans>Highlights to keep</Trans>,
            <Trans>
              Peak chat and gift moments detected per session. 0–50; set to 0 to
              disable highlight detection.
            </Trans>,
            '12',
            0,
          )}
          {numberField(
            'top_phrases',
            <Trans>Catchphrases to keep</Trans>,
            <Trans>
              How many frequent short phrases to keep. 0–500; set to 0 to
              disable catchphrase tracking.
            </Trans>,
            '30',
            0,
          )}
          {numberField(
            'top_talkers',
            <Trans>Top chatters to keep</Trans>,
            <Trans>How many appear in the ranking. 1–500.</Trans>,
            '100',
          )}
          {numberField(
            'rate_bucket_secs',
            <Trans>Activity resolution (seconds)</Trans>,
            <Trans>
              Timeline granularity. Very long streams are automatically
              coarsened past a point.
            </Trans>,
            '10',
          )}
          {numberField(
            'talker_capacity',
            <Trans>Chatters tracked</Trans>,
            <Trans>
              Counts stay exact while a stream has fewer distinct chatters than
              this. 64–8192.
            </Trans>,
            '2048',
          )}
        </div>
      </div>
    </SettingsCard>
  );
}

export const DanmuStatisticsCard = genericMemo(
  DanmuStatisticsCardImpl,
  'DanmuStatisticsCard',
);
