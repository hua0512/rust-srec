import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
} from '@/components/ui/form';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { SettingsCard } from '../settings-card';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Tv } from 'lucide-react';
import type { FieldValues, UseFormReturn } from 'react-hook-form';
import {
  CONFIG_DESCRIPTION,
  CONFIG_SELECT_CONTENT,
  CONFIG_SELECT_TRIGGER,
} from './config-field';
import { configPath } from './form-path';
import { genericMemo } from '@/lib/generic-component';
import { cn } from '@/lib/utils';
import { DanmuUnsupportedAlert } from './danmu-unsupported-alert';

interface RecordDanmuCardProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  basePath?: string;
  /** The platform is known to have no danmu support. */
  danmuUnsupported?: boolean;
}

function RecordDanmuCardImpl<TFieldValues extends FieldValues>({
  form,
  basePath,
  danmuUnsupported,
}: RecordDanmuCardProps<TFieldValues>) {
  const { i18n } = useLingui();
  return (
    <SettingsCard
      title={<Trans>Record Danmu</Trans>}
      description={
        <Trans>
          Capture real-time comments and chat messages if available.
        </Trans>
      }
      icon={Tv}
      iconColor="text-green-600 dark:text-green-400"
      iconBgColor="bg-green-500/10"
      contentClassName="space-y-4"
    >
      {danmuUnsupported && <DanmuUnsupportedAlert />}
      <FormField
        control={form.control}
        name={configPath<TFieldValues>(basePath, 'record_danmu')}
        render={({ field }) => (
          <FormItem className="flex flex-row items-center justify-between rounded-xl border p-4 shadow-sm bg-muted/30">
            <div className="space-y-0.5">
              <FormLabel className="text-sm font-semibold">
                <Trans>Capture Mode</Trans>
              </FormLabel>
              <FormDescription className={CONFIG_DESCRIPTION}>
                <Trans>Override global default.</Trans>
              </FormDescription>
            </div>
            <Select
              value={
                field.value === null || field.value === undefined
                  ? 'null'
                  : field.value
                    ? 'true'
                    : 'false'
              }
              onValueChange={(v) => {
                if (v === 'null') field.onChange(null);
                else if (v === 'true') field.onChange(true);
                else field.onChange(false);
              }}
            >
              <FormControl>
                <SelectTrigger
                  className={cn(CONFIG_SELECT_TRIGGER, 'w-[180px]')}
                >
                  <SelectValue placeholder={i18n._(msg`Select behavior`)} />
                </SelectTrigger>
              </FormControl>
              <SelectContent className={CONFIG_SELECT_CONTENT}>
                <SelectItem value="null">
                  <Trans>Global Default</Trans>
                </SelectItem>
                <SelectItem value="true">
                  <Trans>Enabled</Trans>
                </SelectItem>
                <SelectItem value="false">
                  <Trans>Disabled</Trans>
                </SelectItem>
              </SelectContent>
            </Select>
          </FormItem>
        )}
      />
    </SettingsCard>
  );
}

export const RecordDanmuCard = genericMemo(
  RecordDanmuCardImpl,
  'RecordDanmuCard',
);
