import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { get } from 'react-hook-form';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
} from '@/components/ui/form';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Trans } from '@lingui/react/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Zap, Activity, Radar } from 'lucide-react';
import { HuyaPlatformValues } from '@/api/schemas/platform-configs';
import {
  ConfigFieldLabel,
  ConfigSectionHeading,
  CONFIG_INPUT,
  CONFIG_SELECT_CONTENT,
} from '@/components/config/shared/config-field';
import { configPath } from '@/components/config/shared/form-path';
import { useHasBackendCapability } from '@/hooks/use-backend-capabilities';

const HUYA_PLATFORM_LABELS: Record<
  (typeof HuyaPlatformValues)[number],
  string
> = {
  huya_pc_exe: 'PC Client',
  huya_adr: 'Android',
  huya_ios: 'iOS',
  tv_huya_nftv: 'TV',
  huya_webh5: 'Web H5',
  tars_mp: 'Mini Program',
  tars_mobile: 'WAP / Mobile',
  huya_liveshareh5: 'Live Share H5',
  random: 'Random',
};

interface HuyaConfigFieldsProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  /** Path to the object holding this platform's options. */
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
}

export function HuyaConfigFields<TFieldValues extends FieldValues>({
  form,
  fieldName,
  inherited = false,
}: HuyaConfigFieldsProps<TFieldValues>) {
  const { i18n } = useLingui();
  const hasBatchDetection = useHasBackendCapability('huya_batch_detection');
  return (
    <div className="space-y-12">
      {/* Protocol Settings Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Zap} accent="indigo">
          <Trans>Protocol Settings</Trans>
        </ConfigSectionHeading>

        <div className="space-y-6">
          <FormField
            control={form.control}
            name={configPath<TFieldValues>(fieldName, 'api_mode')}
            render={({ field }) => (
              <FormItem>
                <ConfigFieldLabel accent="indigo" className="mb-3">
                  <Trans>Extraction API Mode</Trans>
                </ConfigFieldLabel>
                <Select
                  onValueChange={field.onChange}
                  value={field.value || 'WEB'}
                >
                  <FormControl>
                    <SelectTrigger className={CONFIG_INPUT}>
                      <SelectValue placeholder={i18n._(msg`Select API Mode`)} />
                    </SelectTrigger>
                  </FormControl>
                  <SelectContent className={CONFIG_SELECT_CONTENT}>
                    <SelectItem value="WEB">
                      <Trans>WEB</Trans>{' '}
                      <span className="text-muted-foreground ml-2 text-xs">
                        (<Trans>Default</Trans>)
                      </span>
                    </SelectItem>
                    <SelectItem value="MP">
                      <Trans>MP</Trans>
                      <span className="text-muted-foreground ml-2 text-xs">
                        (<Trans>Numeric Room IDs Only</Trans>)
                      </span>
                    </SelectItem>
                    <SelectItem value="WUP">
                      <Trans>WUP</Trans>{' '}
                      <span className="text-muted-foreground ml-2 text-xs">
                        (<Trans>Numeric Room IDs Only</Trans>)
                      </span>
                    </SelectItem>
                  </SelectContent>
                </Select>
                <FormDescription className="text-[11px] font-medium pt-2 px-1">
                  <Trans>
                    API protocol to use for live stream extraction. WUP is the
                    standard protocol for the PC app. Note that WUP and MP only
                    work with numeric room IDs.
                  </Trans>
                </FormDescription>
              </FormItem>
            )}
          />

          <FormField
            control={form.control}
            name={configPath<TFieldValues>(fieldName, 'platform')}
            render={({ field }) => (
              <FormItem>
                <ConfigFieldLabel accent="indigo" className="mb-3">
                  <Trans>Client Type (ctype)</Trans>
                </ConfigFieldLabel>
                <Select
                  onValueChange={field.onChange}
                  value={field.value || 'huya_pc_exe'}
                >
                  <FormControl>
                    <SelectTrigger className={CONFIG_INPUT}>
                      <SelectValue
                        placeholder={i18n._(msg`Select Client Type`)}
                      />
                    </SelectTrigger>
                  </FormControl>
                  <SelectContent className={CONFIG_SELECT_CONTENT}>
                    {HuyaPlatformValues.map((value) => (
                      <SelectItem key={value} value={value}>
                        {HUYA_PLATFORM_LABELS[value]}
                        {value === 'huya_pc_exe' && (
                          <span className="text-muted-foreground ml-2 text-xs">
                            (<Trans>Default</Trans>)
                          </span>
                        )}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <FormDescription className="text-[11px] font-medium pt-2 px-1">
                  <Trans>
                    Client platform type used for stream authentication signing.
                    Different platforms use different signing methods.
                  </Trans>
                </FormDescription>
              </FormItem>
            )}
          />
        </div>
      </section>

      {/* Quality Settings Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Activity} accent="indigo">
          <Trans>Quality Settings</Trans>
        </ConfigSectionHeading>

        <div className="grid gap-6">
          <FlagFormField
            fieldName={configPath<TFieldValues>(
              fieldName,
              'force_origin_quality',
            )}
            inherited={inherited}
            title={<Trans>Force Origin Quality</Trans>}
            description={
              <Trans>
                Force requesting the highest origin quality available (Direct
                stream).
              </Trans>
            }
            checked={(value) => !!value}
          />
        </div>
      </section>

      {/* Status Checks Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Radar} accent="indigo">
          <Trans>Status Checks</Trans>
        </ConfigSectionHeading>
        <FlagFormField
          // Controllers retain their initial default when reset to undefined.
          // Recreate this field when saved defaults change to keep inheritance unset.
          key={
            inherited
              ? undefined
              : (JSON.stringify(
                  get(
                    form.formState.defaultValues,
                    `${fieldName}.batch_detection`,
                  ),
                ) ?? 'unset')
          }
          fieldName={configPath<TFieldValues>(fieldName, 'batch_detection')}
          inherited={inherited}
          disabled={!hasBatchDetection}
          showPremiumBadge
          title={<Trans>Batch Detection</Trans>}
          description={
            <>
              <Trans>
                Check up to 100 streamers in one request after an initial
                individual check.
              </Trans>
              {!hasBatchDetection && (
                <>
                  {' '}
                  <Trans>Requires a Premium backend.</Trans>
                </>
              )}
            </>
          }
          checked={(value) => !!value}
        />
      </section>
    </div>
  );
}
