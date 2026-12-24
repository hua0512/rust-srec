import { useEffect, useId, useRef, useState } from 'react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Plural, Trans } from '@lingui/react/macro';
import { Loader2 } from 'lucide-react';

import { Button } from '@/components/ui/button';

import { desktopInitialState, onDesktopEvent } from './bridge';
import type { CloseRequest } from './bridge-types';
import { answerCloseRequest } from './desktop-settings';
import { isMac } from './platform';
import { PictureChoice, WindowPicture } from './window-picture';

/**
 * Asks once what the close button does. The shell keeps the window open until
 * it gets an answer.
 */
export function CloseChoiceDialog() {
  const { i18n } = useLingui();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const radioName = useId();
  const [{ activeRecordings: recordings, tray }, setRequest] =
    useState<CloseRequest>({ activeRecordings: 0, tray: true });
  const [keep, setKeep] = useState(true);
  const [closing, setClosing] = useState(false);
  const remote = desktopInitialState()?.backendMode === 'remote';

  useEffect(
    () =>
      onDesktopEvent('close-requested', (payload) => {
        const dialog = dialogRef.current;
        if (!dialog || dialog.open) return;
        setRequest(payload as CloseRequest);
        setKeep(true);
        setClosing(false);
        dialog.showModal();
      }),
    [],
  );

  const answer = (choice: boolean | null) => {
    setClosing(choice !== null);
    answerCloseRequest(choice)
      .catch((error: unknown) =>
        console.warn('[desktop] could not close the window:', error),
      )
      // Quitting goes on behind it and covers it with a page of its own.
      .finally(() => dialogRef.current?.close());
  };

  const mac = isMac();
  return (
    <dialog
      ref={dialogRef}
      aria-labelledby="desktop-close-title"
      aria-describedby="desktop-close-description"
      onCancel={(event) => {
        event.preventDefault();
        if (!closing) answer(null);
      }}
      // Not a click outside for the page's own dialogs.
      onPointerDown={(event) => event.stopPropagation()}
      className="pointer-events-auto m-auto max-h-[calc(100dvh-2rem)] w-[36rem] max-w-[calc(100vw-2rem)] overflow-y-auto overscroll-contain rounded-3xl border border-border bg-popover p-6.5 text-popover-foreground shadow-2xl backdrop:bg-black/60 open:animate-in open:duration-150 open:fade-in-0 motion-safe:open:zoom-in-95"
    >
      <h2
        id="desktop-close-title"
        className="text-[1.45rem] leading-tight font-bold tracking-tight"
      >
        {remote ? (
          <Trans>Keep Rust-Srec open after closing?</Trans>
        ) : (
          <Trans>Keep recording after closing?</Trans>
        )}
      </h2>
      <p
        id="desktop-close-description"
        className="mt-1.5 text-[0.9rem] text-muted-foreground"
      >
        {remote ? (
          <Trans>Your server goes on recording either way.</Trans>
        ) : recordings > 0 ? (
          <Plural
            value={recordings}
            one="# recording is running."
            other="# recordings are running."
          />
        ) : (
          <Trans>Nothing is recording right now.</Trans>
        )}{' '}
        <Trans>
          Rust-Srec remembers your choice. You can change it in the settings.
        </Trans>
      </p>
      <fieldset
        disabled={closing}
        aria-label={i18n._(msg`When I close the window`)}
        className="mt-5 grid grid-cols-2 gap-3.5"
      >
        <PictureChoice
          name={radioName}
          checked={keep}
          autoFocus
          onChoose={() => setKeep(true)}
          picture={
            <WindowPicture window="leaving" tray={tray} taskbar={!tray} />
          }
        >
          <span className="mt-3 block font-semibold text-foreground">
            {remote ? (
              <Trans>Keep it open</Trans>
            ) : (
              <Trans>Keep recording</Trans>
            )}
          </span>
          <span className="mt-0.5 block text-[0.82rem] text-muted-foreground">
            {!tray ? (
              <Trans>Rust-Srec stays minimized</Trans>
            ) : mac ? (
              <Trans>Rust-Srec stays in the menu bar</Trans>
            ) : (
              <Trans>Rust-Srec stays in the tray</Trans>
            )}
          </span>
        </PictureChoice>
        <PictureChoice
          name={radioName}
          checked={!keep}
          onChoose={() => setKeep(false)}
          picture={<WindowPicture />}
        >
          <span className="mt-3 block font-semibold text-foreground">
            <Trans>Quit</Trans>
          </span>
          <span className="mt-0.5 block text-[0.82rem] text-muted-foreground">
            {remote ? (
              <Trans>No more notifications</Trans>
            ) : (
              <Trans>Saves and stops recording</Trans>
            )}
          </span>
        </PictureChoice>
      </fieldset>
      <div className="mt-6 flex justify-end gap-2.5">
        <Button variant="ghost" disabled={closing} onClick={() => answer(null)}>
          <Trans>Cancel</Trans>
        </Button>
        <Button disabled={closing} onClick={() => answer(keep)}>
          {closing && (
            <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
          )}
          <Trans>Close window</Trans>
        </Button>
      </div>
    </dialog>
  );
}
