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
import { isSettingsPath } from '@/lib/app-sections';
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
        <div className="w-10 h-10 bg-sidebar-primary rounded-lg border-solid [border-width:var(--control-border-width,0px)] [border-color:var(--control-border,transparent)] flex items-center justify-center shrink-0 [box-shadow:var(--control-shadow,0_10px_15px_-3px_color-mix(in_oklab,var(--sidebar-primary)_20%,transparent))]">
          <div className="w-6 h-6 bg-sidebar-primary-foreground [mask-image:url(/stream-rec-white.svg)] [mask-size:contain] [mask-repeat:no-repeat] [mask-position:center]" />
        </div>
        <h1
          className={cn(
            'font-bold text-xl tracking-tight text-sidebar-foreground whitespace-nowrap transition-opacity duration-(--sidebar-duration) ease-(--sidebar-ease)',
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
        className="mb-3 rounded-lg hover:bg-sidebar-accent hover:text-sidebar-accent-foreground"
      />
      <div
        className={cn(
          'flex items-center gap-3 pb-3 mb-1 border-b border-sidebar-border transition-[padding] duration-(--sidebar-duration) ease-(--sidebar-ease)',
          isOpen ? 'px-3.5' : 'pl-[calc(var(--sidebar-rail)/2-1rem)] pr-0',
        )}
      >
        <div className="h-8 w-8 rounded-lg bg-sidebar-primary/15 border border-sidebar-primary/30 text-sidebar-primary flex items-center justify-center shrink-0">
          <Settings className="h-4 w-4" aria-hidden="true" />
        </div>
        <h2
          className={cn(
            'text-sm font-semibold tracking-tight text-sidebar-foreground leading-none whitespace-nowrap transition-opacity duration-(--sidebar-duration) ease-(--sidebar-ease)',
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

/** Settings sits below the scrolling menu, so it stays in view on short screens. */
function SettingsLink({
  isOpen,
  tooltipSide,
  onNavigate,
}: {
  isOpen: boolean;
  tooltipSide: 'left' | 'right';
  onNavigate: () => void;
}) {
  const { i18n } = useLingui();
  const label = i18n._(msg`Settings`);

  return (
    <SidebarNavItem
      href="/config"
      label={label}
      tooltipLabel={label}
      icon={Settings}
      isOpen={isOpen}
      onNavigate={onNavigate}
      tooltipSide={tooltipSide}
    />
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
  const isSettings = isSettingsPath(pathname);

  // Remember the last page outside the settings during render so Back to app returns
  // where the user came from without an effect round-trip.
  const [returnTo, setReturnTo] = React.useState(() =>
    isSettings ? '/dashboard' : pathname || '/dashboard',
  );
  if (!isSettings && pathname && pathname !== returnTo) {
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
          {isSettings ? (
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

        {isSettings ? (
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

        <div className="shrink-0 pt-2 border-t border-sidebar-border">
          {!isSettings && (
            <SettingsLink
              isOpen={isOpen}
              tooltipSide={tooltipSide}
              onNavigate={handleNavigate}
            />
          )}
          <UserMenu isOpen={isOpen} tooltipSide={tooltipSide} />
        </div>
      </div>
    </Sidebar>
  );
}
