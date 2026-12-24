import type { ReactNode } from 'react';
import { useWatch } from 'react-hook-form';
import { InheritedFlagChoice } from '@/components/ui/flag-form-field';
import {
  FormControl,
  FormDescription,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { InheritableFormField } from '@/components/ui/inheritable-form-field';
import { Input } from '@/components/ui/input';
import { Switch } from '@/components/ui/switch';
import { SETTING_ROW_CLASS } from '@/components/ui/switch-card';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { ChartColumn } from 'lucide-react';
import type { FieldValues, UseFormReturn } from 'react-hook-form';
import { SettingsCard } from '../settings-card';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  ConfigFieldLabel,
} from './config-field';
import { danmuStatisticsFormValue } from './danmu-statistics-value';
import { configPath, setConfigValue } from './form-path';
import { genericMemo } from '@/lib/generic-component';
import { cn } from '@/lib/utils';

interface DanmuStatisticsCardProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  basePath?: string;
  /** An override layer, which can leave the statistics to the layer below it. */
  inherited?: boolean;
}

/**
 * Per-session danmu statistics settings.
 *
 * A layer either states the whole object or inherits it, so an empty numeric
 * input leaves that field to the backend's default rather than writing a zero,
 * and a layer that inherits offers no fields of its own to fill in.
 * Values are clamped server-side, which is why the hints give ranges rather than
 * the inputs enforcing them.
 */
function DanmuStatisticsCardImpl<TFieldValues extends FieldValues>({
  form,
  basePath,
  inherited = false,
}: DanmuStatisticsCardProps<TFieldValues>) {
  const { i18n } = useLingui();
  const objectPath = configPath<TFieldValues>(basePath, 'danmu_statistics');
  const path = (field: string) => configPath<TFieldValues>(objectPath, field);
  const enabled: boolean | null | undefined = useWatch({
    control: form.control,
    name: path('enabled'),
  });

  const numberField = (
    field: string,
    label: ReactNode,
    description: ReactNode,
    placeholder: string,
    min = 1,
  ) => (
    <InheritableFormField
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
                  event.target.value === '' ? null : Number(event.target.value),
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
      title={<Trans>Chat Statistics</Trans>}
      description={
        <Trans>How chat activity is summarised on the recording's page.</Trans>
      }
      icon={ChartColumn}
      iconColor="text-blue-600 dark:text-blue-400"
      iconBgColor="bg-blue-500/10"
    >
      <div className="space-y-5">
        <InheritableFormField
          control={form.control}
          name={path('enabled')}
          render={({ field }) => (
            <FormItem
              className={cn(
                SETTING_ROW_CLASS,
                inherited && 'flex-wrap gap-y-3',
              )}
            >
              <div
                className={cn(
                  'min-w-0 space-y-1',
                  inherited && 'grow basis-48',
                )}
              >
                <ConfigFieldLabel>
                  <Trans>Collect statistics</Trans>
                </ConfigFieldLabel>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>
                    Chat files are still recorded when this is off; only the
                    summary of each recording, which stores viewer names, is
                    skipped.
                  </Trans>
                </FormDescription>
              </div>
              <FormControl>
                {inherited ? (
                  <InheritedFlagChoice
                    name={field.name}
                    aria-label={i18n._(msg`Collect statistics`)}
                    value={field.value}
                    onChange={(next) =>
                      next === null
                        ? setConfigValue(
                            form,
                            objectPath,
                            danmuStatisticsFormValue(null),
                            { shouldDirty: true },
                          )
                        : field.onChange(next)
                    }
                  />
                ) : (
                  <Switch
                    className="shrink-0"
                    checked={field.value ?? true}
                    onCheckedChange={field.onChange}
                  />
                )}
              </FormControl>
            </FormItem>
          )}
        />

        {(!inherited || enabled != null) && (
          <div className="grid grid-cols-1 @md:grid-cols-2 gap-5">
            {numberField(
              'max_highlights',
              <Trans>Highlights to keep</Trans>,
              <Trans>
                Peak chat and gift moments detected per recording. 0–50; set to
                0 to disable highlight detection.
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
                Counts stay exact while a stream has fewer distinct chatters
                than this. 64–8192.
              </Trans>,
              '2048',
            )}
          </div>
        )}
      </div>
    </SettingsCard>
  );
}

export const DanmuStatisticsCard = genericMemo(
  DanmuStatisticsCardImpl,
  'DanmuStatisticsCard',
);
