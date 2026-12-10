import { ReactNode } from 'react';
import {
  SETTINGS_DOCKED_TABS_FOOTER_CLASS,
  SETTINGS_HERO_WASH_CLASS,
} from '@/components/config/settings-card';
import { cardSurfaceVariants } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';

interface SettingsCardSkeletonProps {
  /**
   * Field rows per section, in order. A single entry describes a card that lists its fields
   * flat; two or more draw a `ConfigSectionHeading`-sized bar per entry and a `Separator`
   * between them, matching how `ConcurrencyCard` and `NetworkSystemCard` group their fields.
   *
   * Count rows, not fields: fields sitting in a `@md:grid-cols-2` grid share a row.
   */
  sections: number[];
  /** Replaces the generated body, for cards whose content is not a list of fields. */
  children?: ReactNode;
  /** Optional footer placeholder matching `SettingsCard`'s footer band. */
  footer?: ReactNode;
  /** Header treatment matching `SettingsCard`'s `tone`. */
  tone?: 'default' | 'hero';
  /** Optional placeholder in the header's right-hand action slot. */
  action?: ReactNode;
  className?: string;
}

/**
 * Loading placeholder shaped like `SettingsCard`.
 *
 * Mirrors that component's spacing so the page keeps its height when the lazy card chunks
 * resolve. Heights here track the real controls: the 40px header chip is `SettingsCard`'s
 * `h-10 w-10` icon box, and each field row is a `text-[13px]` label over an `h-10` input.
 */
export function SettingsCardSkeleton({
  sections,
  children,
  footer,
  tone = 'default',
  action,
  className,
}: SettingsCardSkeletonProps) {
  const sectioned = sections.length > 1;
  const hasBody =
    (children !== undefined &&
      children !== null &&
      children !== false &&
      children !== '') ||
    sections.length > 0;

  return (
    <div
      aria-hidden
      className={cn(
        cardSurfaceVariants(),
        '@container overflow-hidden h-full py-0',
        className,
      )}
    >
      <div
        className={cn(
          'flex flex-col @lg:flex-row @lg:items-center justify-between gap-3.5 px-5 py-4 sm:px-6',
          hasBody &&
            'border-solid [border-bottom-width:var(--card-border-width,1px)] border-border/60',
          tone === 'hero' && SETTINGS_HERO_WASH_CLASS,
        )}
      >
        <div className="flex items-center gap-3.5 min-w-0">
          <Skeleton className="h-10 w-10 rounded-lg shrink-0" />
          <div className="space-y-1.5 min-w-0">
            <Skeleton className="h-4 w-40 max-w-full" />
            <Skeleton className="h-3 w-56 max-w-full" />
          </div>
        </div>
        {action && <div className="shrink-0">{action}</div>}
      </div>

      {hasBody && (
        <div className="space-y-6 px-5 py-5 sm:px-6">
          {children ??
            sections.map((rows, section) => (
              <div key={section} className="space-y-4">
                {sectioned && section > 0 && (
                  <Skeleton className="h-px w-full rounded-none" />
                )}
                {sectioned && <Skeleton className="h-3.5 w-32" />}
                <div className="space-y-5">
                  {Array.from({ length: rows }, (_, row) => (
                    <SettingsFieldSkeleton key={row} />
                  ))}
                </div>
              </div>
            ))}
        </div>
      )}

      {footer && (
        <div className="border-solid [border-top-width:var(--card-border-width,1px)] border-border/60">
          {footer}
        </div>
      )}
    </div>
  );
}

/** One label-over-control pair, at the heights `FormItem` gives them. */
function SettingsFieldSkeleton() {
  return (
    <div className="space-y-2">
      <Skeleton className="h-3.5 w-28" />
      <Skeleton className="h-10 w-full rounded-lg" />
    </div>
  );
}

/** Hero `SettingsCard` header skeleton with a docked tab strip in its footer. */
export function SettingsTabbedHeaderSkeleton({
  tabCount = 5,
}: {
  tabCount?: number;
}) {
  return (
    <SettingsCardSkeleton
      tone="hero"
      sections={[]}
      footer={
        <div
          className={cn(
            SETTINGS_DOCKED_TABS_FOOTER_CLASS,
            'flex items-center gap-1.5 overflow-x-auto no-scrollbar',
          )}
        >
          {Array.from({ length: tabCount }, (_, index) => (
            <Skeleton key={index} className="h-9 w-24 rounded-lg shrink-0" />
          ))}
        </div>
      }
    />
  );
}
