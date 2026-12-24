import * as React from 'react';
import { X } from 'lucide-react';
import { Badge } from './badge';
import { Input } from './input';
import { cn } from '../../lib/utils';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';

interface TagInputProps extends Omit<
  React.InputHTMLAttributes<HTMLInputElement>,
  'value' | 'onChange'
> {
  value: string[];
  onChange: (value: string[]) => void;
  placeholder?: string;
  /** Whether typing a comma adds the tag. Turn off for values that can contain one. */
  addOnComma?: boolean;
}

export function TagInput({
  value,
  onChange,
  placeholder,
  addOnComma = true,
  className,
  ...props
}: TagInputProps) {
  const { i18n } = useLingui();
  const [inputValue, setInputValue] = React.useState('');

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    // Keys pressed while an IME is composing (pinyin, kana) belong to the
    // IME: Enter confirms a candidate and Backspace edits the composition.
    // WebKit fires compositionend before the confirming keydown and clears
    // isComposing, so keyCode 229 is the only signal there.
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === 'Enter' || (addOnComma && e.key === ',')) {
      // Always prevent default to avoid form submission or comma insertion
      e.preventDefault();
      e.stopPropagation();
      const newTag = inputValue.trim();
      if (newTag && !value.includes(newTag)) {
        onChange([...value, newTag]);
        setInputValue('');
      }
    } else if (e.key === 'Backspace' && !inputValue && value.length > 0) {
      onChange(value.slice(0, -1));
    }
  };

  const removeTag = (tagToRemove: string) => {
    onChange(value.filter((tag) => tag !== tagToRemove));
  };

  return (
    <div
      className={cn(
        'flex flex-wrap items-center gap-2 rounded-md border border-input bg-background px-3 py-2 text-sm ring-offset-background focus-within:ring-2 focus-within:ring-ring focus-within:ring-offset-2 has-aria-invalid:border-destructive',
        className,
      )}
    >
      {value.map((tag) => (
        <Badge
          key={tag}
          variant="secondary"
          className="gap-1 pr-1 font-normal text-sm"
        >
          {tag}
          <button
            type="button"
            onClick={() => removeTag(tag)}
            className="rounded-full hover:bg-muted p-0.5 transition-colors focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2"
          >
            <X className="h-3 w-3" />
            <span className="sr-only">{i18n._(msg`Remove ${tag}`)}</span>
          </button>
        </Badge>
      ))}
      <Input
        {...props}
        value={inputValue}
        onChange={(e) => setInputValue(e.target.value)}
        onKeyDown={handleKeyDown}
        onBlur={(e) => {
          const newTag = inputValue.trim();
          if (newTag && !value.includes(newTag)) {
            onChange([...value, newTag]);
            setInputValue('');
          }
          props.onBlur?.(e);
        }}
        className="h-6 min-w-[120px] flex-1 border-none bg-transparent p-0 shadow-none focus-visible:ring-0 focus-visible:ring-offset-0 dark:bg-transparent"
        placeholder={value.length === 0 ? placeholder : ''}
      />
    </div>
  );
}
