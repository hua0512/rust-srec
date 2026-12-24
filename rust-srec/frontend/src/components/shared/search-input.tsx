import { Input } from '@/components/ui/input';
import { Search } from 'lucide-react';
import { useEffect, useRef, useState, memo } from 'react';

interface SearchInputProps {
  defaultValue?: string;
  onSearch: (value: string) => void;
  placeholder?: string;
  /** Accessible name; defaults to the placeholder, which screen readers do not announce as one. */
  'aria-label'?: string;
  className?: string;
}

export const SearchInput = memo(
  ({
    defaultValue = '',
    onSearch,
    placeholder,
    'aria-label': ariaLabel,
    className,
  }: SearchInputProps) => {
    const [value, setValue] = useState(defaultValue);
    const [isComposing, setIsComposing] = useState(false);

    // `defaultValue` answers every search with a delay, as the page applies it
    // through the URL. Only a value that was not sent from here, such as
    // cleared filters, may replace what the user has typed in the meantime.
    const [applied, setApplied] = useState(defaultValue);
    const [sent, setSent] = useState<string[]>([]);
    if (applied !== defaultValue) {
      setApplied(defaultValue);
      const answered = sent.indexOf(defaultValue);
      if (answered >= 0) {
        setSent(sent.slice(answered + 1));
      } else {
        setSent([]);
        if (!isComposing) setValue(defaultValue);
      }
    }

    const search = (text: string) => {
      if (text !== defaultValue) setSent((earlier) => [...earlier, text]);
      onSearch(text);
    };
    // Pages that render on every progress message pass a new callback each
    // time, which must not start the wait below over.
    const latestSearch = useRef(search);
    useEffect(() => {
      latestSearch.current = search;
    });

    // Handle debounced search
    useEffect(() => {
      if (isComposing || value === defaultValue) return;

      const timer = setTimeout(() => latestSearch.current(value), 400);

      return () => clearTimeout(timer);
    }, [value, isComposing, defaultValue]);

    return (
      <div className={`relative w-full ${className}`}>
        <Search
          aria-hidden="true"
          className="absolute left-3 top-1/2 -translate-y-1/2 h-4 w-4 text-muted-foreground"
        />
        <Input
          type="search"
          placeholder={placeholder}
          aria-label={ariaLabel ?? placeholder}
          value={value}
          onChange={(e) => setValue(e.target.value)}
          onCompositionStart={() => setIsComposing(true)}
          onCompositionEnd={(e) => {
            setIsComposing(false);
            // Set value explicitly on composition end to ensure sync
            const committedValue = (e.target as HTMLInputElement).value;
            setValue(committedValue);
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !isComposing) {
              search(value);
            }
          }}
          className="pl-9 h-9 bg-muted/40 border-border/50 focus:bg-background transition-colors"
        />
      </div>
    );
  },
);
