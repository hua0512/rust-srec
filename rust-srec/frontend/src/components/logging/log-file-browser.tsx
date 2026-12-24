/**
 * Log file browser component with date range filtering and download capabilities.
 */
import { useState, useCallback, useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import { format } from 'date-fns';
import { motion } from 'motion/react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { DateRange } from 'react-day-picker';
import { queryKeys } from '@/api/query-keys';
import { fetchAllPages } from '@/server/all-pages';
import { listLogFiles, getLogsDownloadUrl } from '@/server/functions/logging';
import type { LogFileInfo } from '@/api/schemas/logging';
import { Button } from '@/components/ui/button';
import {
  SettingsCard,
  SettingsCountBadge,
} from '@/components/config/settings-card';
import { Skeleton } from '@/components/ui/skeleton';
import { ListPanelEmpty } from '@/components/shared/list-panel';
import { QueryError } from '@/components/shared/query-error';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import { Calendar } from '@/components/ui/calendar';
import {
  FileText,
  Download,
  CalendarDays,
  HardDrive,
  Archive,
  X,
  Loader2,
} from 'lucide-react';
import { staggerDelay } from '@/lib/animation';
import { saveUrl, toastSave } from '@/lib/save-file';
import { cn } from '@/lib/utils';
import { formatBytes } from '@/lib/format';
import { formatDate } from '@/lib/datetime';
import { BASE_URL } from '@/utils/env';
import { joinUrlPath } from '@/lib/url';

const FULL_DATE: Intl.DateTimeFormatOptions = {
  year: 'numeric',
  month: 'short',
  day: '2-digit',
};

const SHORT_DATE: Intl.DateTimeFormatOptions = {
  month: 'short',
  day: '2-digit',
};

async function archiveUrl(from?: string, to?: string): Promise<string> {
  const { token } = await getLogsDownloadUrl();

  const url = new URL(
    joinUrlPath(BASE_URL, '/logging/archive'),
    window.location.origin,
  );
  url.searchParams.set('token', token);
  if (from) url.searchParams.set('from', from);
  if (to) url.searchParams.set('to', to);
  return url.toString();
}

/** Saves the log archive for a date range. */
async function saveArchive(from?: string, to?: string): Promise<string | null> {
  // A link works once, so checking it and following it take one each.
  const checkUrl = await archiveUrl(from, to);
  const url = await archiveUrl(from, to);
  return await saveUrl(url, '', checkUrl);
}

/** One day's log, which is split into several files once it grows large. */
interface LogDay {
  date: string;
  sizeBytes: number;
  files: LogFileInfo[];
}

/** Groups files by day, keeping the order the days first appear in. */
function groupByDay(files: LogFileInfo[]): LogDay[] {
  const days = new Map<string, LogDay>();
  for (const file of files) {
    let day = days.get(file.date);
    if (!day) {
      day = { date: file.date, sizeBytes: 0, files: [] };
      days.set(file.date, day);
    }
    day.sizeBytes += file.size_bytes;
    day.files.push(file);
  }
  return [...days.values()];
}

export function LogFileBrowser() {
  const { i18n } = useLingui();
  const [dateRange, setDateRange] = useState<DateRange | undefined>(undefined);
  const [isCalendarOpen, setIsCalendarOpen] = useState(false);
  const [isDownloadingArchive, setIsDownloadingArchive] = useState(false);

  // The API expects fixed machine dates (YYYY-MM-DD), not localized ones. While
  // only the first day of a range is picked, the range is that one day, as the
  // button shows it.
  const fromDate = dateRange?.from
    ? format(dateRange.from, 'yyyy-MM-dd')
    : undefined;
  const toDate = dateRange?.to ? format(dateRange.to, 'yyyy-MM-dd') : fromDate;

  const {
    data: files,
    isLoading,
    error,
    refetch,
  } = useQuery({
    queryKey: queryKeys.logging.files(fromDate, toDate),
    queryFn: () =>
      fetchAllPages((page) =>
        listLogFiles({ data: { from: fromDate, to: toDate, ...page } }),
      ),
  });
  const days = useMemo(() => groupByDay(files ?? []), [files]);

  const clearDateRange = useCallback(() => {
    setDateRange(undefined);
  }, []);

  // Download all logs as an archive
  const handleDownloadArchive = useCallback(async () => {
    setIsDownloadingArchive(true);
    await toastSave(i18n, saveArchive(fromDate, toDate));
    setIsDownloadingArchive(false);
  }, [fromDate, toDate, i18n]);

  // The archive endpoint selects by date only, so a day is the smallest
  // download there is.
  const handleDownloadDay = useCallback(
    (date: string) => void toastSave(i18n, saveArchive(date, date)),
    [i18n],
  );

  const totalSize = days.reduce((sum, day) => sum + day.sizeBytes, 0);

  return (
    <SettingsCard
      title={<Trans>Log Files</Trans>}
      badge={
        files && (
          <SettingsCountBadge>
            {files.length} <Trans>files</Trans>
          </SettingsCountBadge>
        )
      }
      description={
        <Trans>
          Browse application log files and download them as a zip, by day, by
          date range or all at once.
        </Trans>
      }
      icon={Archive}
      action={
        <div className="flex flex-wrap items-center gap-2">
          {/* Date Range Picker */}
          <Popover open={isCalendarOpen} onOpenChange={setIsCalendarOpen}>
            <PopoverTrigger asChild>
              <Button
                variant="outline"
                size="sm"
                className={cn(
                  'h-9 justify-start text-left font-normal',
                  !dateRange?.from && 'text-muted-foreground',
                )}
              >
                <CalendarDays className="mr-2 h-4 w-4" />
                {dateRange?.from ? (
                  dateRange.to ? (
                    <>
                      {formatDate(i18n.locale, dateRange.from, FULL_DATE)} -{' '}
                      {formatDate(i18n.locale, dateRange.to, FULL_DATE)}
                    </>
                  ) : (
                    formatDate(i18n.locale, dateRange.from, FULL_DATE)
                  )
                ) : (
                  <Trans>Select date range</Trans>
                )}
              </Button>
            </PopoverTrigger>
            <PopoverContent className="w-auto p-0" align="end">
              <Calendar
                mode="range"
                // Without this the first click already completes a one-day
                // range, and the popover would close on it.
                resetOnSelect
                selected={dateRange}
                onSelect={(range) => {
                  setDateRange(range);
                  if (range?.to) {
                    setIsCalendarOpen(false);
                  }
                }}
                disabled={(date) =>
                  date > new Date() || date < new Date('2020-01-01')
                }
                numberOfMonths={2}
                autoFocus
              />
            </PopoverContent>
          </Popover>

          {dateRange?.from && (
            <Button
              variant="ghost"
              size="icon"
              onClick={clearDateRange}
              className="h-9 w-9"
              aria-label={i18n._(msg`Clear date range`)}
            >
              <X className="h-4 w-4" />
            </Button>
          )}

          {/* Download All Button */}
          <Button
            size="sm"
            onClick={handleDownloadArchive}
            disabled={isDownloadingArchive || !files?.length}
            className="h-9 gap-2"
          >
            {isDownloadingArchive ? (
              <Loader2 className="h-4 w-4 animate-spin" />
            ) : (
              <Download className="h-4 w-4" />
            )}
            <Trans>Download All</Trans>
          </Button>
        </div>
      }
    >
      {/* Summary Stats */}
      {days.length > 0 && (
        <div className="flex items-center gap-4 mb-4 p-3 rounded-lg bg-muted/20 border border-border/30">
          <div className="flex items-center gap-2 text-sm">
            <HardDrive className="h-4 w-4 text-muted-foreground" />
            <span className="text-muted-foreground">
              <Trans>Total size:</Trans>
            </span>
            <span className="font-medium">{formatBytes(totalSize)}</span>
          </div>
          {dateRange?.from && (
            <div className="flex items-center gap-2 text-sm">
              <CalendarDays className="h-4 w-4 text-muted-foreground" />
              <span className="text-muted-foreground">
                <Trans>Date range:</Trans>
              </span>
              <span className="font-medium">
                {formatDate(i18n.locale, dateRange.from, SHORT_DATE)}
                {dateRange.to &&
                  ` - ${formatDate(i18n.locale, dateRange.to, SHORT_DATE)}`}
              </span>
            </div>
          )}
        </div>
      )}

      {/* File List */}
      <div className="space-y-2 max-h-100 overflow-y-auto">
        {isLoading ? (
          // Loading skeletons
          Array.from({ length: 5 }).map((_, i) => (
            <div
              key={i}
              className="flex items-center justify-between p-3 rounded-lg border border-border/40"
            >
              <div className="flex items-center gap-3">
                <Skeleton className="h-8 w-8 rounded" />
                <div className="space-y-1">
                  <Skeleton className="h-4 w-48" />
                  <Skeleton className="h-3 w-24" />
                </div>
              </div>
              <Skeleton className="h-8 w-8 rounded" />
            </div>
          ))
        ) : error && !files ? (
          <QueryError
            title={<Trans>Failed to load log files</Trans>}
            error={error}
            onRetry={() => void refetch()}
          />
        ) : days.length === 0 ? (
          <ListPanelEmpty
            icon={FileText}
            title={<Trans>No log files found</Trans>}
            help={
              dateRange?.from ? (
                <Trans>Try adjusting the date range</Trans>
              ) : undefined
            }
          />
        ) : (
          days.map((day, index) => (
            <motion.div
              key={day.date}
              initial={{ opacity: 0, y: 10 }}
              animate={{ opacity: 1, y: 0 }}
              transition={{ delay: staggerDelay(index, 0.03) }}
              className="group/day flex items-start justify-between gap-3 p-3 rounded-lg border border-border/40 bg-muted/20 hover:bg-muted/40 transition-colors"
            >
              <div className="flex items-start gap-3 min-w-0">
                <div className="flex items-center justify-center h-10 w-10 rounded-lg bg-primary/10 text-primary shrink-0">
                  <FileText className="h-5 w-5" />
                </div>
                <div className="min-w-0">
                  <p className="flex items-center gap-3 text-sm font-medium">
                    {day.date}
                    <span className="flex items-center gap-1 text-xs font-normal text-muted-foreground">
                      <HardDrive className="h-3 w-3" />
                      {formatBytes(day.sizeBytes)}
                    </span>
                  </p>
                  <ul className="text-xs text-muted-foreground">
                    {day.files.map((file) => (
                      <li key={file.filename} className="flex gap-3">
                        <span className="font-mono truncate">
                          {file.filename}
                        </span>
                        {day.files.length > 1 && (
                          <span className="shrink-0">
                            {formatBytes(file.size_bytes)}
                          </span>
                        )}
                      </li>
                    ))}
                  </ul>
                </div>
              </div>

              <Button
                variant="ghost"
                size="icon"
                onClick={() => handleDownloadDay(day.date)}
                className="shrink-0 opacity-60 group-hover/day:opacity-100 group-focus-within/day:opacity-100 focus-visible:opacity-100 transition-opacity h-9 w-9"
                title={i18n._(msg`Download all logs of ${day.date} as a zip`)}
              >
                <Download className="h-4 w-4" />
              </Button>
            </motion.div>
          ))
        )}
      </div>
    </SettingsCard>
  );
}
