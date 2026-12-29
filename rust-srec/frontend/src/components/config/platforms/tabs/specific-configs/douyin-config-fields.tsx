import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { Zap, Shield, Radar } from 'lucide-react';
import { BatchDetectionField } from '@/components/config/shared/batch-detection-field';
import { EndStreamOnDanmuCloseField } from '@/components/config/shared/end-stream-on-danmu-close-field';
import { ConfigSectionHeading } from '@/components/config/shared/config-field';
import {
  OptionSelectField,
  useUnsetOptionLabel,
} from '@/components/config/shared/option-select-field';
import { configPath } from '@/components/config/shared/form-path';

interface DouyinConfigFieldsProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  /** Path to the object holding this platform's options. */
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
}

export function DouyinConfigFields<TFieldValues extends FieldValues>({
  form,
  fieldName,
  inherited = false,
}: DouyinConfigFieldsProps<TFieldValues>) {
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
          <FlagFormField
            fieldName={configPath<TFieldValues>(
              fieldName,
              'force_origin_quality',
            )}
            inherited={inherited}
            title={<Trans>Force Origin Quality</Trans>}
            description={
              <Trans>
                Attempts to get origin quality by replacing the audio stream.
                May result in audio-only streams if it fails.
              </Trans>
            }
            checked={(value) => !!value}
            showExperimentalBadge
          />

          <FlagFormField
            fieldName={configPath<TFieldValues>(fieldName, 'double_screen')}
            inherited={inherited}
            title={<Trans>Double Screen Data</Trans>}
            description={<Trans>Capture separate stream data.</Trans>}
            checked={(value) => !!value}
          />

          <FlagFormField
            fieldName={configPath<TFieldValues>(fieldName, 'force_mobile_api')}
            inherited={inherited}
            title={<Trans>Force Mobile API</Trans>}
            description={<Trans>Use mobile endpoint for extraction.</Trans>}
            checked={(value) => !!value}
          />

          <FlagFormField
            fieldName={configPath<TFieldValues>(
              fieldName,
              'skip_interactive_games',
            )}
            inherited={inherited}
            title={<Trans>Skip Interactive Games</Trans>}
            description={
              <Trans>
                Treat interactive game streams (互动玩法) as offline.
              </Trans>
            }
            checked={(value) => !!value}
          />
        </div>
      </section>

      {/* Security & Identity Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Shield} accent="indigo">
          <Trans>Security & Identity</Trans>
        </ConfigSectionHeading>

        <div className="space-y-6">
          <FlagFormField
            fieldName={configPath<TFieldValues>(
              fieldName,
              'use_account_cookies',
            )}
            inherited={inherited}
            title={<Trans>Use Account Cookies for Recording</Trans>}
            description={
              <Trans>
                Send the selected account's cookies when checking, extracting
                and recording. Needed for some private streams, but may make the
                account appear in the room's viewer list. Danmu collection
                always uses the account's cookies for gifts.
              </Trans>
            }
            checked={(value) => !!value}
          />

          <OptionSelectField
            control={form.control}
            name={configPath<TFieldValues>(fieldName, 'ttwid_management_mode')}
            label={<Trans>TTWID Management Mode</Trans>}
            description={
              <Trans>
                Isolation level for tracking identifiers. Global is usually
                best.
              </Trans>
            }
            unsetLabel={unsetLabel(i18n._(msg`Global`))}
            options={[
              { value: 'global', label: <Trans>Global</Trans> },
              { value: 'per-streamer', label: <Trans>Per-Streamer</Trans> },
            ]}
          />
        </div>
      </section>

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
          capability="douyin_batch_detection"
        />
      </section>
    </div>
  );
}
