import * as React from 'react';
import { useLocation } from '@tanstack/react-router';
import { useLingui } from '@lingui/react';

import { CriticalEventsDot } from '@/components/notifications/critical-events-dot';
import {
  SidebarGroupHeader,
  SidebarNavItem,
} from '@/components/sidebar/sidebar-nav-item';
import { ScrollArea } from '@/components/ui/scroll-area';
import { getMenuList } from '@/lib/menu-list';
import { cn } from '@/lib/utils';

interface MenuProps {
  isOpen: boolean;
  className?: string;
  onNavigate?: () => void;
  tooltipSide?: 'left' | 'right';
}

function MenuComponent({
  isOpen,
  className,
  onNavigate,
  tooltipSide = 'right',
}: MenuProps) {
  const { i18n } = useLingui();
  const pathname = useLocation({
    select: (location) => location.pathname,
  });
  const groups = React.useMemo(
    () => getMenuList(pathname, i18n),
    [pathname, i18n],
  );

  return (
    <ScrollArea className={className}>
      <nav className="mt-6 w-full">
        <ul className="flex flex-col items-start space-y-1 pb-4">
          {groups.map(({ label, items }, index) => (
            <li className={cn('w-full', label && 'pt-3')} key={index}>
              {label && (
                <SidebarGroupHeader
                  label={label}
                  isOpen={isOpen}
                  tooltipSide={tooltipSide}
                />
              )}
              {items.map((item) => (
                <SidebarNavItem
                  key={item.href}
                  href={item.href}
                  label={item.label}
                  tooltipLabel={item.label}
                  icon={item.icon}
                  isActive={item.active}
                  isOpen={isOpen}
                  onNavigate={onNavigate}
                  tooltipSide={tooltipSide}
                  iconBadge={
                    item.showsCriticalDot ? (
                      <CriticalEventsDot className="-top-1 -right-1" />
                    ) : undefined
                  }
                />
              ))}
            </li>
          ))}
        </ul>
      </nav>
    </ScrollArea>
  );
}

export const Menu = React.memo(MenuComponent);
