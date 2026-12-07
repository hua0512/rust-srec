import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { get, useWatch } from 'react-hook-form';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { Trans } from '@lingui/react/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { cn } from '@/lib/utils';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Zap, Cloud, Gamepad2, RotateCcw, Radar } from 'lucide-react';
import { DouyuQualityCombobox } from './douyu-quality-combobox';
import {
  ConfigFieldLabel,
  ConfigSectionHeading,
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  CONFIG_SELECT_CONTENT,
  CONFIG_SELECT_TRIGGER,
} from '@/components/config/shared/config-field';
import { configPath } from '@/components/config/shared/form-path';
import { useDefaultPlaceholder } from '@/hooks/use-default-placeholder';
import { useHasBackendCapability } from '@/hooks/use-backend-capabilities';
import { NumberInput } from '@/components/ui/number-input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';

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
  const defaultPlaceholder = useDefaultPlaceholder();
  const hasBatchDetection = useHasBackendCapability('douyu_batch_detection');
  const apiMode = useWatch({
    control: form.control,
    name: configPath<TFieldValues>(fieldName, 'api_mode'),
  });
  const onlyAudio = useWatch({
    control: form.control,
    name: configPath<TFieldValues>(fieldName, 'only_audio'),
  });
  // A template or streamer layer leaves a blank field to the layer above it;
  // the platform layer falls back to the extractor's own default instead.
  const unsetPlaceholder = (fallback: string | number) =>
    inherited ? i18n._(msg`Inherited`) : defaultPlaceholder(fallback);

  return (
    <div className="space-y-12">
      {/* Extraction Settings Section */}
      <section className="space-y-6">
        <ConfigSectionHeading icon={Zap} accent="indigo">
          <Trans>Extraction Settings</Trans>
        </ConfigSectionHeading>

        <div className="grid gap-6">
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <FormField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'api_mode')}
              render={({ field }) => (
                <FormItem>
                  <ConfigFieldLabel accent="indigo" className="mb-3">
                    <Trans>Extraction Method</Trans>
                  </ConfigFieldLabel>
                  <Select
                    value={field.value ?? 'unset'}
                    onValueChange={(value) =>
                      field.onChange(value === 'unset' ? null : value)
                    }
                  >
                    <FormControl>
                      <SelectTrigger className={CONFIG_SELECT_TRIGGER}>
                        <SelectValue />
                      </SelectTrigger>
                    </FormControl>
                    <SelectContent className={CONFIG_SELECT_CONTENT}>
                      <SelectItem value="unset">
                        {unsetPlaceholder('App')}
                      </SelectItem>
                      <SelectItem value="app">
                        <Trans>Android App</Trans>
                      </SelectItem>
                      <SelectItem value="web">
                        <Trans>Web (deprecated)</Trans>
                      </SelectItem>
                    </SelectContent>
                  </Select>
                  <FormDescription className={CONFIG_DESCRIPTION}>
                    <Trans>
                      App uses anonymous playback. Web is retained for
                      compatibility. Audio only always uses Web.
                    </Trans>
                  </FormDescription>
                </FormItem>
              )}
            />
            <FormField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'codec')}
              render={({ field }) => (
                <FormItem>
                  <ConfigFieldLabel accent="indigo" className="mb-3">
                    <Trans>Preferred Video Codec</Trans>
                  </ConfigFieldLabel>
                  <Select
                    value={field.value ?? 'unset'}
                    onValueChange={(value) =>
                      field.onChange(value === 'unset' ? null : value)
                    }
                  >
                    <FormControl>
                      <SelectTrigger className={CONFIG_SELECT_TRIGGER}>
                        <SelectValue />
                      </SelectTrigger>
                    </FormControl>
                    <SelectContent className={CONFIG_SELECT_CONTENT}>
                      <SelectItem value="unset">
                        {unsetPlaceholder('AVC')}
                      </SelectItem>
                      <SelectItem value="avc">AVC (H.264)</SelectItem>
                      <SelectItem value="hevc">HEVC (H.265)</SelectItem>
                    </SelectContent>
                  </Select>
                  <FormDescription className={CONFIG_DESCRIPTION}>
                    <Trans>
                      Prefer HEVC when available, with AVC fallback. Ignored for
                      audio only.
                    </Trans>
                  </FormDescription>
                </FormItem>
              )}
            />
          </div>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
            <FormField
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
                      placeholder={unsetPlaceholder(
                        apiMode === 'web' || onlyAudio ? 'ws-h5' : 'hw',
                      )}
                      {...field}
                      value={field.value ?? ''}
                      // Null rather than an empty string, which the extractor
                      // would read as a CDN preference of its own.
                      onChange={(e) => field.onChange(e.target.value || null)}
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
            <FormField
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
              <FormField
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
                        placeholder={unsetPlaceholder(fallback)}
                        onChange={(e) => field.onChange(e.target.value || null)}
                        className={CONFIG_INPUT}
                      />
                    </FormControl>
                  </FormItem>
                )}
              />
            ))}
            <FormField
              control={form.control}
              name={configPath<TFieldValues>(fieldName, 'device_id_mode')}
              render={({ field }) => (
                <FormItem>
                  <ConfigFieldLabel accent="indigo" className="mb-3">
                    <Trans>Device ID source</Trans>
                  </ConfigFieldLabel>
                  <Select
                    value={field.value ?? 'unset'}
                    onValueChange={(value) =>
                      field.onChange(value === 'unset' ? null : value)
                    }
                  >
                    <FormControl>
                      <SelectTrigger className={CONFIG_SELECT_TRIGGER}>
                        <SelectValue />
                      </SelectTrigger>
                    </FormControl>
                    <SelectContent className={CONFIG_SELECT_CONTENT}>
                      <SelectItem value="unset">
                        {unsetPlaceholder(i18n._(msg`Local generation`))}
                      </SelectItem>
                      <SelectItem value="local">
                        <Trans>Local generation</Trans>
                      </SelectItem>
                      <SelectItem value="server">
                        <Trans>Server registration</Trans>
                      </SelectItem>
                      <SelectItem value="default">
                        <Trans>Fixed fallback</Trans>
                      </SelectItem>
                    </SelectContent>
                  </Select>
                </FormItem>
              )}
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

          <FormField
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
                    placeholder={unsetPlaceholder(3)}
                    // Null rather than an absent key: the config resolver only
                    // lets a stated null override a legacy flat template value.
                    onChange={(value) => field.onChange(value ?? null)}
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
                Check up to 30 streamers in one request after an initial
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
