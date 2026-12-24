import { Skeleton } from '@/components/ui/skeleton';

/** The streamer page's header and overview while the streamer loads. */
export function StreamerPageSkeleton() {
  return (
    <div className="@container space-y-6" aria-hidden="true">
      <div className="space-y-4">
        <Skeleton className="h-8 w-20" />
        <div className="flex items-center gap-4">
          <Skeleton className="size-14 shrink-0 rounded-full" />
          <div className="space-y-2">
            <Skeleton className="h-7 w-48" />
            <Skeleton className="h-6 w-32" />
          </div>
        </div>
        <Skeleton className="h-10 w-full" />
      </div>
      <div className="grid grid-cols-1 gap-6 @4xl:grid-cols-[minmax(0,1fr)_20rem]">
        <Skeleton className="h-96 rounded-xl" />
        <Skeleton className="h-96 rounded-xl" />
      </div>
    </div>
  );
}
