import * as React from 'react';
import { Link, useLocation } from '@tanstack/react-router';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { ArrowLeft, Settings } from 'lucide-react';

import { Menu } from '@/components/sidebar/menu';
import { SettingsMenu } from '@/components/sidebar/settings-menu';
import { SidebarNavItem } from '@/components/sidebar/sidebar-nav-item';
import { SidebarToggle } from '@/components/sidebar/sidebar-toggle';
import { UserMenu } from '@/components/sidebar/user-menu';
import { Button } from '@/components/ui/button';
import { Sidebar, useSidebar } from '@/components/ui/sidebar';
import { cn } from '@/lib/utils';

function AppSidebarBrand({
  isOpen,
  onNavigate,
}: {
  isOpen: boolean;
  onNavigate: () => void;
}) {
  return (
    <Button
      className={cn(
        'w-full justify-start mb-4 bg-transparent hover:bg-transparent transition-[padding] duration-(--sidebar-duration) ease-(--sidebar-ease)',
        isOpen ? 'px-4' : 'pl-[calc(var(--sidebar-rail)/2-1.25rem)] pr-0',
      )}
      variant="link"
      asChild
    >
      <Link
        to="/dashboard"
        onClick={onNavigate}
        className="flex items-center gap-4"
      >
        <div className="w-10 h-10 bg-primary rounded-xl flex items-center justify-center shrink-0 shadow-lg shadow-primary/20">
          <div className="w-6 h-6 bg-primary-foreground [mask-image:url(/stream-rec-white.svg)] [mask-size:contain] [mask-repeat:no-repeat] [mask-position:center]" />
        </div>
        <h1
          className={cn(
            'font-bold text-xl tracking-tight whitespace-nowrap transition-opacity duration-(--sidebar-duration) ease-(--sidebar-ease)',
            !isOpen &&
              'opacity-0 duration-(--sidebar-fade-out) pointer-events-none',
          )}
        >
          <Trans>Rust-Srec</Trans>
        </h1>
      </Link>
    </Button>
  );
}

function SettingsSidebarHeader({
  isOpen,
  returnTo,
  tooltipSide,
  onNavigate,
}: {
  isOpen: boolean;
  returnTo: string;
  tooltipSide: 'left' | 'right';
  onNavigate: () => void;
}) {
  const { i18n } = useLingui();

  return (
    <>
      <SidebarNavItem
        href={returnTo}
        label={<Trans>Back to app</Trans>}
        tooltipLabel={i18n._(msg`Back to app`)}
        icon={ArrowLeft}
        isOpen={isOpen}
        density="compact"
        iconMotion="nudge-left"
        tooltipSide={tooltipSide}
        onNavigate={onNavigate}
        className="mb-3 rounded-xl hover:bg-muted/60"
      />
      <div
        className={cn(
          'flex items-center gap-3 pb-3 mb-1 border-b border-border/50 transition-[padding] duration-(--sidebar-duration) ease-(--sidebar-ease)',
          isOpen ? 'px-3.5' : 'pl-[calc(var(--sidebar-rail)/2-1rem)] pr-0',
        )}
      >
        <div className="h-8 w-8 rounded-lg bg-primary/10 border border-primary/20 text-primary flex items-center justify-center shrink-0">
          <Settings className="h-4 w-4" aria-hidden="true" />
        </div>
        <h2
          className={cn(
            'text-sm font-semibold tracking-tight leading-none whitespace-nowrap transition-opacity duration-(--sidebar-duration) ease-(--sidebar-ease)',
            !isOpen &&
              'opacity-0 duration-(--sidebar-fade-out) pointer-events-none',
          )}
        >
          <Trans>Settings</Trans>
        </h2>
      </div>
    </>
  );
}

export function AppSidebar({
  side = 'left',
  collapsible = 'offcanvas',
  ...props
}: React.ComponentProps<typeof Sidebar>) {
  const { state, open, toggleSidebar, isMobile, setOpenMobile } = useSidebar();
  const isOpen = isMobile ? true : state === 'expanded';
  const pathname = useLocation({
    select: (location) => location.pathname,
  });
  const isConfigRoute =
    pathname === '/config' || pathname.startsWith('/config/');

  // Remember the last non-config route during render so Back to app returns
  // where the user came from without an effect round-trip.
  const [returnTo, setReturnTo] = React.useState(() =>
    isConfigRoute ? '/dashboard' : pathname || '/dashboard',
  );
  if (!isConfigRoute && pathname && pathname !== returnTo) {
    setReturnTo(pathname);
  }

  const handleNavigate = React.useCallback(() => {
    if (isMobile) setOpenMobile(false);
  }, [isMobile, setOpenMobile]);

  const tooltipSide = side === 'right' ? 'left' : 'right';

  return (
    <Sidebar side={side} collapsible={collapsible} {...props}>
      {collapsible === 'icon' && !isMobile ? (
        <SidebarToggle isOpen={open} setIsOpen={toggleSidebar} side={side} />
      ) : null}

      {/* Rows keep their expanded layout while the sidebar narrows, so the
          edge clips them instead of reflowing them; only the leading icon's
          padding moves it to the centre of the collapsed rail. --sidebar-row
          and --sidebar-rail are a row's expanded and collapsed widths (minus
          px-3 and the container border). */}
      <div className="relative h-full flex flex-col py-4 px-3 overflow-hidden [--sidebar-row:calc(var(--sidebar-width)-1.5rem-1px)] [--sidebar-rail:calc(var(--sidebar-width-icon)-1.5rem-1px)]">
        <div className="shrink-0">
          {isConfigRoute ? (
            <SettingsSidebarHeader
              isOpen={isOpen}
              returnTo={returnTo}
              tooltipSide={tooltipSide}
              onNavigate={handleNavigate}
            />
          ) : (
            <AppSidebarBrand isOpen={isOpen} onNavigate={handleNavigate} />
          )}
        </div>

        {isConfigRoute ? (
          <SettingsMenu
            isOpen={isOpen}
            className="flex-1 min-h-0"
            onNavigate={handleNavigate}
            tooltipSide={tooltipSide}
          />
        ) : (
          <Menu
            isOpen={isOpen}
            className="flex-1 min-h-0"
            onNavigate={handleNavigate}
            tooltipSide={tooltipSide}
          />
        )}

        <div className="shrink-0 pt-2 border-t border-border/40">
          <UserMenu isOpen={isOpen} tooltipSide={tooltipSide} />
        </div>
      </div>
    </Sidebar>
  );
}
