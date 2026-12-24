import { useEffect, useState, type ReactNode } from 'react';
import { I18nProvider } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import type { I18n } from '@lingui/core';
import { RouterProvider } from '@tanstack/react-router';
import { Loader2 } from 'lucide-react';

import type { getRouter } from '@/router.desktop';

import { useBackendState } from './backend-state';
import { invokeDesktop, isDesktopRuntime, onDesktopEvent } from './bridge';
import type { OpenTarget } from './bridge-types';
import { ClosingOverlay } from './closing-overlay';
import { DesktopUpdateListener } from './desktop-update-listener';
import {
  createNativeFailure,
  createStoppedFailure,
  FatalScreen,
} from './fatal-screen';
import { StartingScreen } from './starting-screen';

type DesktopRouter = ReturnType<typeof getRouter>;

/** A start that is over sooner shows no screen of its own. */
const STARTING_SCREEN_DELAY_MS = 1_000;

let reported = false;

/** Tells the shell that there is something to see, so it shows the window. */
export function reportFirstContent(): void {
  if (reported || !isDesktopRuntime()) return;
  reported = true;
  invokeDesktop('frontend_ready').catch((error: unknown) => {
    // The shell shows the window anyway after a moment.
    console.warn('[desktop] could not report the first content:', error);
  });
}

/** Reports its content as the first one, once it is on screen. */
export function FirstContent({ children }: { children: ReactNode }) {
  useEffect(reportFirstContent, []);
  return children;
}

function DelayedStartingScreen(
  props: React.ComponentProps<typeof StartingScreen>,
) {
  const [shown, setShown] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setShown(true), STARTING_SCREEN_DELAY_MS);
    return () => clearTimeout(timer);
  }, []);
  if (!shown) return null;
  return (
    <FirstContent>
      <StartingScreen {...props} />
    </FirstContent>
  );
}

function RestartingNotice() {
  return (
    <div
      role="status"
      className="fixed inset-x-0 bottom-4 z-[150] mx-auto flex w-fit max-w-[calc(100vw-2rem)] items-center gap-3 rounded-lg border border-border bg-popover px-4 py-3 text-sm text-popover-foreground shadow-lg"
    >
      <Loader2 className="size-4 shrink-0 animate-spin" aria-hidden="true" />
      <Trans>The recorder ended unexpectedly and is starting again.</Trans>
    </div>
  );
}

/** Goes where a click on a notification or in the tray menu asks to. */
async function followOpenTarget(router: DesktopRouter): Promise<void> {
  const target = (await invokeDesktop('take_open_target')) as OpenTarget | null;
  if (target?.sessionId) {
    await router.navigate({
      to: '/sessions/$sessionId',
      params: { sessionId: target.sessionId },
    });
  } else if (target?.streamerId) {
    await router.navigate({
      to: '/streamers/$id',
      params: { id: target.streamerId },
    });
  }
}

function Pages({ router }: { router: DesktopRouter }) {
  // The first commit may still be waiting for the route's data.
  useEffect(() => router.subscribe('onRendered', reportFirstContent), [router]);
  useEffect(() => {
    if (!isDesktopRuntime()) return;
    const follow = () => {
      followOpenTarget(router).catch((error: unknown) =>
        console.warn('[desktop] could not open what was clicked:', error),
      );
    };
    // The click may have opened the window this page is in.
    follow();
    return onDesktopEvent('open-target', follow);
  }, [router]);
  return (
    <>
      <RouterProvider router={router} />
      <DesktopUpdateListener />
    </>
  );
}

function Content({ router }: { router: DesktopRouter }) {
  const state = useBackendState();
  // The pages stay while the backend comes back, with what the user typed.
  const [opened, setOpened] = useState(state.phase === 'ready');
  if (state.phase === 'ready' && !opened) setOpened(true);

  if (state.phase === 'failed') {
    return (
      <FirstContent key="failed">
        <FatalScreen failure={createNativeFailure(state.failure)} />
      </FirstContent>
    );
  }
  if (state.phase === 'stopped') {
    return (
      <FirstContent key="stopped">
        <FatalScreen failure={createStoppedFailure(state.details)} />
      </FirstContent>
    );
  }
  // The shell loads the page again after a start from the beginning.
  if (state.phase === 'starting') {
    return <DelayedStartingScreen stage={state.stage} />;
  }
  const closing = state.phase === 'closing';
  return (
    <>
      {opened ? (
        <Pages router={router} />
      ) : (
        !closing && <DelayedStartingScreen stage={null} />
      )}
      {state.phase === 'restarting' && opened && <RestartingNotice />}
      {closing && <ClosingOverlay activeRecordings={state.activeRecordings} />}
    </>
  );
}

/** The desktop page: what it shows follows the state of the backend process. */
export function DesktopApp({
  i18n,
  router,
}: {
  i18n: I18n;
  router: DesktopRouter;
}) {
  return (
    <I18nProvider i18n={i18n}>
      <Content router={router} />
    </I18nProvider>
  );
}
