import { cn } from '@/lib/utils';

export interface UsagePart {
  key: string;
  bytes: number;
  className: string;
}

/** Shares of a disk. The numbers are always written next to it. */
export function UsageBar({
  parts,
  totalBytes,
  className,
}: {
  parts: UsagePart[];
  totalBytes: number;
  className?: string;
}) {
  return (
    <div
      aria-hidden="true"
      className={cn(
        'flex h-2.5 gap-0.75 overflow-hidden rounded-full',
        className,
      )}
    >
      {parts.map(
        ({ key, bytes, className: color }) =>
          bytes > 0 && (
            <span
              key={key}
              className={cn('min-w-1 rounded-[3px]', color)}
              style={{ flexGrow: bytes / Math.max(1, totalBytes) }}
            />
          ),
      )}
    </div>
  );
}
