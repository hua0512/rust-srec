import type { ReactNode } from 'react';
import type { Control, FieldValues, Path } from 'react-hook-form';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { FormControl, FormDescription, FormItem } from '@/components/ui/form';
import { InheritableFormField } from '@/components/ui/inheritable-form-field';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { useDefaultPlaceholder } from '@/hooks/use-default-placeholder';
import {
  CONFIG_DESCRIPTION,
  CONFIG_SELECT_CONTENT,
  CONFIG_SELECT_TRIGGER,
  ConfigFieldLabel,
} from './config-field';

/** The select's value while the option is unset; no option uses it. */
const UNSET = 'unset';

/**
 * Names what an unset platform option resolves to: a template or streamer leaves it to the layer
 * above, and the platform's own editor to the extractor's default.
 */
export function useUnsetOptionLabel(inherited: boolean) {
  const { i18n } = useLingui();
  const defaultPlaceholder = useDefaultPlaceholder();
  return (fallback: string | number) =>
    inherited ? i18n._(msg`Inherited`) : defaultPlaceholder(fallback);
}

interface OptionSelectFieldProps<TFieldValues extends FieldValues> {
  control: Control<TFieldValues>;
  name: Path<TFieldValues>;
  label: ReactNode;
  description?: ReactNode;
  /** Shown while the option is unset, and picked to unset it; see `useUnsetOptionLabel`. */
  unsetLabel: string;
  options: readonly { value: string; label: ReactNode }[];
}

/** A platform option with a fixed set of choices, which can also be left unset. */
export function OptionSelectField<TFieldValues extends FieldValues>({
  control,
  name,
  label,
  description,
  unsetLabel,
  options,
}: OptionSelectFieldProps<TFieldValues>) {
  return (
    <InheritableFormField
      control={control}
      name={name}
      render={({ field }) => (
        <FormItem>
          <ConfigFieldLabel accent="indigo" className="mb-3">
            {label}
          </ConfigFieldLabel>
          <Select
            value={field.value ?? UNSET}
            onValueChange={(value) =>
              field.onChange(value === UNSET ? null : value)
            }
          >
            <FormControl>
              <SelectTrigger className={CONFIG_SELECT_TRIGGER}>
                <SelectValue />
              </SelectTrigger>
            </FormControl>
            <SelectContent className={CONFIG_SELECT_CONTENT}>
              <SelectItem value={UNSET}>{unsetLabel}</SelectItem>
              {options.map((option) => (
                <SelectItem key={option.value} value={option.value}>
                  {option.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {description && (
            <FormDescription className={CONFIG_DESCRIPTION}>
              {description}
            </FormDescription>
          )}
        </FormItem>
      )}
    />
  );
}
