import type { FieldValues, Path } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { Radar } from 'lucide-react';
import { BatchDetectionField } from '@/components/config/shared/batch-detection-field';
import { ConfigSectionHeading } from '@/components/config/shared/config-field';
import { configPath } from '@/components/config/shared/form-path';

interface WeiboConfigFieldsProps<TFieldValues extends FieldValues> {
  /** Path to the object holding this platform's options. */
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
}

export function WeiboConfigFields<TFieldValues extends FieldValues>({
  fieldName,
  inherited = false,
}: WeiboConfigFieldsProps<TFieldValues>) {
  return (
    <div className="space-y-12">
      <section className="space-y-6">
        <ConfigSectionHeading icon={Radar} accent="indigo">
          <Trans>Status Checks</Trans>
        </ConfigSectionHeading>
        <BatchDetectionField
          name={configPath<TFieldValues>(fieldName, 'batch_detection')}
          inherited={inherited}
          capability="weibo_batch_detection"
          extraDescription={
            <Trans>Only covers public vertical app broadcasts.</Trans>
          }
        />
      </section>
    </div>
  );
}
