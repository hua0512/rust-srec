import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { Activity, Film, Workflow, type LucideIcon } from 'lucide-react';

export interface SectionTab {
  to: string;
  label: MessageDescriptor;
}

interface AppSection {
  title: MessageDescriptor;
  icon: LucideIcon;
  /** The first tab is the page the menu entry opens. */
  tabs: readonly [SectionTab, ...SectionTab[]];
}

/**
 * Menu entries whose pages share a title and a row of tabs. The addresses of
 * those pages predate the sections, so they do not nest under one path:
 * bookmarks and the links in notifications rely on them.
 */
export const APP_SECTIONS = {
  recordings: {
    title: msg`Recordings`,
    icon: Film,
    tabs: [
      { to: '/sessions', label: msg`Recordings` },
      { to: '/pipeline/outputs', label: msg`Files` },
    ],
  },
  activity: {
    title: msg`Activity`,
    icon: Activity,
    tabs: [
      { to: '/pipeline/jobs', label: msg`Jobs` },
      { to: '/notifications/events', label: msg`Events` },
    ],
  },
  postProcessing: {
    title: msg`Post-processing`,
    icon: Workflow,
    tabs: [
      { to: '/pipeline/recipes', label: msg`Recipes` },
      { to: '/pipeline/workflows', label: msg`Workflows` },
      { to: '/pipeline/presets', label: msg`Action presets` },
    ],
  },
} as const satisfies Record<string, AppSection>;

export type AppSectionId = keyof typeof APP_SECTIONS;

/** Whether `pathname` is `path` or a page below it. */
export function isWithinPath(pathname: string, path: string): boolean {
  return pathname === path || pathname.startsWith(`${path}/`);
}

/** Pages that belong to a section without having a tab of their own. */
const EXTRA_SECTION_PATHS: Record<string, AppSectionId> = {
  '/pipeline/executions': 'activity',
  '/pipeline/review': 'postProcessing',
};

export function getSectionId(pathname: string): AppSectionId | undefined {
  for (const [path, id] of Object.entries(EXTRA_SECTION_PATHS)) {
    if (isWithinPath(pathname, path)) return id;
  }
  return (Object.keys(APP_SECTIONS) as AppSectionId[]).find((id) =>
    APP_SECTIONS[id].tabs.some((tab) => isWithinPath(pathname, tab.to)),
  );
}

/**
 * Whether a page is shown with the settings menu. Notification channels and
 * system health are settings pages with addresses outside `/config`, while
 * the event log below `/notifications` belongs to Activity.
 */
export function isSettingsPath(pathname: string): boolean {
  return (
    isWithinPath(pathname, '/config') ||
    isWithinPath(pathname, '/system') ||
    (isWithinPath(pathname, '/notifications') &&
      getSectionId(pathname) === undefined)
  );
}
