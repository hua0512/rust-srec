import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Zap, Radar } from 'lucide-react';
import { BatchDetectionField } from '@/components/config/shared/batch-detection-field';
import { ConfigSectionHeading } from '@/components/config/shared/config-field';
import {
  OptionSelectField,
  useUnsetOptionLabel,
} from '@/components/config/shared/option-select-field';
import { configPath } from '@/components/config/shared/form-path';

interface TikTokConfigFieldsProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  /** Path to the object holding this platform's options. */
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
}

export function TikTokConfigFields<TFieldValues extends FieldValues>({
  form,
  fieldName,
  inherited = false,
}: TikTokConfigFieldsProps<TFieldValues>) {
  const { i18n } = useLingui();
  const unsetLabel = useUnsetOptionLabel(inherited);

  return (
    <div className="space-y-12">
      {/* Extraction Settings Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Zap} accent="indigo">
          <Trans>Extraction Settings</Trans>
        </ConfigSectionHeading>

        <div className="grid gap-6">
          <OptionSelectField
            control={form.control}
            name={configPath<TFieldValues>(fieldName, 'api_mode')}
            label={<Trans>Extraction API Mode</Trans>}
            description={
              <Trans>
                Auto tries the signature-free Web API first and falls back to
                parsing the live page. The live page is more likely to hit bot
                checks.
              </Trans>
            }
            unsetLabel={unsetLabel(i18n._(msg`Auto`))}
            options={[
              { value: 'auto', label: <Trans>Auto</Trans> },
              { value: 'web', label: <Trans>Web API</Trans> },
              { value: 'html', label: <Trans>Live page HTML</Trans> },
            ]}
          />

          <FlagFormField
            fieldName={configPath<TFieldValues>(
              fieldName,
              'force_origin_quality',
            )}
            inherited={inherited}
            title={<Trans>Force Origin Quality</Trans>}
            description={
              <Trans>
                Only keep the original-quality stream when TikTok offers one;
                other qualities are ignored.
              </Trans>
            }
            checked={(value) => !!value}
          />
        </div>
      </section>

      <section className="space-y-6">
        <ConfigSectionHeading icon={Radar} accent="indigo">
          <Trans>Status Checks</Trans>
        </ConfigSectionHeading>
        <BatchDetectionField
          name={configPath<TFieldValues>(fieldName, 'batch_detection')}
          inherited={inherited}
          capability="tiktok_batch_detection"
        />
      </section>
    </div>
  );
}
