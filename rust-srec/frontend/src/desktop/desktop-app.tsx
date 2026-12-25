import { useEffect, useState, type ReactNode } from 'react';
import { I18nProvider, useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import type { I18n } from '@lingui/core';
import { RouterProvider } from '@tanstack/react-router';
import { Loader2 } from 'lucide-react';

import type { getRouter } from '@/router.desktop';

import { useBackendState } from './backend-state';
import {
  desktopInitialState,
  invokeDesktop,
  isDesktopRuntime,
  onDesktopEvent,
} from './bridge';
import type { OpenTarget, ReleaseRequest } from './bridge-types';
import { CloseChoiceDialog } from './close-choice-dialog';
import { ClosingOverlay } from './closing-overlay';
import { DesktopErrorBoundary } from './desktop-error-boundary';
import { DesktopUpdateListener } from './desktop-update-listener';
import { FindBar } from './find-bar';
import { FirstContent, reportFirstContent } from './first-content';
import { FirstRun } from './first-run';
import { canReleasePage } from './page-release';
import { RecorderStoppedPage } from './recorder-stopped';
import { StartFailedPage } from './start-failed';
import { StartingScreen } from './starting-screen';

type DesktopRouter = ReturnType<typeof getRouter>;

/** A start that is over sooner shows no screen of its own. */
const STARTING_SCREEN_DELAY_MS = 1_000;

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
  await openPage(
    router,
    (await invokeDesktop('take_open_target')) as OpenTarget | null,
  );
}

async function openPage(
  router: DesktopRouter,
  target: OpenTarget | null,
): Promise<void> {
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

/**
 * Keeps a crash to the pages. The question before closing and the closing
 * overlay are outside of it, so the window can still be closed properly.
 */
function CrashBoundary({ children }: { children: ReactNode }) {
  const { i18n } = useLingui();
  return (
    <DesktopErrorBoundary locale={i18n.locale}>{children}</DesktopErrorBoundary>
  );
}

function Pages({
  router,
  firstStreamer,
}: {
  router: DesktopRouter;
  /** The one the user just added on the first-run page. */
  firstStreamer: string | null;
}) {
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
  useEffect(
    () =>
      onDesktopEvent('release-requested', (payload) => {
        const { id } = payload as ReleaseRequest;
        invokeDesktop('answer_release_request', {
          id,
          idle: canReleasePage(router),
        }).catch((error: unknown) =>
          console.warn('[desktop] could not answer the shell:', error),
        );
      }),
    [router],
  );
  useEffect(() => {
    if (firstStreamer === null) return;
    void openPage(router, { streamerId: firstStreamer, sessionId: null });
  }, [router, firstStreamer]);
  return (
    <>
      <CrashBoundary>
        <RouterProvider router={router} />
      </CrashBoundary>
      <DesktopUpdateListener />
      <CloseChoiceDialog />
      <FindBar />
    </>
  );
}

/** The pages, or the first-run page as long as the user is not done with it. */
function Opened({ router }: { router: DesktopRouter }) {
  const [setupDone, setSetupDone] = useState(
    () => desktopInitialState()?.setupDone ?? true,
  );
  const [firstStreamer, setFirstStreamer] = useState<string | null>(null);
  if (setupDone) return <Pages router={router} firstStreamer={firstStreamer} />;
  return (
    <CrashBoundary>
      <FirstContent>
        <FirstRun
          queryClient={router.options.context.queryClient}
          onDone={(streamerId) => {
            setFirstStreamer(streamerId);
            setSetupDone(true);
          }}
        />
      </FirstContent>
    </CrashBoundary>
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
        <StartFailedPage failure={state.failure} />
      </FirstContent>
    );
  }
  if (state.phase === 'stopped') {
    return (
      <FirstContent key="stopped">
        <RecorderStoppedPage {...state} />
      </FirstContent>
    );
  }
  // The shell loads the page again after a start from the beginning.
  if (state.phase === 'starting') {
    return <DelayedStartingScreen progress={state.progress} />;
  }
  const closing = state.phase === 'closing';
  return (
    <>
      {opened ? (
        <Opened router={router} />
      ) : (
        !closing && <DelayedStartingScreen progress={null} />
      )}
      {state.phase === 'restarting' && opened && <RestartingNotice />}
      {closing && <ClosingOverlay {...state} />}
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
