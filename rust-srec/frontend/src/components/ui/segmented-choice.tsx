import type { ComponentProps, ReactNode } from 'react';
import { cn } from '@/lib/utils';

export interface SegmentedOption<TValue extends string> {
  value: TValue;
  label: ReactNode;
}

/** A row of a few exclusive choices, all visible, as native radio buttons. */
export function SegmentedChoice<TValue extends string>({
  name,
  value,
  options,
  onChange,
  disabled = false,
  className,
  ...props
}: {
  /** Groups the radio buttons; unique within the form. */
  name: string;
  value: TValue;
  options: readonly SegmentedOption<TValue>[];
  onChange: (value: TValue) => void;
  disabled?: boolean;
} & Omit<ComponentProps<'div'>, 'onChange' | 'role' | 'children'>) {
  return (
    <div
      {...props}
      role="radiogroup"
      aria-disabled={disabled || undefined}
      className={cn(
        'inline-flex shrink-0 rounded-lg border border-border/50 bg-muted/30 p-0.5',
        disabled && 'opacity-50',
        className,
      )}
    >
      {options.map((option) => (
        <label
          key={option.value}
          // The transparent outline shows only in forced colors, where the background
          // that marks the selected choice is not drawn.
          className={cn(
            'rounded-md px-2.5 py-1 text-xs font-medium text-muted-foreground transition-colors has-checked:bg-background has-checked:text-foreground has-checked:shadow-sm has-checked:outline has-checked:outline-transparent has-focus-visible:ring-2 has-focus-visible:ring-ring',
            disabled
              ? 'cursor-not-allowed'
              : 'cursor-pointer hover:text-foreground',
          )}
        >
          <input
            type="radio"
            className="sr-only"
            name={name}
            value={option.value}
            checked={value === option.value}
            disabled={disabled}
            onChange={() => onChange(option.value)}
          />
          {option.label}
        </label>
      ))}
    </div>
  );
}
