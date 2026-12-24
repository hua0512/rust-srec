import type { ComponentProps } from 'react';
import { Link, useLocation } from '@tanstack/react-router';
import { useLingui } from '@lingui/react';

import { CriticalEventsDot } from '@/components/notifications/critical-events-dot';
import { DashboardHeader } from '@/components/shared/dashboard-header';
import {
  APP_SECTIONS,
  isWithinPath,
  type AppSectionId,
  type SectionTab,
} from '@/lib/app-sections';

/** Links between the pages of a section, with the current one underlined. */
function SectionTabs({ section }: { section: AppSectionId }) {
  const { i18n } = useLingui();
  const pathname = useLocation({ select: (location) => location.pathname });
  const { title, tabs } = APP_SECTIONS[section];

  return (
    <nav
      aria-label={i18n._(title)}
      className="flex gap-1 overflow-x-auto no-scrollbar"
    >
      {tabs.map((tab: SectionTab) => (
        <Link
          key={tab.to}
          to={tab.to}
          aria-current={isWithinPath(pathname, tab.to) ? 'page' : undefined}
          className="group/tab relative shrink-0 rounded-t-md px-3.5 pt-2 pb-3 text-sm font-medium text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-inset focus-visible:ring-ring/50 aria-[current=page]:text-foreground"
        >
          <span className="relative">
            {i18n._(tab.label)}
            {tab.to === '/notifications/events' && (
              <CriticalEventsDot className="-top-0.5 -right-2.5" />
            )}
          </span>
          <span
            aria-hidden="true"
            className="absolute inset-x-2.5 bottom-0 hidden h-0.5 rounded-t-full bg-primary group-aria-[current=page]/tab:block"
          />
        </Link>
      ))}
    </nav>
  );
}

type SectionHeaderProps = Omit<
  ComponentProps<typeof DashboardHeader>,
  'icon' | 'title' | 'tabs'
> & { section: AppSectionId };

/** Page header of a section: its name and tabs, then what the page adds. */
export function SectionHeader({ section, ...props }: SectionHeaderProps) {
  const { i18n } = useLingui();
  const { title, icon } = APP_SECTIONS[section];

  return (
    <DashboardHeader
      icon={icon}
      title={i18n._(title)}
      tabs={<SectionTabs section={section} />}
      {...props}
    />
  );
}
