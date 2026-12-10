import { FormControl, FormDescription, FormItem } from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { TagInput } from '@/components/ui/tag-input';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Filter, Zap } from 'lucide-react';
import { SettingsCard } from '@/components/config/settings-card';
import { CONFIG_INPUT } from '@/components/config/shared/config-field';
import {
  CONFIG_DESCRIPTION,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';

export interface StreamSelectionConfig {
  preferred_qualities?: string[];
  preferred_formats?: string[];
  preferred_cdns?: string[];
  blacklisted_cdns?: string[];
  min_bitrate?: number;
  max_bitrate?: number;
}

export interface StreamSelectionInputProps {
  value?: StreamSelectionConfig;
  onChange: (value: StreamSelectionConfig) => void;
}

export function StreamSelectionInput({
  value = {},
  onChange,
}: StreamSelectionInputProps) {
  const { i18n } = useLingui();
  const updateField = <K extends keyof StreamSelectionConfig>(
    field: K,
    fieldValue: StreamSelectionConfig[K],
  ) => {
    const newConfig = { ...value, [field]: fieldValue };

    // Cleanup empty arrays/undefined
    if (Array.isArray(fieldValue) && fieldValue.length === 0) {
      delete newConfig[field];
    }
    if (fieldValue === undefined || fieldValue === null) {
      // @ts-ignore
      delete newConfig[field];
    }

    onChange(newConfig);
  };

  return (
    <div className="grid gap-6">
      <SettingsCard
        title={<Trans>Preferences</Trans>}
        icon={Filter}
        iconColor="text-purple-600 dark:text-purple-400"
        iconBgColor="bg-purple-500/10"
        contentClassName="space-y-6"
      >
        <div className="grid grid-cols-1 gap-6">
          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Preferred Qualities</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <TagInput
                value={value.preferred_qualities || []}
                onChange={(tags) => updateField('preferred_qualities', tags)}
                placeholder={i18n._(msg`e.g. 1080p, source, 原画`)}
                className={CONFIG_INPUT}
              />
            </FormControl>
            <FormDescription className={CONFIG_DESCRIPTION}>
              <Trans>
                Prioritize specific qualities (case-insensitive). Press Enter to
                add.
              </Trans>
            </FormDescription>
          </FormItem>

          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Preferred Formats</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <TagInput
                value={value.preferred_formats || []}
                onChange={(tags) => updateField('preferred_formats', tags)}
                placeholder={i18n._(msg`e.g. flv, hls, dash`)}
                className={CONFIG_INPUT}
              />
            </FormControl>
            <FormDescription className={CONFIG_DESCRIPTION}>
              <Trans>
                Prioritize specific streaming protocols. Press Enter to add.
              </Trans>
            </FormDescription>
          </FormItem>

          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Preferred CDNs</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <TagInput
                value={value.preferred_cdns || []}
                onChange={(tags) => updateField('preferred_cdns', tags)}
                placeholder={i18n._(msg`e.g. aliyun, akamaized`)}
                className={CONFIG_INPUT}
              />
            </FormControl>
            <FormDescription className={CONFIG_DESCRIPTION}>
              <Trans>
                Prioritize specific CDN providers. Press Enter to add.
              </Trans>
            </FormDescription>
          </FormItem>

          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Blacklisted CDNs</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <TagInput
                value={value.blacklisted_cdns || []}
                onChange={(tags) => updateField('blacklisted_cdns', tags)}
                placeholder={i18n._(msg`e.g. cdn-to-avoid`)}
                className={CONFIG_INPUT}
              />
            </FormControl>
            <FormDescription className={CONFIG_DESCRIPTION}>
              <Trans>
                Exclude streams from these CDN providers entirely. Press Enter
                to add.
              </Trans>
            </FormDescription>
          </FormItem>
        </div>
      </SettingsCard>

      <SettingsCard
        title={<Trans>Limits</Trans>}
        icon={Zap}
        iconColor="text-yellow-600 dark:text-yellow-400"
        iconBgColor="bg-yellow-500/10"
        contentClassName="grid grid-cols-1 @sm:grid-cols-2 gap-6"
      >
        <FormItem className="space-y-2">
          <ConfigFieldLabel>
            <Trans>Min Bitrate (bps)</Trans>
          </ConfigFieldLabel>
          <FormControl>
            <Input
              type="number"
              min={0}
              value={value.min_bitrate ?? ''}
              onChange={(e) =>
                updateField(
                  'min_bitrate',
                  e.target.value ? Number(e.target.value) : undefined,
                )
              }
              placeholder={i18n._(msg`No limit`)}
              className={CONFIG_INPUT}
            />
          </FormControl>
          <FormDescription className={CONFIG_DESCRIPTION}>
            <Trans>Ignore streams below this bitrate.</Trans>
          </FormDescription>
        </FormItem>

        <FormItem className="space-y-2">
          <ConfigFieldLabel>
            <Trans>Max Bitrate (bps)</Trans>
          </ConfigFieldLabel>
          <FormControl>
            <Input
              type="number"
              min={0}
              value={value.max_bitrate ?? ''}
              onChange={(e) =>
                updateField(
                  'max_bitrate',
                  e.target.value ? Number(e.target.value) : undefined,
                )
              }
              placeholder={i18n._(msg`No limit`)}
              className={CONFIG_INPUT}
            />
          </FormControl>
          <FormDescription className={CONFIG_DESCRIPTION}>
            <Trans>Ignore streams above this bitrate.</Trans>
          </FormDescription>
        </FormItem>
      </SettingsCard>
    </div>
  );
}
