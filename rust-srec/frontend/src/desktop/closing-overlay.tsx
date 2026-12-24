import { useEffect, useRef } from 'react';
import { Plural, Trans } from '@lingui/react/macro';
import { Loader2 } from 'lucide-react';

/**
 * Covers the page while the backend finishes its recordings. As a modal dialog
 * it also covers the page's own dialogs and keeps every control behind it from
 * being used.
 */
export function ClosingOverlay({
  activeRecordings,
}: {
  activeRecordings: number;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = dialogRef.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);

  return (
    <dialog
      ref={dialogRef}
      // Escape must not close it.
      {...{ closedby: 'none' }}
      onCancel={(event) => event.preventDefault()}
      role="alertdialog"
      aria-labelledby="desktop-closing-title"
      aria-describedby="desktop-closing-description"
      className="m-auto w-full max-w-md rounded-xl border border-border bg-card p-6 text-card-foreground shadow-2xl backdrop:bg-background/90 focus:outline-none"
    >
      <div className="flex flex-col items-center gap-4 text-center">
        <div className="flex size-12 items-center justify-center rounded-full bg-primary/10 text-primary">
          <Loader2 className="size-6 animate-spin" aria-hidden="true" />
        </div>
        <div className="space-y-2">
          <h2
            id="desktop-closing-title"
            className="text-lg font-semibold tracking-tight text-foreground"
          >
            {activeRecordings > 0 ? (
              <Trans>Finishing recordings…</Trans>
            ) : (
              <Trans>Closing the recorder…</Trans>
            )}
          </h2>
          <p
            id="desktop-closing-description"
            className="text-sm leading-relaxed text-muted-foreground"
          >
            {activeRecordings > 0 ? (
              <Plural
                value={activeRecordings}
                one="# recording is saved before the recorder closes."
                other="# recordings are saved before the recorder closes."
              />
            ) : (
              <Trans>This takes a moment.</Trans>
            )}
          </p>
        </div>
      </div>
    </dialog>
  );
}
