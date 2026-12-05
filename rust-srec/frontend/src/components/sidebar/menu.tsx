import * as React from 'react';
import { useLocation } from '@tanstack/react-router';
import { useLingui } from '@lingui/react';

import { CollapseMenuButton } from '@/components/sidebar/collapse-menu-button';
import {
  SidebarGroupHeader,
  SidebarNavItem,
} from '@/components/sidebar/sidebar-nav-item';
import { NotificationBadge } from '@/components/ui/notification-badge';
import { ScrollArea } from '@/components/ui/scroll-area';
import { useNotificationDot } from '@/hooks/use-notification-dot';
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
  const menuList = React.useMemo(
    () => getMenuList(pathname, i18n),
    [pathname, i18n],
  );

  const { hasCriticalDot, isPending } = useNotificationDot();
  // No badge until the first fetch settles, so a dot that is already on at
  // page load (or when the mobile sheet mounts) just appears.
  const dot = isPending ? undefined : hasCriticalDot;

  // A mount-time slide-in would replay whenever the menu mounts (e.g. the
  // mobile drawer). Instead, slide only when the dot turns on while this
  // menu is mounted, and keep the flag until the slide finishes
  // so an unrelated re-render can't cut it short. Derived during render: an
  // effect would paint the dot in place for a frame before it slides.
  const [prevDot, setPrevDot] = React.useState(dot);
  const [dotEntering, setDotEntering] = React.useState(false);
  if (dot !== prevDot) {
    setPrevDot(dot);
    setDotEntering(prevDot === false && dot === true);
  }
  const handleDotEntered = React.useCallback(() => setDotEntering(false), []);

  return (
    <ScrollArea className={className}>
      <nav className="mt-4 w-full">
        <ul className="flex flex-col items-start space-y-1 pb-4">
          {menuList.map(({ groupLabel, menus }, index) => (
            <li className={cn('w-full', groupLabel && 'pt-6')} key={index}>
              {groupLabel ? (
                <SidebarGroupHeader
                  label={groupLabel}
                  isOpen={isOpen}
                  tooltipSide={tooltipSide}
                />
              ) : (
                <div className="pb-2" />
              )}
              {menus.map(({ href, label, icon, active, submenus }, menuIndex) =>
                !submenus || submenus.length === 0 ? (
                  <SidebarNavItem
                    key={menuIndex}
                    href={href}
                    label={label}
                    tooltipLabel={label}
                    icon={icon}
                    isActive={
                      active === undefined ? pathname.startsWith(href) : active
                    }
                    isOpen={isOpen}
                    onNavigate={onNavigate}
                    tooltipSide={tooltipSide}
                    iconBadge={
                      href === '/notifications' && dot !== undefined ? (
                        <NotificationBadge
                          open={dot}
                          entering={dotEntering}
                          onEntered={handleDotEntered}
                          className="-top-1 -right-1"
                        >
                          <span className="rs-notification-ping absolute h-3 w-3 rounded-full bg-red-500/60 blur-[1px]" />
                          <span className="relative h-2 w-2 rounded-full bg-red-500 ring-2 ring-background shadow-[0_0_10px_rgba(239,68,68,0.6)]" />
                        </NotificationBadge>
                      ) : undefined
                    }
                  />
                ) : (
                  <div className="w-full" key={menuIndex}>
                    <CollapseMenuButton
                      icon={icon}
                      label={label}
                      submenus={submenus}
                      isOpen={isOpen}
                      onNavigate={onNavigate}
                      tooltipSide={tooltipSide}
                    />
                  </div>
                ),
              )}
            </li>
          ))}
        </ul>
      </nav>
    </ScrollArea>
  );
}

export const Menu = React.memo(MenuComponent);
