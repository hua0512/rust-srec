import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { useWatch } from 'react-hook-form';
import { FormControl, FormDescription, FormItem } from '@/components/ui/form';
import { InheritableFormField } from '@/components/ui/inheritable-form-field';
import { Input } from '@/components/ui/input';
import { Trans } from '@lingui/react/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { cn } from '@/lib/utils';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Zap, Cloud, Gamepad2, RotateCcw, Radar } from 'lucide-react';
import { DouyuQualityCombobox } from './douyu-quality-combobox';
import { BatchDetectionField } from '@/components/config/shared/batch-detection-field';
import {
  ConfigFieldLabel,
  ConfigSectionHeading,
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
} from '@/components/config/shared/config-field';
import { configPath } from '@/components/config/shared/form-path';
import {
  OptionSelectField,
  useUnsetOptionLabel,
} from '@/components/config/shared/option-select-field';
import { NumberInput } from '@/components/ui/number-input';

interface DouyuConfigFieldsProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  /** Path to the object holding this platform's options. */
  fieldName: Path<TFieldValues>;
  inherited?: boolean;
}

export function DouyuConfigFields<TFieldValues extends FieldValues>({
  form,
  fieldName,
  inherited = false,
}: DouyuConfigFieldsProps<TFieldValues>) {
  const { i18n } = useLingui();
  const unsetLabel = useUnsetOptionLabel(inherited);
  const apiMode = useWatch({
    control: form.control,
    name: configPath<TFieldValues>(fieldName, 'api_mode'),
  });
  const onlyAudio = useWatch({
    control: form.control,
    name: configPath<TFieldValues>(fieldName, 'only_audio'),
  });

  return (
    <div className="space-y-12">
      {/* Extraction Settings Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Zap} accent="indigo">
          <Trans>Extraction Settings</Trans>
        </ConfigSectionHeading>

        <div className="grid gap-6">
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <OptionSelectField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'api_mode')}
              label={<Trans>Extraction Method</Trans>}
              description={
                <Trans>
                  App uses anonymous playback. Web is retained for
                  compatibility. Audio only always uses Web.
                </Trans>
              }
              unsetLabel={unsetLabel('App')}
              options={[
                { value: 'app', label: <Trans>Android App</Trans> },
                { value: 'web', label: <Trans>Web (deprecated)</Trans> },
              ]}
            />
            <OptionSelectField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'codec')}
              label={<Trans>Preferred Video Codec</Trans>}
              description={
                <Trans>
                  Prefer HEVC when available, with AVC fallback. Ignored for
                  audio only.
                </Trans>
              }
              unsetLabel={unsetLabel('AVC')}
              options={[
                { value: 'avc', label: 'AVC (H.264)' },
                { value: 'hevc', label: 'HEVC (H.265)' },
              ]}
            />
          </div>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <InheritableFormField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'cdn')}
              render={({ field }) => (
                <FormItem>
                  <ConfigFieldLabel
                    icon={Cloud}
                    accent="indigo"
                    className="mb-3"
                  >
                    <Trans>Preferred CDN</Trans>
                  </ConfigFieldLabel>
                  <FormControl>
                    <Input
                      placeholder={unsetLabel(
                        apiMode === 'web' || onlyAudio ? 'ws-h5' : 'hw',
                      )}
                      {...field}
                      value={field.value ?? ''}
                      className={CONFIG_INPUT}
                    />
                  </FormControl>
                  <FormDescription className={CONFIG_DESCRIPTION}>
                    <Trans>
                      App CDN examples: hw, tct, hs, ws. Legacy -h5 suffixes are
                      accepted.
                    </Trans>
                  </FormDescription>
                </FormItem>
              )}
            />
            <InheritableFormField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'rate')}
              render={({ field }) => (
                <FormItem>
                  <ConfigFieldLabel accent="indigo" className="mb-3">
                    <Trans>Quality Rate</Trans>
                  </ConfigFieldLabel>
                  <FormControl>
                    <DouyuQualityCombobox
                      fieldName={fieldName}
                      form={form}
                      value={field.value}
                      onChange={field.onChange}
                      unsetLabel={unsetLabel(
                        `${i18n._(msg`Original / Blu-ray`)} (0)`,
                      )}
                      className="h-11 shadow-sm"
                    />
                  </FormControl>
                  <FormDescription className={CONFIG_DESCRIPTION}>
                    <Trans>
                      Select a preset or type a Douyu rate. Audio only requests
                      AAC without video.
                    </Trans>
                  </FormDescription>
                </FormItem>
              )}
            />
          </div>

          <FlagFormField
            fieldName={configPath<TFieldValues>(fieldName, 'force_hs')}
            inherited={inherited}
            title={<Trans>Force Huoshan CDN</Trans>}
            description={
              <Trans>
                When Preferred CDN is hs or hs-h5, rewrite the stream URL to
                Douyu&apos;s Huoshan FLV proxy and fall back if unavailable.
              </Trans>
            }
            checked={(value) => !!value}
          />
        </div>
      </section>

      {/* Unset still shows it: that is the App default here, or an inherited
          method that may be App. */}
      {apiMode !== 'web' && (
        <section className="space-y-6">
          <ConfigSectionHeading icon={Zap} accent="indigo">
            <Trans>App Device</Trans>
          </ConfigSectionHeading>
          <FormDescription>
            <Trans>
              App requests share one device identity across retries. The user
              agent follows the model and Android version.
            </Trans>
          </FormDescription>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            {[
              {
                key: 'device_name',
                label: msg`Device Model`,
                fallback: i18n._(msg`Random model`),
              },
              {
                key: 'os_version',
                label: msg`Android Version`,
                fallback: '14',
              },
            ].map(({ key, label, fallback }) => (
              <InheritableFormField
                key={key}
                control={form.control}
                name={configPath<TFieldValues>(fieldName, key)}
                render={({ field }) => (
                  <FormItem>
                    <ConfigFieldLabel accent="indigo" className="mb-3">
                      {i18n._(label)}
                    </ConfigFieldLabel>
                    <FormControl>
                      <Input
                        {...field}
                        value={field.value ?? ''}
                        placeholder={unsetLabel(fallback)}
                        className={CONFIG_INPUT}
                      />
                    </FormControl>
                  </FormItem>
                )}
              />
            ))}
            <OptionSelectField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'device_id_mode')}
              label={<Trans>Device ID source</Trans>}
              unsetLabel={unsetLabel(i18n._(msg`Local generation`))}
              options={[
                { value: 'local', label: <Trans>Local generation</Trans> },
                { value: 'server', label: <Trans>Server registration</Trans> },
                { value: 'default', label: <Trans>Fixed fallback</Trans> },
              ]}
            />
          </div>
          <FormDescription>
            <Trans>
              An explicit Device ID overrides the acf_did cookie and selected
              source. Server registration requires an additional request and is
              reused by this extractor.
            </Trans>
          </FormDescription>
        </section>
      )}

      {/* Network & Content Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Gamepad2} accent="indigo">
          <Trans>Network & Content</Trans>
        </ConfigSectionHeading>

        <div className="grid gap-6">
          <FlagFormField
            fieldName={configPath<TFieldValues>(
              fieldName,
              'disable_interactive_game',
            )}
            inherited={inherited}
            title={<Trans>Filter Interactive Games</Trans>}
            description={
              <Trans>
                Treat interactive games as offline platforms during extraction
                checks.
              </Trans>
            }
            checked={(value) => !!value}
          />

          <InheritableFormField
            control={form.control}
            name={configPath<TFieldValues>(fieldName, 'request_retries')}
            render={({ field }) => (
              <FormItem>
                <ConfigFieldLabel
                  icon={RotateCcw}
                  accent="indigo"
                  className="mb-3"
                >
                  <Trans>API Request Retries</Trans>
                </ConfigFieldLabel>
                <FormControl>
                  <NumberInput
                    field={field}
                    min={0}
                    step={1}
                    placeholder={unsetLabel(3)}
                    className={cn(CONFIG_INPUT, 'max-w-[120px]')}
                  />
                </FormControl>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>
                    Maximum attempts for metadata and App playback requests.
                  </Trans>
                </FormDescription>
              </FormItem>
            )}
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
          capability="douyu_batch_detection"
        />
      </section>
    </div>
  );
}
