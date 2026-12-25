import * as React from 'react';
import { useLocation } from '@tanstack/react-router';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  Archive,
  BadgeCheck,
  Bell,
  Cpu,
  Globe,
  HeartPulse,
  KeyRound,
  LayoutTemplate,
  Monitor,
  Network,
  Palette,
  Share2,
  Terminal,
  type LucideIcon,
} from 'lucide-react';

import {
  SidebarGroupHeader,
  SidebarNavItem,
} from '@/components/sidebar/sidebar-nav-item';
import { ScrollArea } from '@/components/ui/scroll-area';
import { useHasBackendCapability } from '@/hooks/use-backend-capabilities';
import { cn } from '@/lib/utils';
import { isDesktopRuntime } from '@/desktop/bridge';

interface SettingsMenuProps {
  isOpen: boolean;
  className?: string;
  onNavigate?: () => void;
  tooltipSide?: 'left' | 'right';
}

interface SettingsNavItem {
  title: string;
  href: string;
  icon: LucideIcon;
}

interface SettingsNavGroup {
  id: string;
  label: string;
  items: SettingsNavItem[];
}

function SettingsMenuComponent({
  isOpen,
  className,
  onNavigate,
  tooltipSide = 'right',
}: SettingsMenuProps) {
  const { i18n } = useLingui();
  const pathname = useLocation({
    select: (location) => location.pathname,
  });
  const hasLicenseManagement = useHasBackendCapability('license_management');
  const isDesktop = isDesktopRuntime();

  const groups = React.useMemo<SettingsNavGroup[]>(
    () => [
      {
        id: 'recording',
        label: i18n._(
          msg({ message: 'Recording', context: 'settings-nav-group' }),
        ),
        items: [
          {
            title: i18n._(msg`Global`),
            href: '/config/global',
            icon: Globe,
          },
          {
            title: i18n._(msg`Platforms`),
            href: '/config/platforms',
            icon: Share2,
          },
          {
            title: i18n._(msg`Templates`),
            href: '/config/templates',
            icon: LayoutTemplate,
          },
          {
            title: i18n._(msg`Engines`),
            href: '/config/engines',
            icon: Cpu,
          },
        ],
      },
      {
        id: 'system',
        label: i18n._(
          msg({ message: 'System', context: 'settings-nav-group' }),
        ),
        items: [
          {
            title: i18n._(msg`Notifications`),
            href: '/notifications',
            icon: Bell,
          },
          {
            title: i18n._(msg`Proxies`),
            href: '/config/proxies',
            icon: Network,
          },
          {
            title: i18n._(msg`API Keys`),
            href: '/config/api-keys',
            icon: KeyRound,
          },
          {
            title: i18n._(msg`Logging`),
            href: '/config/logging',
            icon: Terminal,
          },
          {
            title: i18n._(msg`Backup & Restore`),
            href: '/config/backup',
            icon: Archive,
          },
          {
            title: i18n._(msg`System Health`),
            href: '/system/health',
            icon: HeartPulse,
          },
          ...(hasLicenseManagement
            ? [
                {
                  title: i18n._(msg`License`),
                  href: '/config/license',
                  icon: BadgeCheck,
                },
              ]
            : []),
        ],
      },
      {
        id: 'preferences',
        label: i18n._(
          msg({ message: 'Preferences', context: 'settings-nav-group' }),
        ),
        items: [
          {
            title: i18n._(msg`Appearance & Language`),
            href: '/config/theme',
            icon: Palette,
          },
          ...(isDesktop
            ? [
                {
                  title: i18n._(msg`Desktop`),
                  href: '/config/desktop',
                  icon: Monitor,
                },
              ]
            : []),
        ],
      },
    ],
    [i18n, hasLicenseManagement, isDesktop],
  );

  return (
    <ScrollArea className={className}>
      <nav aria-label={i18n._(msg`Settings`)} className="pt-2 pb-4 w-full">
        <ul className="flex flex-col items-start space-y-1">
          {groups.map((group, groupIndex) => (
            <li
              key={group.id}
              className={cn('w-full', groupIndex > 0 && 'pt-4')}
            >
              <SidebarGroupHeader
                label={group.label}
                isOpen={isOpen}
                tooltipSide={tooltipSide}
                density="compact"
              />
              {group.items.map((item) => (
                <SidebarNavItem
                  key={item.href}
                  href={item.href}
                  label={item.title}
                  tooltipLabel={item.title}
                  icon={item.icon}
                  isActive={
                    pathname === item.href ||
                    pathname.startsWith(`${item.href}/`)
                  }
                  isOpen={isOpen}
                  density="compact"
                  onNavigate={onNavigate}
                  tooltipSide={tooltipSide}
                />
              ))}
            </li>
          ))}
        </ul>
      </nav>
    </ScrollArea>
  );
}

export const SettingsMenu = React.memo(SettingsMenuComponent);
