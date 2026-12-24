import React, { useId } from 'react';
import type { Control, FieldValues } from 'react-hook-form';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { FormControl, FormDescription, FormItem, FormLabel } from './form';
import { InheritableFormField } from './inheritable-form-field';
import { SegmentedChoice } from './segmented-choice';
import { Badge } from './badge';
import { Switch } from './switch';
import { SETTING_ROW_CLASS } from './switch-card';
import { cn } from '@/lib/utils';

type FlagFormFieldProps = {
  control?: Control<FieldValues>;
  fieldName: string;
  title?: string | React.ReactNode;
  description?: string | React.ReactNode;
  ariaLabel?: string;
  /**
   * Rendered beside the title. Takes a `FieldInfo` when the reason for the setting is longer
   * than the one line `description` has room for, so the row stays a row.
   */
  info?: React.ReactNode;
  /**
   * A layer that can leave the option to the layer below it, such as a template or streamer.
   * Shows Inherit, On and Off instead of a switch.
   */
  inherited?: boolean;
  /** The switch position for a stored value. Unused when `inherited`. */
  checked?: (value: unknown) => boolean;
  disabled?: boolean;
  showExperimentalBadge?: boolean;
  showPremiumBadge?: boolean;
  className?: string;
  children?: React.ReactNode;
};

type FlagRowProps = Pick<
  FlagFormFieldProps,
  | 'title'
  | 'description'
  | 'info'
  | 'showExperimentalBadge'
  | 'showPremiumBadge'
  | 'className'
  | 'children'
> & {
  labelId?: string;
  /**
   * Moves the control below the text when the row is too narrow for both, for a control
   * wider than a switch.
   */
  wrap?: boolean;
  control: React.ReactElement;
};

export function FlagFormField({
  control,
  fieldName,
  ariaLabel,
  inherited = false,
  checked,
  disabled = false,
  ...row
}: FlagFormFieldProps) {
  if (inherited) {
    return (
      <InheritedFlagField
        control={control}
        name={fieldName}
        ariaLabel={ariaLabel}
        disabled={disabled}
        {...row}
      />
    );
  }
  return (
    <InheritableFormField
      control={control}
      name={fieldName}
      render={({ field }) => {
        const isDisabled = disabled || Boolean(field.disabled);
        return (
          <FlagRow
            {...row}
            control={
              <Switch
                className="shrink-0"
                checked={checked ? checked(field.value) : Boolean(field.value)}
                onCheckedChange={field.onChange}
                disabled={isDisabled}
                aria-label={ariaLabel}
              />
            }
          />
        );
      }}
    />
  );
}

function FlagRow({
  title,
  description,
  info,
  showExperimentalBadge,
  showPremiumBadge,
  className,
  children,
  labelId,
  wrap = false,
  control,
}: FlagRowProps) {
  return (
    <FormItem
      className={cn(SETTING_ROW_CLASS, wrap && 'flex-wrap gap-y-3', className)}
    >
      <div className={cn('min-w-0 space-y-1', wrap && 'grow basis-48')}>
        <FormLabel id={labelId}>
          <div className={'flex flex-row items-center gap-x-2'}>
            {title}
            {info}
            {showExperimentalBadge && (
              <Badge>
                <Trans>Experimental</Trans>
              </Badge>
            )}
            {showPremiumBadge && (
              <Badge
                variant="secondary"
                className="border-amber-500/30 bg-amber-500/10 text-amber-600 dark:text-amber-400"
              >
                <Trans>Premium</Trans>
              </Badge>
            )}
          </div>
        </FormLabel>
        {description && (
          <FormDescription className="text-xs leading-relaxed">
            {description}
          </FormDescription>
        )}
        {children}
      </div>
      <FormControl>{control}</FormControl>
    </FormItem>
  );
}

/**
 * Inherit, On and Off, for an option a layer can leave to the layer below it. Anything but `true`
 * or `false` shows as Inherit, which is chosen as `null`.
 */
export function InheritedFlagChoice({
  value,
  onChange,
  ...props
}: {
  value: unknown;
  onChange: (value: boolean | null) => void;
} & Omit<
  React.ComponentProps<typeof SegmentedChoice>,
  'value' | 'onChange' | 'options'
>) {
  const { i18n } = useLingui();
  return (
    <SegmentedChoice
      {...props}
      options={[
        {
          value: 'inherit',
          label: i18n._(msg({ message: 'Inherit', context: 'inherited flag' })),
        },
        {
          value: 'on',
          label: i18n._(msg({ message: 'On', context: 'inherited flag' })),
        },
        {
          value: 'off',
          label: i18n._(msg({ message: 'Off', context: 'inherited flag' })),
        },
      ]}
      value={value === true ? 'on' : value === false ? 'off' : 'inherit'}
      onChange={(next) => onChange(next === 'inherit' ? null : next === 'on')}
    />
  );
}

/**
 * Inherit sets the option to `null`, which every layer merge skips, so the layer below decides.
 * In a template it also overrides an older flat copy of the option stored beside the form's
 * values.
 */
function InheritedFlagField({
  control: formControl,
  name,
  ariaLabel,
  disabled = false,
  ...row
}: Omit<FlagRowProps, 'labelId' | 'wrap' | 'control'> &
  Pick<FlagFormFieldProps, 'control' | 'ariaLabel' | 'disabled'> & {
    name: string;
  }) {
  const labelId = useId();
  return (
    <InheritableFormField
      control={formControl}
      name={name}
      render={({ field }) => (
        <FlagRow
          {...row}
          labelId={labelId}
          wrap
          control={
            <InheritedFlagChoice
              name={name}
              aria-label={ariaLabel}
              aria-labelledby={ariaLabel ? undefined : labelId}
              disabled={disabled || Boolean(field.disabled)}
              value={field.value}
              onChange={field.onChange}
            />
          }
        />
      )}
    />
  );
}
