import * as React from 'react';
import { X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { cssColorToHex, sanitizeCssVarValue } from '@/lib/theme-css';

const DRAG_COMMIT_INTERVAL_MS = 50;

interface ColorPickerProps {
  label: string;
  cssVar: string;
  value: string;
  /**
   * Identity of the theme currently applied to the document (base, preset or
   * imported theme, and light/dark). Changing it re-reads the computed
   * variable, so the swatch follows the theme even while `value` stays empty.
   */
  themeKey: string;
  onChange: (cssVar: string, value: string) => void;
  resetLabel?: string;
}

export const ColorPicker = React.memo(function ColorPicker({
  label,
  cssVar,
  value,
  themeKey,
  onChange,
  resetLabel = 'Reset',
}: ColorPickerProps) {
  const [computedValue, setComputedValue] = React.useState('');
  const [draft, setDraft] = React.useState<string | null>(null);
  const [invalidText, setInvalidText] = React.useState(false);

  const pendingColorRef = React.useRef<string | null>(null);
  const throttleTimerRef = React.useRef<ReturnType<typeof setTimeout> | null>(
    null,
  );
  const lastCommitAtRef = React.useRef(0);
  const onChangeRef = React.useRef(onChange);
  onChangeRef.current = onChange;

  const cancelPendingCommit = React.useCallback(() => {
    if (throttleTimerRef.current !== null) {
      clearTimeout(throttleTimerRef.current);
      throttleTimerRef.current = null;
    }
    pendingColorRef.current = null;
  }, []);

  const flushPendingCommit = React.useCallback(() => {
    if (throttleTimerRef.current !== null) {
      clearTimeout(throttleTimerRef.current);
      throttleTimerRef.current = null;
    }
    if (pendingColorRef.current !== null) {
      const next = pendingColorRef.current;
      pendingColorRef.current = null;
      lastCommitAtRef.current = Date.now();
      onChangeRef.current(cssVar, next);
    }
  }, [cssVar]);

  React.useEffect(() => flushPendingCommit, [flushPendingCommit]);

  // Clear local editing draft whenever the active theme or persisted value changes externally.
  React.useEffect(() => {
    setDraft(null);
    setInvalidText(false);
  }, [themeKey, value]);

  // Read in a passive effect rather than during render: the server has no
  // computed styles, so a resolved colour in the first client render would not
  // match the server markup. Passive effects also flush after every layout
  // effect of the commit, which is where theme-provider swaps the light/dark
  // class on <html>; the user-theme <style> element is written synchronously
  // from the theme-settings store subscription, i.e. before the render this
  // effect belongs to. Both inputs are therefore settled by the time it runs.
  React.useEffect(() => {
    if (value) {
      setComputedValue('');
      return;
    }
    const raw = getComputedStyle(document.documentElement)
      .getPropertyValue(cssVar)
      .trim();
    const varMatch = raw.match(/^var\((--[\w-]+)\)$/);
    const resolved = varMatch
      ? getComputedStyle(document.documentElement)
          .getPropertyValue(varMatch[1])
          .trim() || raw
      : raw;
    setComputedValue(resolved);
  }, [cssVar, themeKey, value]);

  // An explicit override (or active in-flight drag/edit) wins over the theme's own value.
  const resolvedValue = draft ?? (value || computedValue);

  const handleColorChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const next = e.target.value;
    setDraft(next);
    setInvalidText(false);

    // Leading + trailing throttle avoids 60Hz synchronous localStorage writes
    // while dragging the native color picker, keeping the swatch immediate.
    const now = Date.now();
    const elapsed = now - lastCommitAtRef.current;
    if (
      elapsed >= DRAG_COMMIT_INTERVAL_MS &&
      throttleTimerRef.current === null
    ) {
      lastCommitAtRef.current = now;
      pendingColorRef.current = null;
      onChangeRef.current(cssVar, next);
      return;
    }

    pendingColorRef.current = next;
    if (throttleTimerRef.current === null) {
      throttleTimerRef.current = setTimeout(
        flushPendingCommit,
        Math.max(0, DRAG_COMMIT_INTERVAL_MS - elapsed),
      );
    }
  };

  const handleTextChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const raw = e.target.value;
    setDraft(raw);
    cancelPendingCommit();

    if (!raw.trim()) {
      setInvalidText(false);
      onChangeRef.current(cssVar, '');
      return;
    }

    const sanitized = sanitizeCssVarValue(raw);
    if (sanitized) {
      setInvalidText(false);
      onChangeRef.current(cssVar, sanitized);
    } else {
      setInvalidText(true);
    }
  };

  const handleTextBlur = () => {
    if (invalidText) {
      setDraft(null);
      setInvalidText(false);
    }
  };

  const handleReset = () => {
    cancelPendingCommit();
    setDraft(null);
    setInvalidText(false);
    onChangeRef.current(cssVar, '');
  };

  const sanitizedResolved = resolvedValue
    ? sanitizeCssVarValue(resolvedValue)
    : null;
  const swatchColor = (!invalidText && sanitizedResolved) || 'transparent';
  const colorInputValue = React.useMemo(
    () =>
      sanitizedResolved
        ? (cssColorToHex(sanitizedResolved) ?? '#000000')
        : '#000000',
    [sanitizedResolved],
  );

  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-2">
        <Label
          id={`color-label-${cssVar}`}
          htmlFor={`color-${cssVar}`}
          className="text-xs font-medium"
        >
          {label}
        </Label>
        {value ? (
          <button
            type="button"
            onClick={handleReset}
            title={resetLabel}
            aria-label={`${resetLabel} ${label}`}
            className="inline-flex items-center gap-0.5 text-[11px] text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
          >
            <X className="size-3" aria-hidden="true" />
            <span>{resetLabel}</span>
          </button>
        ) : null}
      </div>
      <div className="flex items-center gap-2">
        <div className="relative">
          <Button
            type="button"
            variant="outline"
            className="h-8 w-8 p-0 overflow-hidden cursor-pointer shrink-0"
            style={{ backgroundColor: swatchColor }}
          >
            <input
              type="color"
              id={`color-${cssVar}`}
              value={colorInputValue}
              onChange={handleColorChange}
              onBlur={flushPendingCommit}
              className="absolute inset-0 w-full h-full opacity-0 cursor-pointer"
            />
          </Button>
        </div>
        <Input
          type="text"
          placeholder={`${cssVar} value`}
          aria-labelledby={`color-label-${cssVar}`}
          aria-invalid={invalidText}
          value={resolvedValue}
          onChange={handleTextChange}
          onBlur={handleTextBlur}
          className="h-8 text-xs font-mono flex-1"
        />
      </div>
    </div>
  );
});
