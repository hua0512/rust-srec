import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { Zap, Activity, Radar } from 'lucide-react';
import { HuyaPlatformValues } from '@/api/schemas/platform-configs';
import { BatchDetectionField } from '@/components/config/shared/batch-detection-field';
import { ConfigSectionHeading } from '@/components/config/shared/config-field';
import {
  OptionSelectField,
  useUnsetOptionLabel,
} from '@/components/config/shared/option-select-field';
import { configPath } from '@/components/config/shared/form-path';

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

function NumericRoomIdsOnly() {
  return (
    <span className="text-muted-foreground ml-2 text-xs">
      (<Trans>Numeric Room IDs Only</Trans>)
    </span>
  );
}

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
  const unsetLabel = useUnsetOptionLabel(inherited);
  return (
    <div className="space-y-12">
      {/* Protocol Settings Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Zap} accent="indigo">
          <Trans>Protocol Settings</Trans>
        </ConfigSectionHeading>

        <div className="space-y-6">
          <OptionSelectField
            control={form.control}
            name={configPath<TFieldValues>(fieldName, 'api_mode')}
            label={<Trans>Extraction API Mode</Trans>}
            description={
              <Trans>
                API protocol to use for live stream extraction. WUP is the
                standard protocol for the PC app. Note that WUP and MP only work
                with numeric room IDs.
              </Trans>
            }
            unsetLabel={unsetLabel('WEB')}
            options={[
              { value: 'WEB', label: <Trans>WEB</Trans> },
              {
                value: 'MP',
                label: (
                  <>
                    <Trans>MP</Trans> <NumericRoomIdsOnly />
                  </>
                ),
              },
              {
                value: 'WUP',
                label: (
                  <>
                    <Trans>WUP</Trans> <NumericRoomIdsOnly />
                  </>
                ),
              },
            ]}
          />

          <OptionSelectField
            control={form.control}
            name={configPath<TFieldValues>(fieldName, 'platform')}
            label={<Trans>Client Type (ctype)</Trans>}
            description={
              <Trans>
                Client platform type used for stream authentication signing.
                Different platforms use different signing methods.
              </Trans>
            }
            unsetLabel={unsetLabel(HUYA_PLATFORM_LABELS.huya_pc_exe)}
            options={HuyaPlatformValues.map((value) => ({
              value,
              label: HUYA_PLATFORM_LABELS[value],
            }))}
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
        <BatchDetectionField
          name={configPath<TFieldValues>(fieldName, 'batch_detection')}
          inherited={inherited}
          capability="huya_batch_detection"
        />
      </section>
    </div>
  );
}
