import * as React from 'react';
import { cva, type VariantProps } from 'class-variance-authority';

import { cn } from '@/lib/utils';

const CARD_GLOW_ACCENTS = {
  primary: 'from-primary/5',
  purple: 'from-purple-500/5',
} as const;

type CardGlowAccent = keyof typeof CARD_GLOW_ACCENTS;

const cardSurfaceVariants = cva(
  'text-card-foreground rounded-xl border transition-all duration-300',
  {
    variants: {
      surface: {
        default:
          'bg-card-surface border-card-border shadow-sm dark:shadow-2xl dark:shadow-black/5',
        inset: 'bg-muted/20 border-muted/40 shadow-none',
        solid: 'bg-card border-border shadow-sm',
        unstyled: '',
      },
      hover: {
        none: '',
        lift: 'hover:shadow-md dark:hover:shadow-black/10',
        interactive:
          'cursor-pointer hover:shadow-lg hover:shadow-primary/5 hover:border-primary/40 dark:hover:shadow-black/10 active:scale-[0.98]',
      },
    },
    defaultVariants: {
      surface: 'default',
      hover: 'none',
    },
  },
);

/** Subtle corner wash revealed on hover when the host carries `group/card relative overflow-hidden`. */
function CardHoverGlow({
  accent = 'primary',
  className,
}: {
  accent?: CardGlowAccent;
  className?: string;
}) {
  return (
    <div
      aria-hidden="true"
      className={cn(
        'pointer-events-none absolute inset-0 bg-gradient-to-br via-transparent to-transparent opacity-0 group-hover/card:opacity-100 transition-opacity duration-500',
        CARD_GLOW_ACCENTS[accent],
        className,
      )}
    />
  );
}

type CardProps = React.ComponentProps<'div'> &
  VariantProps<typeof cardSurfaceVariants> & {
    /** Enables a soft corner hover glow using the card's own `group/card` scope. */
    glow?: boolean | CardGlowAccent;
  };

function Card({
  className,
  surface,
  hover,
  glow = false,
  children,
  ...props
}: CardProps) {
  return (
    <div
      data-slot="card"
      className={cn(
        cardSurfaceVariants({ surface, hover }),
        'flex flex-col gap-6 py-6',
        glow && 'group/card relative overflow-hidden',
        className,
      )}
      {...props}
    >
      {glow && <CardHoverGlow accent={glow === true ? 'primary' : glow} />}
      {children}
    </div>
  );
}

function CardHeader({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="card-header"
      className={cn(
        '@container/card-header grid auto-rows-min grid-rows-[auto_auto] items-start gap-2 px-6 has-data-[slot=card-action]:grid-cols-[1fr_auto] [.border-b]:pb-6',
        className,
      )}
      {...props}
    />
  );
}

function CardTitle({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="card-title"
      className={cn('leading-none font-semibold', className)}
      {...props}
    />
  );
}

function CardDescription({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="card-description"
      className={cn('text-muted-foreground text-sm', className)}
      {...props}
    />
  );
}

function CardAction({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="card-action"
      className={cn(
        'col-start-2 row-span-2 row-start-1 self-start justify-self-end',
        className,
      )}
      {...props}
    />
  );
}

function CardContent({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="card-content"
      className={cn('px-6', className)}
      {...props}
    />
  );
}

function CardFooter({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="card-footer"
      className={cn('flex items-center px-6 [.border-t]:pt-6', className)}
      {...props}
    />
  );
}

export {
  Card,
  CardHeader,
  CardFooter,
  CardTitle,
  CardAction,
  CardDescription,
  CardContent,
  CardHoverGlow,
  cardSurfaceVariants,
  type CardGlowAccent,
  type CardProps,
};
