import { useFormContext } from 'react-hook-form';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { TagInput } from '@/components/ui/tag-input';
import { msg } from '@lingui/core/macro';
import {
  CONFIG_DESCRIPTION,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';

export function CategoryFilterForm() {
  const { i18n } = useLingui();
  const { control } = useFormContext();

  return (
    <FormField
      control={control}
      name="config.categories"
      render={({ field }) => (
        <FormItem className="space-y-2">
          <ConfigFieldLabel>
            <Trans>Categories</Trans>
          </ConfigFieldLabel>
          <FormControl>
            <TagInput
              {...field}
              // Names can contain a comma, such as "Papers, Please".
              addOnComma={false}
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              enterKeyHint="done"
              placeholder={i18n._(msg`Enter a category name...`)}
              value={field.value || []}
              onChange={(newValue) => field.onChange(newValue)}
            />
          </FormControl>
          <FormDescription className={CONFIG_DESCRIPTION}>
            <Trans>
              Only streams in at least one of these categories are recorded.
              Enter the full name as the platform shows it, then press Enter to
              add it.
            </Trans>
            <span className="mt-1.5 block">
              <Trans>
                Streams without a category are not recorded. Some platforms,
                such as TikTok and AcFun, never report one.
              </Trans>
            </span>
          </FormDescription>
          <FormMessage />
        </FormItem>
      )}
    />
  );
}
