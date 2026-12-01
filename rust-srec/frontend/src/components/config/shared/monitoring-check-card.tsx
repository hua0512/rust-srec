import type { ReactNode } from 'react';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Trans } from '@lingui/react/macro';
import { Activity } from 'lucide-react';
import type { FieldValues, UseFormReturn } from 'react-hook-form';
import { InputWithUnit } from '@/components/ui/input-with-unit';
import { Input } from '@/components/ui/input';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  ConfigFieldLabel,
} from './config-field';
import { configPath } from './form-path';
import { genericMemo } from '@/lib/generic-component';

interface MonitoringCheckCardProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  basePath?: string;
  /** Optional contextual notice shown beneath the monitoring fields. */
  notice?: ReactNode;
}

const msToSeconds = (value: unknown): number | null =>
  value !== null && value !== undefined ? Number(value) / 1000 : null;

const secondsToMs = (value: number | null): number | null =>
  value !== null ? Math.round(value * 1000) : null;

// Per-platform / per-template / per-streamer overrides for live polling and
// offline-confirmation cadence. Empty input → null = "inherit from parent".
// Server bounds enforce count >= 1 and both delays within [1000 ms, 30 days].
function MonitoringCheckCardImpl<TFieldValues extends FieldValues>({
  form,
  basePath,
  notice,
}: MonitoringCheckCardProps<TFieldValues>) {
  const { i18n } = useLingui();
  const inheritedPlaceholder = i18n._(msg`Inherited`);

  return (
    <Card className="border-border/50 shadow-sm hover:shadow-md transition-all">
      <CardHeader className="pb-3">
        <div className="flex items-center gap-3">
          <div className="p-2 rounded-lg bg-blue-500/10 text-blue-600 dark:text-blue-400">
            <Activity className="w-5 h-5" />
          </div>
          <div className="space-y-1">
            <CardTitle className="text-lg">
              <Trans>Monitoring</Trans>
            </CardTitle>
            <p className="text-sm text-muted-foreground">
              <Trans>
                Override how often streams are checked and how offline states
                are confirmed.
              </Trans>
            </p>
          </div>
        </div>
      </CardHeader>
      <CardContent className="@container space-y-4">
        <div className="grid grid-cols-1 gap-6 @md:grid-cols-2 @2xl:grid-cols-3">
          <FormField
            control={form.control}
            name={configPath<TFieldValues>(basePath, 'streamer_check_delay_ms')}
            render={({ field }) => (
              <FormItem className="space-y-2">
                <ConfigFieldLabel>
                  <Trans>Streamer Check</Trans>
                </ConfigFieldLabel>
                <FormControl>
                  <InputWithUnit
                    unitType="duration"
                    value={msToSeconds(field.value)}
                    onChange={(val) => field.onChange(secondsToMs(val))}
                    placeholder={inheritedPlaceholder}
                    className={CONFIG_INPUT}
                  />
                </FormControl>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>
                    Interval between checks to see if a streamer is live.
                  </Trans>
                </FormDescription>
                <FormMessage />
              </FormItem>
            )}
          />
          <FormField
            control={form.control}
            name={configPath<TFieldValues>(basePath, 'offline_check_delay_ms')}
            render={({ field }) => (
              <FormItem className="space-y-2">
                <ConfigFieldLabel>
                  <Trans>Offline Check</Trans>
                </ConfigFieldLabel>
                <FormControl>
                  <InputWithUnit
                    unitType="duration"
                    value={msToSeconds(field.value)}
                    onChange={(val) => field.onChange(secondsToMs(val))}
                    placeholder={inheritedPlaceholder}
                    className={CONFIG_INPUT}
                  />
                </FormControl>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>Interval between offline checks.</Trans>
                </FormDescription>
                <FormMessage />
              </FormItem>
            )}
          />
          <FormField
            control={form.control}
            name={configPath<TFieldValues>(basePath, 'offline_check_count')}
            render={({ field }) => (
              <FormItem className="space-y-2">
                <ConfigFieldLabel>
                  <Trans>Offline Detection Count</Trans>
                </ConfigFieldLabel>
                <FormControl>
                  <Input
                    type="number"
                    min={1}
                    value={field.value ?? ''}
                    onChange={(e) => {
                      const v = e.target.value;
                      field.onChange(v === '' ? null : Number(v));
                    }}
                    placeholder={inheritedPlaceholder}
                    className={CONFIG_INPUT}
                  />
                </FormControl>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>
                    Offline signals needed to confirm offline. A recording that
                    ends cleanly counts as the first.
                  </Trans>
                </FormDescription>
                <FormMessage />
              </FormItem>
            )}
          />
        </div>
        {notice}
      </CardContent>
    </Card>
  );
}

export const MonitoringCheckCard = genericMemo(
  MonitoringCheckCardImpl,
  'MonitoringCheckCard',
);
