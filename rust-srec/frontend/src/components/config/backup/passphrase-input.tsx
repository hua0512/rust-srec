import { useState, type ComponentProps } from 'react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Eye, EyeOff } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { cn } from '@/lib/utils';

type PassphraseInputProps = Omit<ComponentProps<typeof Input>, 'type'>;

/** Masked passphrase input with an accessible visibility toggle. */
export function PassphraseInput({
  className,
  disabled,
  ...props
}: PassphraseInputProps) {
  const { i18n } = useLingui();
  const [visible, setVisible] = useState(false);

  return (
    <div className="relative">
      <Input
        {...props}
        type={visible ? 'text' : 'password'}
        disabled={disabled}
        spellCheck={false}
        autoCapitalize="none"
        autoCorrect="off"
        className={cn('pr-10', className)}
      />
      <Button
        type="button"
        variant="ghost"
        size="icon"
        disabled={disabled}
        aria-label={
          visible ? i18n._(msg`Hide passphrase`) : i18n._(msg`Show passphrase`)
        }
        onClick={() => setVisible((prev) => !prev)}
        className="absolute right-1 top-1/2 -translate-y-1/2 h-7 w-7 text-muted-foreground hover:text-foreground"
      >
        {visible ? (
          <EyeOff className="h-4 w-4" aria-hidden="true" />
        ) : (
          <Eye className="h-4 w-4" aria-hidden="true" />
        )}
      </Button>
    </div>
  );
}
