import React from 'react';
import { AlertCircle } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';

import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Textarea } from '@/components/ui/textarea';
import { parseImportedThemeCss } from '@/lib/theme-css';
import type { ImportedTheme } from '@/types/theme-customizer';

interface ImportModalProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onImport: (theme: ImportedTheme) => void;
}

export function ImportModal({
  open,
  onOpenChange,
  onImport,
}: ImportModalProps) {
  const { i18n } = useLingui();
  const [importText, setImportText] = React.useState('');
  const [errorMessage, setErrorMessage] = React.useState<string | null>(null);

  const handleOpenChange = (nextOpen: boolean) => {
    if (!nextOpen) {
      setErrorMessage(null);
    }
    onOpenChange(nextOpen);
  };

  const processImport = () => {
    const { theme, count } = parseImportedThemeCss(importText);

    if (count === 0) {
      setErrorMessage(
        i18n._(
          msg`No valid CSS variables found. Include a :root or .dark block with --variable: value declarations.`,
        ),
      );
      return;
    }

    try {
      onImport(theme);
    } catch (error) {
      // Persisting the theme can fail, e.g. when storage is full; keep the
      // dialog open with the text so nothing is lost.
      console.error('Error importing theme:', error);
      setErrorMessage(
        i18n._(msg`Failed to save imported theme. Check browser storage.`),
      );
      return;
    }

    setErrorMessage(null);
    onOpenChange(false);
    setImportText('');
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange} modal={true}>
      <DialogContent className="max-w-4xl w-[90vw]">
        <DialogHeader>
          <DialogTitle>
            <Trans>Import Custom CSS</Trans>
          </DialogTitle>
          <DialogDescription>
            <Trans>
              Paste your CSS theme below. Include both <code>:root</code> (light
              mode) and <code>.dark</code> (dark mode) sections with CSS
              variables like <code>--primary</code>, <code>--background</code>,
              etc. The theme will automatically switch between light and dark
              modes.
            </Trans>
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4">
          <div className="space-y-2">
            <Textarea
              aria-label={i18n._(msg`Import Custom CSS`)}
              aria-invalid={errorMessage !== null}
              className="max-h-[400px] min-h-[300px] font-mono text-sm text-foreground overflow-y-auto resize-none"
              placeholder={`:root {
  --background: oklch(0.99 0.005 95);
  --foreground: oklch(0.18 0.01 95);
  --primary: #3e2723;
  /* And more */
}
.dark {
  --background: oklch(0.15 0.01 260);
  --foreground: hsl(37.5 36.4% 95.7%);
  --primary: rgb(46, 125, 50);
  /* And more */
}`}
              value={importText}
              onChange={(e) => {
                setImportText(e.target.value);
                if (errorMessage) setErrorMessage(null);
              }}
            />
            {errorMessage ? (
              <p
                role="alert"
                className="flex items-center gap-1.5 text-xs text-destructive"
              >
                <AlertCircle className="size-3.5 shrink-0" aria-hidden="true" />
                <span>{errorMessage}</span>
              </p>
            ) : null}
          </div>
          <div className="flex gap-2 justify-end">
            <Button
              variant="outline"
              onClick={() => handleOpenChange(false)}
              className="cursor-pointer"
            >
              <Trans>Cancel</Trans>
            </Button>
            <Button
              onClick={processImport}
              disabled={!importText.trim()}
              className="cursor-pointer"
            >
              <Trans>Import Theme</Trans>
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
