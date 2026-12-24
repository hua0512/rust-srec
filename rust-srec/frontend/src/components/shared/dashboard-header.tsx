import { motion, HTMLMotionProps } from 'motion/react';
import { LucideIcon } from 'lucide-react';
import React from 'react';

import { cn } from '@/lib/utils';

interface DashboardHeaderProps extends Omit<HTMLMotionProps<'div'>, 'title'> {
  icon: LucideIcon;
  title: React.ReactNode;
  subtitle?: React.ReactNode;
  actions?: React.ReactNode;
  /** Links to the other pages of the section, on a row of their own under the title. */
  tabs?: React.ReactNode;
  /** With `tabs`: the actions are too wide to share the title's row at any width. */
  wideActions?: boolean;
  children?: React.ReactNode;
  /** Classes for the row around `children`, which scrolls horizontally by default. */
  childrenClassName?: string;
}

const item = {
  hidden: { opacity: 0, y: 20 },
  show: { opacity: 1, y: 0 },
};

export function DashboardHeader({
  icon: Icon,
  title,
  subtitle,
  actions,
  tabs,
  wideActions = false,
  children,
  childrenClassName,
  ...props
}: DashboardHeaderProps) {
  const titleBlock = (
    <>
      <div className="p-2.5 rounded-xl bg-gradient-to-br from-primary/20 to-primary/5 ring-1 ring-primary/10">
        <Icon className="h-6 w-6 text-primary" />
      </div>
      <div className="min-w-0">
        <h1 className="text-xl font-semibold tracking-tight">{title}</h1>
        {subtitle && (
          <p className="text-sm text-muted-foreground">{subtitle}</p>
        )}
      </div>
    </>
  );

  if (tabs) {
    return (
      <motion.div className="@container" variants={item} {...props}>
        {/* The tabs come right after the title, since the actions and filters
            belong to the page the current tab opens. Only a wide page has room
            for the actions beside the title. */}
        <div className="grid grid-cols-1 gap-x-4 @4xl:grid-cols-[minmax(0,1fr)_auto]">
          <div className="flex items-center gap-4 pb-3">{titleBlock}</div>
          <div className="row-start-2 min-w-0 border-b border-border/60 @4xl:col-span-2">
            {tabs}
          </div>
          <div
            className={cn(
              'row-start-3 flex min-w-0 flex-wrap items-center gap-2 pt-4',
              wideActions
                ? '@4xl:col-span-2'
                : '@4xl:col-start-2 @4xl:row-start-1 @4xl:pt-0 @4xl:pb-3',
            )}
          >
            {actions}
          </div>
        </div>
        {children && (
          <div
            className={cn(
              'pt-4 overflow-x-auto no-scrollbar',
              childrenClassName,
            )}
          >
            {children}
          </div>
        )}
      </motion.div>
    );
  }

  return (
    <motion.div
      className="border-b border-border/40"
      variants={item}
      {...props}
    >
      <div className="w-full">
        {/* Title Row: the actions share the title's row while both fit in the width the page
            is given and wrap below it otherwise. A viewport breakpoint cannot tell, since the
            sidebar takes part of the viewport. */}
        <div className="flex flex-wrap gap-4 items-center justify-between pb-4">
          <div className="flex min-w-0 flex-1 basis-64 items-center gap-4">
            {titleBlock}
          </div>

          <div className="flex flex-wrap items-center gap-2 w-full sm:w-auto">
            {actions}
          </div>
        </div>

        {/* Extra Row (e.g. Filters) */}
        {children && (
          <div
            className={cn(
              'pb-3 overflow-x-auto no-scrollbar',
              childrenClassName,
            )}
          >
            {children}
          </div>
        )}
      </div>
    </motion.div>
  );
}
