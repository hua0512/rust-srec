'use client';
import { PanelLeftIcon } from 'lucide-react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import * as React from 'react';
import { createPortal } from 'react-dom';
import { Button } from '@/components/ui/button';
import { TooltipProvider } from '@/components/ui/tooltip';
import { useIsMobile } from '@/hooks/use-mobile';
import { cn } from '@/lib/utils';
import {
  SIDEBAR_COOKIE_KEY,
  SIDEBAR_COOKIE_MAX_AGE_SECONDS,
} from '@/lib/sidebar-cookie';

const SIDEBAR_WIDTH = '16rem';
const SIDEBAR_WIDTH_MOBILE = '18rem';
const SIDEBAR_WIDTH_ICON = '3rem';
const SIDEBAR_KEYBOARD_SHORTCUT = 'b';

type SidebarContextProps = {
  state: 'expanded' | 'collapsed';
  open: boolean;
  setOpen: (open: boolean) => void;
  openMobile: boolean;
  setOpenMobile: (open: boolean) => void;
  isMobile: boolean;
  toggleSidebar: () => void;
};

const SidebarContext = React.createContext<SidebarContextProps | null>(null);

function useSidebar() {
  const context = React.useContext(SidebarContext);
  if (!context) {
    throw new Error('useSidebar must be used within a SidebarProvider.');
  }

  return context;
}

function SidebarProvider({
  defaultOpen = true,
  open: openProp,
  onOpenChange: setOpenProp,
  className,
  style,
  children,
  ...props
}: React.ComponentProps<'div'> & {
  defaultOpen?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}) {
  const isMobile = useIsMobile();
  const [openMobile, setOpenMobile] = React.useState(false);

  // This is the internal state of the sidebar.
  // We use openProp and setOpenProp for control from outside the component.
  const [_open, _setOpen] = React.useState(defaultOpen);
  const open = openProp ?? _open;
  const setOpen = React.useCallback(
    (value: boolean | ((value: boolean) => boolean)) => {
      const openState = typeof value === 'function' ? value(open) : value;
      if (setOpenProp) {
        setOpenProp(openState);
      } else {
        _setOpen(openState);
      }

      // This sets the cookie to keep the sidebar state.
      document.cookie = `${SIDEBAR_COOKIE_KEY}=${openState}; path=/; max-age=${SIDEBAR_COOKIE_MAX_AGE_SECONDS}`;
    },
    [setOpenProp, open],
  );

  // Helper to toggle the sidebar.
  const toggleSidebar = React.useCallback(() => {
    return isMobile ? setOpenMobile((open) => !open) : setOpen((open) => !open);
  }, [isMobile, setOpen]);

  // Adds a keyboard shortcut to toggle the sidebar.
  React.useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (
        event.key === SIDEBAR_KEYBOARD_SHORTCUT &&
        (event.metaKey || event.ctrlKey)
      ) {
        event.preventDefault();
        toggleSidebar();
      }
    };

    if (typeof window !== 'undefined') {
      window.addEventListener('keydown', handleKeyDown);
    }
    return () => {
      if (typeof window !== 'undefined') {
        window.removeEventListener('keydown', handleKeyDown);
      }
    };
  }, [toggleSidebar]);

  // We add a state so that we can do data-state="expanded" or "collapsed".
  // This makes it easier to style the sidebar with Tailwind classes.
  const state = open ? 'expanded' : 'collapsed';

  const contextValue = React.useMemo<SidebarContextProps>(
    () => ({
      state,
      open,
      setOpen,
      isMobile,
      openMobile,
      setOpenMobile,
      toggleSidebar,
    }),
    [state, open, setOpen, isMobile, openMobile, toggleSidebar],
  );

  return (
    <SidebarContext.Provider value={contextValue}>
      <TooltipProvider delayDuration={0}>
        <div
          data-slot="sidebar-wrapper"
          style={
            {
              '--sidebar-width': SIDEBAR_WIDTH,
              '--sidebar-width-icon': SIDEBAR_WIDTH_ICON,
              ...style,
            } as React.CSSProperties
          }
          className={cn(
            'group/sidebar-wrapper has-data-[variant=inset]:bg-sidebar flex min-h-svh w-full',
            className,
          )}
          {...props}
        >
          {children}
        </div>
      </TooltipProvider>
    </SidebarContext.Provider>
  );
}

function Sidebar({
  side = 'left',
  variant = 'sidebar',
  collapsible = 'offcanvas',
  className,
  children,
  ...props
}: React.ComponentProps<'div'> & {
  side?: 'left' | 'right';
  variant?: 'sidebar' | 'floating' | 'inset';
  collapsible?: 'offcanvas' | 'icon' | 'none';
}) {
  const { isMobile, state } = useSidebar();

  if (collapsible === 'none') {
    return (
      <div
        data-slot="sidebar"
        className={cn(
          'bg-sidebar [backdrop-filter:var(--sidebar-backdrop,none)] text-sidebar-foreground flex h-full w-(--sidebar-width) flex-col border-solid border-sidebar-border',
          side === 'left'
            ? '[border-right-width:var(--card-border-width,1px)]'
            : '[border-left-width:var(--card-border-width,1px)]',
          className,
        )}
        {...props}
      >
        {children}
      </div>
    );
  }

  if (isMobile) {
    return (
      <SidebarMobile side={side} className={className} {...props}>
        {children}
      </SidebarMobile>
    );
  }

  return (
    <div
      className="group peer text-sidebar-foreground hidden md:block"
      data-state={state}
      data-collapsible={state === 'collapsed' ? collapsible : ''}
      data-variant={variant}
      data-side={side}
      data-slot="sidebar"
    >
      {/* This is what handles the sidebar gap on desktop */}
      <div
        data-slot="sidebar-gap"
        className={cn(
          'relative w-(--sidebar-width) bg-transparent transition-[width] duration-(--sidebar-duration) ease-(--sidebar-ease)',
          'group-data-[collapsible=offcanvas]:w-0',
          'group-data-[side=right]:rotate-180',
          variant === 'floating' || variant === 'inset'
            ? 'group-data-[collapsible=icon]:w-[calc(var(--sidebar-width-icon)+(--spacing(4)))]'
            : 'group-data-[collapsible=icon]:w-(--sidebar-width-icon)',
        )}
      />
      <div
        data-slot="sidebar-container"
        className={cn(
          'fixed inset-y-0 z-20 hidden h-svh w-(--sidebar-width) transition-[left,right,width] duration-(--sidebar-duration) ease-(--sidebar-ease) md:flex',
          side === 'left'
            ? 'left-0 group-data-[collapsible=offcanvas]:left-[calc(var(--sidebar-width)*-1)]'
            : 'right-0 group-data-[collapsible=offcanvas]:right-[calc(var(--sidebar-width)*-1)]',
          // Adjust the padding for floating and inset variants.
          variant === 'floating' || variant === 'inset'
            ? 'p-2 group-data-[collapsible=icon]:w-[calc(var(--sidebar-width-icon)+(--spacing(4))+2px)]'
            : 'group-data-[collapsible=icon]:w-(--sidebar-width-icon) border-solid border-sidebar-border group-data-[side=left]:[border-right-width:var(--card-border-width,1px)] group-data-[side=right]:[border-left-width:var(--card-border-width,1px)]',
          className,
        )}
        {...props}
      >
        <div
          data-sidebar="sidebar"
          data-slot="sidebar-inner"
          className="bg-sidebar [backdrop-filter:var(--sidebar-backdrop,none)] group-data-[variant=floating]:border-sidebar-border flex h-full w-full flex-col group-data-[variant=floating]:rounded-lg group-data-[variant=floating]:border group-data-[variant=floating]:shadow-sm"
        >
          {children}
        </div>
      </div>
    </div>
  );
}

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/**
 * Off-canvas drawer for small screens. It stays mounted once it has rendered,
 * so opening only flips `data-drawer` and the slide runs on the compositor.
 *
 * It avoids a modal dialog primitive on purpose: those set `pointer-events`,
 * `inert` or a custom property on `<body>`/the page, and each of those is an
 * inherited style change that recalculates every element of a long page in the
 * same frame as the tap.
 */
function SidebarMobile({
  side,
  className,
  children,
  ...props
}: React.ComponentProps<'div'> & { side: 'left' | 'right' }) {
  const { openMobile, setOpenMobile } = useSidebar();
  const { i18n } = useLingui();
  const panelRef = React.useRef<HTMLDivElement>(null);

  // Render the drawer ahead of the first tap while the page is idle.
  const [mounted, setMounted] = React.useState(openMobile);
  if (openMobile && !mounted) {
    setMounted(true);
  }
  React.useEffect(() => {
    if (mounted) return;
    const mount = () => React.startTransition(() => setMounted(true));
    if (typeof window.requestIdleCallback === 'function') {
      const id = window.requestIdleCallback(mount, { timeout: 2000 });
      return () => window.cancelIdleCallback(id);
    }
    const id = window.setTimeout(mount, 500);
    return () => window.clearTimeout(id);
  }, [mounted]);

  React.useEffect(() => {
    const panel = panelRef.current;
    if (!openMobile || !panel) return;

    const root = document.documentElement;
    const { overflow, scrollbarGutter } = root.style;
    // Keep the page width steady when hiding a classic scrollbar.
    if (window.innerWidth > root.clientWidth) {
      root.style.scrollbarGutter = 'stable';
    }
    root.style.overflow = 'hidden';

    const returnFocus =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    panel.focus({ preventScroll: true });

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        setOpenMobile(false);
        return;
      }
      if (event.key !== 'Tab') return;
      const items = panel.querySelectorAll<HTMLElement>(FOCUSABLE);
      const first = items[0];
      const last = items[items.length - 1];
      if (!first || !last) {
        event.preventDefault();
        return;
      }
      const active = document.activeElement;
      const inside = active !== panel && panel.contains(active);
      if (!inside || active === (event.shiftKey ? first : last)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
      }
    };
    document.addEventListener('keydown', onKeyDown);

    return () => {
      document.removeEventListener('keydown', onKeyDown);
      root.style.overflow = overflow;
      root.style.scrollbarGutter = scrollbarGutter;
      const active = document.activeElement;
      if (active === document.body || panel.contains(active)) {
        returnFocus?.focus({ preventScroll: true });
      }
    };
  }, [openMobile, setOpenMobile]);

  if (!mounted) {
    return null;
  }

  // Deliberately not `data-state`: app-wide descendant selectors key on that
  // attribute, so flipping it re-matches every rule for the whole drawer.
  const drawer = openMobile ? 'open' : 'closed';

  // Portalled like other overlays so fixed page controls later in the DOM
  // (e.g. floating action buttons) cannot stack above it.
  return createPortal(
    <>
      <div
        aria-hidden="true"
        data-slot="sidebar-overlay"
        data-drawer={drawer}
        className="fixed inset-0 z-50 touch-none bg-black/50 data-[drawer=closed]:pointer-events-none data-[drawer=closed]:opacity-0 starting:opacity-0 motion-safe:transition-opacity motion-safe:duration-400 motion-safe:ease-[cubic-bezier(0.22,1,0.36,1)] motion-safe:data-[drawer=closed]:duration-350"
        onClick={() => setOpenMobile(false)}
      />
      <div
        ref={panelRef}
        role="dialog"
        aria-modal={openMobile}
        aria-label={i18n._(msg`Sidebar`)}
        tabIndex={-1}
        data-sidebar="sidebar"
        data-slot="sidebar"
        data-mobile="true"
        data-drawer={drawer}
        data-side={side}
        className={cn(
          'bg-sidebar text-sidebar-foreground border-sidebar-border border-solid [backdrop-filter:var(--sidebar-backdrop,none)] fixed inset-y-0 z-50 flex h-full w-(--sidebar-width) flex-col shadow-lg outline-hidden data-[drawer=closed]:invisible',
          // Visible as soon as it opens so it can take focus; hidden only once
          // the slide-out has finished.
          'motion-safe:transition-[translate] motion-safe:duration-400 motion-safe:ease-[cubic-bezier(0.22,1,0.36,1)] motion-safe:data-[drawer=closed]:transition-[translate,visibility] motion-safe:data-[drawer=closed]:duration-350',
          side === 'left'
            ? 'left-0 [border-right-width:var(--card-border-width,1px)] data-[drawer=closed]:-translate-x-full starting:-translate-x-full'
            : 'right-0 [border-left-width:var(--card-border-width,1px)] data-[drawer=closed]:translate-x-full starting:translate-x-full',
          className,
        )}
        style={
          {
            '--sidebar-width': SIDEBAR_WIDTH_MOBILE,
          } as React.CSSProperties
        }
        {...props}
      >
        {children}
      </div>
    </>,
    document.body,
  );
}

function SidebarTrigger({
  className,
  onClick,
  ...props
}: React.ComponentProps<typeof Button>) {
  const { toggleSidebar } = useSidebar();

  return (
    <Button
      data-sidebar="trigger"
      data-slot="sidebar-trigger"
      variant="ghost"
      size="icon"
      className={cn('size-7', className)}
      onClick={(event) => {
        onClick?.(event);
        toggleSidebar();
      }}
      {...props}
    >
      <PanelLeftIcon />
      <span className="sr-only">
        <Trans>Toggle Sidebar</Trans>
      </span>
    </Button>
  );
}

function SidebarInset({ className, ...props }: React.ComponentProps<'main'>) {
  return (
    <main
      data-slot="sidebar-inset"
      className={cn(
        // `min-w-0` lets the inset shrink to the space beside the sidebar.
        // Without it, the widest unbreakable content (such as a scrollable
        // tab strip's full row of tabs) sets the inset's minimum width and
        // the whole page scrolls sideways instead of that content.
        'relative flex w-full min-w-0 flex-1 flex-col',
        'md:peer-data-[variant=inset]:bg-background md:peer-data-[variant=inset]:m-2 md:peer-data-[variant=inset]:ml-0 md:peer-data-[variant=inset]:rounded-xl md:peer-data-[variant=inset]:shadow-sm md:peer-data-[variant=inset]:peer-data-[state=collapsed]:ml-2',
        className,
      )}
      {...props}
    />
  );
}

export { Sidebar, SidebarInset, SidebarProvider, SidebarTrigger, useSidebar };
