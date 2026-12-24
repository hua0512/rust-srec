import type { ReactNode } from 'react';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import {
  DEFAULT_DOWNLOAD_RETRY_POLICY,
  type DownloadRetryPolicy,
} from '@/api/schemas';
import { FormControl, FormDescription, FormItem } from '@/components/ui/form';
import { InheritableFormField } from '@/components/ui/inheritable-form-field';
import { Input } from '@/components/ui/input';
import { SegmentedChoice } from '@/components/ui/segmented-choice';
import { Card, CardContent } from '@/components/ui/card';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { SwitchCard } from '@/components/ui/switch-card';
import { useDefaultPlaceholder } from '@/hooks/use-default-placeholder';
import { onNumberInputChange } from '@/lib/number-input';
import { CONFIG_DESCRIPTION, ConfigFieldLabel } from './config-field';

interface RetryPolicyFormProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  /** Path to the field in the form (e.g. "download_retry_policy"). */
  name: Path<TFieldValues>;
}

/**
 * The backend drops a policy whose counts and delays are not whole numbers
 * from 0 up, and the browser checks only the inputs that are on screen when
 * the form is saved.
 */
function toCount(value: number | undefined): number | undefined {
  return value === undefined ? undefined : Math.max(0, Math.trunc(value));
}

/** A layer's retry policy. It replaces the inherited one as a whole, or the layer has none. */
export function RetryPolicyForm<TFieldValues extends FieldValues>({
  form,
  name,
}: RetryPolicyFormProps<TFieldValues>) {
  const { i18n } = useLingui();
  const defaultPlaceholder = useDefaultPlaceholder();
  return (
    <InheritableFormField
      control={form.control}
      name={name}
      render={({ field }) => {
        const policy = field.value as DownloadRetryPolicy | null;
        const numberField = (
          key: Exclude<keyof DownloadRetryPolicy, 'use_jitter'>,
          label: ReactNode,
          input: { min: number; step: number },
          description?: ReactNode,
        ) => (
          <FormItem className="space-y-2">
            <ConfigFieldLabel>{label}</ConfigFieldLabel>
            <FormControl>
              <Input
                {...input}
                type="number"
                value={policy?.[key] ?? ''}
                placeholder={defaultPlaceholder(
                  DEFAULT_DOWNLOAD_RETRY_POLICY[key],
                )}
                onChange={onNumberInputChange((value) =>
                  field.onChange({
                    ...policy,
                    [key]: input.step === 1 ? toCount(value) : value,
                  }),
                )}
                className="bg-background/80"
              />
            </FormControl>
            {description && (
              <FormDescription className={CONFIG_DESCRIPTION}>
                {description}
              </FormDescription>
            )}
          </FormItem>
        );
        return (
          <div className="space-y-4">
            <SegmentedChoice
              name={name}
              aria-label={i18n._(msg`Download Retry Policy`)}
              value={policy ? 'custom' : 'inherit'}
              options={[
                {
                  value: 'inherit',
                  label: <Trans>Inherited / Default</Trans>,
                },
                { value: 'custom', label: <Trans>Custom</Trans> },
              ]}
              onChange={(choice) =>
                field.onChange(
                  choice === 'custom' ? DEFAULT_DOWNLOAD_RETRY_POLICY : null,
                )
              }
            />
            {policy && (
              <Card surface="inset">
                <CardContent className="p-4 space-y-4">
                  <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                    {numberField(
                      'max_retries',
                      <Trans>Max Retries</Trans>,
                      { min: 0, step: 1 },
                      <Trans>Maximum number of retry attempts.</Trans>,
                    )}
                    {numberField(
                      'backoff_multiplier',
                      <Trans>Backoff Multiplier</Trans>,
                      { min: 1, step: 0.1 },
                      <Trans>Multiplier for exponential backoff.</Trans>,
                    )}
                    {numberField(
                      'initial_delay_ms',
                      <Trans>Initial Delay (ms)</Trans>,
                      { min: 0, step: 1 },
                    )}
                    {numberField(
                      'max_delay_ms',
                      <Trans>Max Delay (ms)</Trans>,
                      { min: 0, step: 1 },
                    )}
                  </div>

                  <SwitchCard
                    label={<Trans>Jitter</Trans>}
                    description={
                      <Trans>
                        Add randomness to retry delays to prevent thundering
                        herd.
                      </Trans>
                    }
                    checked={
                      policy.use_jitter ??
                      DEFAULT_DOWNLOAD_RETRY_POLICY.use_jitter
                    }
                    onCheckedChange={(checked) =>
                      field.onChange({ ...policy, use_jitter: checked })
                    }
                    className="bg-background/50"
                  />
                </CardContent>
              </Card>
            )}
          </div>
        );
      }}
    />
  );
}
