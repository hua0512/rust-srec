import {
  useCallback,
  useState,
  type ComponentProps,
  type ReactNode,
} from 'react';
import { Eye, EyeOff } from 'lucide-react';
import { Trans } from '@lingui/react/macro';

import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { cn } from '@/lib/utils';

export interface AuthInputProps extends ComponentProps<'input'> {
  /** Optional icon rendered inside the left edge of the field. */
  leadingIcon?: ReactNode;
  /** Optional control rendered inside the right edge of the field. */
  trailing?: ReactNode;
}

/**
 * Auth form input with shared sizing, translucent surface styling, and optional
 * leading/trailing adornments. All native `<input>` props — including Radix
 * `FormControl`'s `id`, `aria-invalid`, and `aria-describedby` — forward
 * directly onto the underlying `<input>` so labels and validation stay bound.
 */
export function AuthInput({
  className,
  leadingIcon,
  trailing,
  ...props
}: AuthInputProps) {
  return (
    <div className="relative">
      {leadingIcon && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-muted-foreground/70 [&_svg]:size-4"
        >
          {leadingIcon}
        </span>
      )}
      <Input
        className={cn(
          'h-10 rounded-lg bg-background/70 dark:bg-background/40',
          leadingIcon && 'pl-9.5',
          trailing && 'pr-10',
          className,
        )}
        {...props}
      />
      {trailing}
    </div>
  );
}

export type PasswordInputProps = Omit<AuthInputProps, 'type' | 'trailing'>;

/**
 * Password field built on `AuthInput` with an accessible visibility toggle.
 */
export function PasswordInput({ disabled, ...props }: PasswordInputProps) {
  const [visible, setVisible] = useState(false);

  const toggleVisibility = useCallback(() => {
    setVisible((prev) => !prev);
  }, []);

  return (
    <AuthInput
      type={visible ? 'text' : 'password'}
      disabled={disabled}
      trailing={
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          disabled={disabled}
          className="absolute right-1 top-1/2 size-8 -translate-y-1/2 rounded-md text-muted-foreground hover:bg-muted/70 hover:text-foreground"
          onClick={toggleVisibility}
        >
          {visible ? (
            <EyeOff className="size-4" aria-hidden="true" />
          ) : (
            <Eye className="size-4" aria-hidden="true" />
          )}
          <span className="sr-only">
            {visible ? (
              <Trans>Hide password</Trans>
            ) : (
              <Trans>Show password</Trans>
            )}
          </span>
        </Button>
      }
      {...props}
    />
  );
}
