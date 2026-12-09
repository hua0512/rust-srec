import * as React from 'react';
import { FormControl, FormDescription, FormItem, FormLabel } from './form';
import { Switch } from './switch';
import { cn } from '@/lib/utils';

/** The bordered label-and-control row shared by switch-style settings. */
export const SETTING_ROW_CLASS =
  'flex flex-row items-center justify-between gap-4 rounded-xl border-solid [border-width:var(--control-border-width,1px)] border-border/60 bg-muted/20 px-4 py-3 transition-colors hover:bg-muted/35';

export interface SwitchCardProps {
  label: React.ReactNode;
  description?: React.ReactNode;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  className?: string;
  disabled?: boolean;
}

/**
 * A card-style switch toggle with label and optional description.
 * Reduces duplication of the "flex row items-center justify-between border rounded-lg p-3" pattern.
 */
const SwitchCard = React.forwardRef<HTMLDivElement, SwitchCardProps>(
  (
    { label, description, checked, onCheckedChange, className, disabled },
    ref,
  ) => {
    return (
      <FormItem ref={ref} className={cn(SETTING_ROW_CLASS, className)}>
        <div className="space-y-0.5">
          <FormLabel className={disabled ? 'text-muted-foreground' : ''}>
            {label}
          </FormLabel>
          {description && (
            <FormDescription className="text-xs">{description}</FormDescription>
          )}
        </div>
        <FormControl>
          <Switch
            checked={checked}
            onCheckedChange={onCheckedChange}
            disabled={disabled}
          />
        </FormControl>
      </FormItem>
    );
  },
);
SwitchCard.displayName = 'SwitchCard';

export { SwitchCard };
