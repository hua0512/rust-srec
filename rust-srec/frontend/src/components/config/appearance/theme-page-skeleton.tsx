import { SettingsCardSkeleton } from '@/components/config/settings-card-skeleton';
import { Skeleton } from '@/components/ui/skeleton';

const PREVIEW_CARD_COUNT = 8;

/**
 * Loading placeholder matching `/config/theme` (Appearance + Language cards).
 * Kept dependency-light so it can be imported directly by the eager route
 * definition (`config/theme.tsx`) without pulling preset data into the shell.
 */
export function ThemePageSkeleton() {
  return (
    <div className="space-y-6" aria-hidden="true">
      <SettingsCardSkeleton tone="hero" sections={[]}>
        <div className="space-y-5">
          {/* Category tabs strip */}
          <div className="flex flex-wrap items-center gap-2">
            <Skeleton className="h-9 w-34 rounded-lg" />
            <Skeleton className="h-9 w-34 rounded-lg" />
            <Skeleton className="h-9 w-30 rounded-lg" />
          </div>

          {/* Theme preview card grid */}
          <div className="grid grid-cols-1 @sm:grid-cols-2 @2xl:grid-cols-3 @4xl:grid-cols-4 @6xl:grid-cols-5 gap-3">
            {Array.from({ length: PREVIEW_CARD_COUNT }, (_, index) => (
              <div
                key={index}
                className="rounded-xl border border-border/60 p-2 space-y-2"
              >
                <Skeleton className="aspect-[16/10] w-full rounded-lg" />
                <div className="flex items-center justify-between gap-2 px-1 pb-0.5">
                  <div className="space-y-1.5 flex-1 min-w-0">
                    <Skeleton className="h-3.5 w-24" />
                    <Skeleton className="h-2.5 w-16" />
                  </div>
                  <div className="flex items-center -space-x-1 shrink-0">
                    <Skeleton className="size-3 rounded-full" />
                    <Skeleton className="size-3 rounded-full" />
                    <Skeleton className="size-3 rounded-full" />
                  </div>
                </div>
              </div>
            ))}
          </div>

          <Skeleton className="h-px w-full rounded-none" />

          {/* Collapsed Color Overrides & Import Custom CSS rows */}
          <div className="divide-y divide-border/50 rounded-xl border border-border/60 overflow-hidden">
            {Array.from({ length: 2 }, (_, index) => (
              <div
                key={index}
                className="flex items-center justify-between gap-3 px-4 py-3.5"
              >
                <div className="flex items-center gap-3 min-w-0">
                  <Skeleton className="size-8 rounded-lg shrink-0" />
                  <div className="space-y-1.5">
                    <Skeleton className="h-3.5 w-40" />
                    <Skeleton className="h-3 w-64 max-w-full" />
                  </div>
                </div>
                <Skeleton className="size-4 rounded shrink-0" />
              </div>
            ))}
          </div>
        </div>
      </SettingsCardSkeleton>

      {/* Language settings card skeleton */}
      <SettingsCardSkeleton sections={[]}>
        <div className="grid grid-cols-1 @md:grid-cols-2 gap-3">
          {Array.from({ length: 2 }, (_, index) => (
            <div
              key={index}
              className="flex items-center justify-between gap-3.5 rounded-xl border border-border/60 p-4"
            >
              <div className="flex items-center gap-3.5 min-w-0">
                <Skeleton className="size-10 rounded-lg shrink-0" />
                <div className="space-y-1.5">
                  <Skeleton className="h-4 w-24" />
                  <Skeleton className="h-3 w-36" />
                </div>
              </div>
              <Skeleton className="size-7 rounded-full shrink-0" />
            </div>
          ))}
        </div>
      </SettingsCardSkeleton>
    </div>
  );
}
