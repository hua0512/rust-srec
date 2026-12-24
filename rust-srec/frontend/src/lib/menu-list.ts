import { Download, House, Play, Users, type LucideIcon } from 'lucide-react';
import { msg } from '@lingui/core/macro';
import type { I18n } from '@lingui/core';

import {
  APP_SECTIONS,
  getSectionId,
  isWithinPath,
  type AppSectionId,
} from '@/lib/app-sections';

export interface MenuItem {
  href: string;
  label: string;
  icon: LucideIcon;
  active: boolean;
  /** Carries the dot for unread critical events. */
  showsCriticalDot?: boolean;
}

interface MenuGroup {
  label?: string;
  items: MenuItem[];
}

export function getMenuList(pathname: string, i18n: I18n): MenuGroup[] {
  const page = (href: string, label: string, icon: LucideIcon): MenuItem => ({
    href,
    label,
    icon,
    active: isWithinPath(pathname, href),
  });
  const currentSection = getSectionId(pathname);
  const section = (id: AppSectionId): MenuItem => ({
    href: APP_SECTIONS[id].tabs[0].to,
    label: i18n._(APP_SECTIONS[id].title),
    icon: APP_SECTIONS[id].icon,
    active: currentSection === id,
  });

  return [
    {
      items: [
        page('/dashboard', i18n._(msg`Home`), House),
        page('/streamers', i18n._(msg`Streamers`), Users),
        section('recordings'),
        { ...section('activity'), showsCriticalDot: true },
        section('postProcessing'),
      ],
    },
    {
      label: i18n._(msg({ message: 'Tools', context: 'nav-group' })),
      items: [
        page('/player', i18n._(msg`Watch a stream`), Play),
        page('/downloads', i18n._(msg`Download a link`), Download),
      ],
    },
  ];
}
