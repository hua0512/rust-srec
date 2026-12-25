import { isPageHeld } from '@/lib/page-hold';
import type { getRouter } from '@/router.desktop';
import type { FileRouteTypes } from '@/routeTree.gen';
import { isRefreshingToken } from '@/server/tokenRefresh';

/**
 * The pages that show what their address names and keep no draft of their own,
 * so opening the address again brings everything back. A page that is not
 * listed is never ended. One with a draft outside of a dialog or a text field
 * needs `usePageHold` before it is added.
 */
const RESTORABLE_ROUTES: ReadonlySet<string> = new Set<FileRouteTypes['id']>([
  '/_authed/_dashboard/dashboard',
  '/_authed/_dashboard/streamers/',
  '/_authed/_dashboard/streamers/$id/',
  '/_authed/_dashboard/sessions/',
  '/_authed/_dashboard/sessions/$sessionId',
  '/_authed/_dashboard/downloads/',
  '/_authed/_dashboard/notifications/',
  '/_authed/_dashboard/notifications/events',
  '/_authed/_dashboard/pipeline/jobs/',
  '/_authed/_dashboard/pipeline/jobs/$jobId',
  '/_authed/_dashboard/pipeline/executions/$pipelineId',
  '/_authed/_dashboard/pipeline/outputs',
  '/_authed/_dashboard/pipeline/presets/',
  '/_authed/_dashboard/pipeline/recipes/',
  '/_authed/_dashboard/pipeline/review',
  '/_authed/_dashboard/pipeline/workflows/',
  '/_authed/_dashboard/config/desktop',
  '/_authed/_dashboard/config/engines/',
  '/_authed/_dashboard/config/platforms/',
  '/_authed/_dashboard/config/templates/',
  '/_authed/_dashboard/system/health',
]);

/**
 * Open dialogs and anything that plays, muted or not. A dialog that closed
 * while the window was hidden stays in the page until its animation can run,
 * and the drawer of the mobile sidebar always does.
 */
const IN_USE = [
  '[role="dialog"]:not([data-state="closed"], [data-drawer="closed"])',
  '[role="alertdialog"]:not([data-state="closed"])',
  'dialog[open]',
  'video',
  'audio',
].join();

/** Inputs that hold no text, and searches, which lists keep in the address. */
const NOT_TYPED = new Set([
  'button',
  'checkbox',
  'color',
  'hidden',
  'image',
  'radio',
  'range',
  'reset',
  'search',
  'submit',
]);

function hasTypedText(): boolean {
  return Array.from(
    document.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>(
      'input, textarea',
    ),
  ).some((field) => field.value !== '' && !NOT_TYPED.has(field.type));
}

/** Whether nothing is lost when the shell ends this page and opens it again. */
export function canReleasePage(router: ReturnType<typeof getRouter>): boolean {
  const { status, matches } = router.state;
  const page = matches.at(-1);
  if (status !== 'idle' || !page || !RESTORABLE_ROUTES.has(page.routeId)) {
    return false;
  }
  // The settings of a streamer are a form in one of the tabs of its page.
  if ('tab' in page.search && page.search.tab === 'settings') return false;
  return (
    !isPageHeld() &&
    !isRefreshingToken() &&
    router.options.context.queryClient.isMutating() === 0 &&
    document.querySelector(IN_USE) === null &&
    !hasTypedText()
  );
}
