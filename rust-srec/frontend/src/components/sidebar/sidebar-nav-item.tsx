import * as React from 'react';
import { Link } from '@tanstack/react-router';
import { Ellipsis, type LucideIcon } from 'lucide-react';

import { Button } from '@/components/ui/button';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';

type SidebarNavDensity = 'default' | 'compact';

interface SidebarGroupHeaderProps {
  label: string;
  isOpen: boolean;
  tooltipSide?: 'left' | 'right';
  /** Matches row padding and vertical rhythm for main vs settings menus. */
  density?: SidebarNavDensity;
}

/**
 * Sidebar group heading that cross-fades to a centered ellipsis with a tooltip
 * when the desktop icon rail collapses.
 */
export const SidebarGroupHeader = React.memo(function SidebarGroupHeader({
  label,
  isOpen,
  tooltipSide = 'right',
  density = 'default',
}: SidebarGroupHeaderProps) {
  const isCompact = density === 'compact';

  return (
    // The heading and collapsed-rail ellipsis share one grid cell so the rows
    // below never shift vertically as the sidebar opens or closes.
    <div className={cn('grid grid-cols-1', isCompact ? 'pb-2' : 'pb-3')}>
      <p
        className={cn(
          'col-start-1 row-start-1 w-(--sidebar-row) truncate text-xs font-semibold uppercase tracking-wider text-sidebar-foreground/50 transition-opacity ease-(--sidebar-ease)',
          isCompact ? 'px-3.5' : 'px-4',
          isOpen
            ? 'duration-(--sidebar-duration) delay-(--sidebar-fade-delay)'
            : 'opacity-0 duration-(--sidebar-fade-out) pointer-events-none',
        )}
      >
        {label}
      </p>
      <Tooltip delayDuration={100}>
        <TooltipTrigger
          tabIndex={isOpen ? -1 : undefined}
          aria-hidden={isOpen || undefined}
          className={cn(
            'col-start-1 row-start-1 flex h-4 items-center pl-[calc(var(--sidebar-rail)/2-0.625rem)] transition-opacity ease-(--sidebar-ease)',
            isOpen
              ? 'opacity-0 duration-(--sidebar-fade-out) pointer-events-none'
              : 'duration-(--sidebar-fade-out) delay-(--sidebar-fade-delay)',
          )}
        >
          <Ellipsis className="h-5 w-5 text-sidebar-foreground/40" />
        </TooltipTrigger>
        {!isOpen && (
          <TooltipContent side={tooltipSide}>
            <p>{label}</p>
          </TooltipContent>
        )}
      </Tooltip>
    </div>
  );
});

interface SidebarNavItemProps {
  href: string;
  label: React.ReactNode;
  tooltipLabel: string;
  icon: LucideIcon;
  isOpen: boolean;
  isActive?: boolean;
  density?: SidebarNavDensity;
  tooltipSide?: 'left' | 'right';
  onNavigate?: () => void;
  /** Optional overlay badge rendered inside the icon wrapper (e.g. notification dot). */
  iconBadge?: React.ReactNode;
  /** Hover motion applied to the leading icon wrapper. */
  iconMotion?: 'scale' | 'nudge-left';
  className?: string;
}

/**
 * Single-level sidebar navigation link that keeps its icon centered when
 * collapsed to the icon rail and displays a tooltip on the outer edge.
 */
export const SidebarNavItem = React.memo(function SidebarNavItem({
  href,
  label,
  tooltipLabel,
  icon: Icon,
  isOpen,
  isActive = false,
  density = 'default',
  tooltipSide = 'right',
  onNavigate,
  iconBadge,
  iconMotion = 'scale',
  className,
}: SidebarNavItemProps) {
  const isCompact = density === 'compact';

  return (
    <div className="w-full">
      <Tooltip delayDuration={100}>
        <TooltipTrigger asChild>
          <Button
            variant="ghost"
            className={cn(
              'w-full justify-start group/row relative overflow-hidden transition-[padding,color,background-color,box-shadow] duration-(--sidebar-duration) ease-(--sidebar-ease)',
              isCompact ? 'h-10 mb-0.5' : 'h-11 mb-1',
              isOpen
                ? isCompact
                  ? 'px-3.5'
                  : 'px-4'
                : 'pl-[calc(var(--sidebar-rail)/2-0.5rem)] pr-0',
              isActive
                ? '[background:var(--sidebar-active-bg)] [color:var(--sidebar-active-fg)] border-solid [border-width:var(--control-border-width,1px)] [border-color:var(--sidebar-active-border)] [box-shadow:var(--sidebar-active-shadow)] hover:[background:var(--sidebar-active-bg)] hover:[color:var(--sidebar-active-fg)]'
                : 'text-sidebar-foreground/75 hover:bg-sidebar-accent hover:text-sidebar-accent-foreground',
              className,
            )}
            asChild
          >
            <Link
              to={href}
              aria-current={isActive ? 'page' : undefined}
              onClick={onNavigate}
            >
              {isActive && (
                <div
                  className={cn(
                    'absolute left-0 top-1/2 -translate-y-1/2 w-1.5 [background-color:var(--sidebar-active-indicator)] rounded-r-full',
                    isCompact ? 'h-5' : 'h-6',
                  )}
                />
              )}
              {/* Wrapped in a span so Button's `has-[>svg]:px-3` does not override collapsed-rail padding. */}
              <span
                className={cn(
                  'relative shrink-0 transition-transform duration-200',
                  isCompact ? 'mr-3.5' : 'mr-4',
                  iconMotion === 'nudge-left'
                    ? 'group-hover/row:-translate-x-0.5'
                    : 'group-hover/row:scale-110',
                )}
              >
                <Icon
                  size={18}
                  strokeWidth={isActive ? 2.5 : 2}
                  aria-hidden="true"
                />
                {iconBadge}
              </span>
              <span
                className={cn(
                  'shrink-0 truncate font-medium transition-opacity duration-(--sidebar-duration) ease-(--sidebar-ease)',
                  isCompact
                    ? 'max-w-[calc(var(--sidebar-row)-4.25rem)]'
                    : 'max-w-[calc(var(--sidebar-row)-4.5rem)]',
                  !isOpen &&
                    'opacity-0 duration-(--sidebar-fade-out) pointer-events-none',
                )}
              >
                {label}
              </span>
            </Link>
          </Button>
        </TooltipTrigger>
        {!isOpen && (
          <TooltipContent side={tooltipSide}>{tooltipLabel}</TooltipContent>
        )}
      </Tooltip>
    </div>
  );
});
