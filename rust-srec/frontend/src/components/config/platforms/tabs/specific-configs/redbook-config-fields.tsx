import type { FieldValues, Path } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { Radar, Shield } from 'lucide-react';
import { BatchDetectionField } from '@/components/config/shared/batch-detection-field';
import { EndStreamOnDanmuCloseField } from '@/components/config/shared/end-stream-on-danmu-close-field';
import { ConfigSectionHeading } from '@/components/config/shared/config-field';
import { configPath } from '@/components/config/shared/form-path';

interface RedBookConfigFieldsProps<TFieldValues extends FieldValues> {
  /** Path to the object holding this platform's options. */
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
}

export function RedBookConfigFields<TFieldValues extends FieldValues>({
  fieldName,
  inherited = false,
}: RedBookConfigFieldsProps<TFieldValues>) {
  return (
    <div className="space-y-12">
      <section className="space-y-6">
        <ConfigSectionHeading icon={Shield} accent="indigo">
          <Trans>Chat Control</Trans>
        </ConfigSectionHeading>
        <EndStreamOnDanmuCloseField
          name={configPath<TFieldValues>(
            fieldName,
            'end_stream_on_danmu_stream_closed',
          )}
          inherited={inherited}
        />
      </section>

      <section className="space-y-6">
        <ConfigSectionHeading icon={Radar} accent="indigo">
          <Trans>Status Checks</Trans>
        </ConfigSectionHeading>
        <BatchDetectionField
          name={configPath<TFieldValues>(fieldName, 'batch_detection')}
          inherited={inherited}
          capability="redbook_batch_detection"
          extraDescription={
            <Trans>
              Also detects when the streamer starts a new broadcast.
            </Trans>
          }
        />
      </section>
    </div>
  );
}
