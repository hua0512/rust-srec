import type { ComponentProps } from 'react';
import { Link, useLocation } from '@tanstack/react-router';
import { useLingui } from '@lingui/react';

import { CriticalEventsDot } from '@/components/notifications/critical-events-dot';
import { DashboardHeader } from '@/components/shared/dashboard-header';
import {
  PAGE_TAB,
  PageTabLabel,
  PageTabs,
} from '@/components/shared/page-tabs';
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
    <PageTabs aria-label={i18n._(title)}>
      {tabs.map((tab: SectionTab) => (
        <Link
          key={tab.to}
          to={tab.to}
          aria-current={isWithinPath(pathname, tab.to) ? 'page' : undefined}
          className={PAGE_TAB}
        >
          <PageTabLabel>
            {i18n._(tab.label)}
            {tab.to === '/notifications/events' && (
              <CriticalEventsDot className="-top-0.5 -right-2.5" />
            )}
          </PageTabLabel>
        </Link>
      ))}
    </PageTabs>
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
