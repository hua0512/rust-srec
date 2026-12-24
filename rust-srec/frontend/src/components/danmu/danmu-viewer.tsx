import { useDeferredValue, useEffect, useState, useMemo, useRef } from 'react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import {
  Search,
  MessageSquare,
  Clock,
  Filter,
  AlertCircle,
  Loader2,
  ListFilter,
  User,
} from 'lucide-react';
import { formatDuration } from '@/lib/format';
import { formatDate } from '@/lib/datetime';
import { usePinnedSessionUrl } from '@/hooks/use-pinned-session-url';
import { ListPanelEmpty } from '@/components/shared/list-panel';
import { Card } from '@/components/ui/card';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import type { DanmuComment } from './danmu-parser';
import type { ParseResponse } from './danmu-parser.worker';
import type { I18n, MessageDescriptor } from '@lingui/core';
import { msg, plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';

interface DanmuViewerProps {
  url: string;
  title: string;
}

type FilterMode = 'all' | 'scrolling' | 'top' | 'bottom';

// Held as a descriptor and resolved at render time, so switching locale
// relabels the failure without re-running the parse.
const PARSE_FAILURE = msg`Failed to parse danmu file`;

const NO_COMMENTS: DanmuComment[] = [];

function filterModeLabel(i18n: I18n, mode: FilterMode): string {
  switch (mode) {
    case 'scrolling':
      return i18n._(msg`Scrolling`);
    case 'top':
      return i18n._(msg`Top Fixed`);
    case 'bottom':
      return i18n._(msg`Bottom Fixed`);
    default:
      return i18n._(msg`Filter`);
  }
}

export function formatDanmuOffset(seconds: number): string {
  return formatDuration(seconds, { nullValue: '0s' });
}

const COMMENT_TIME_OPTIONS: Intl.DateTimeFormatOptions = {
  month: 'short',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
};

export function DanmuViewer({ url: currentUrl, title }: DanmuViewerProps) {
  const { i18n } = useLingui();
  const url = usePinnedSessionUrl(currentUrl);
  // Keyed by the file it was parsed from, so switching files shows the new
  // one loading instead of the old one's comments.
  const [parsed, setParsed] = useState<{
    url: string;
    comments: DanmuComment[];
    error: string | MessageDescriptor | null;
  } | null>(null);
  const current = parsed?.url === url ? parsed : null;
  const loading = current === null;
  const comments = current?.comments ?? NO_COMMENTS;
  const error = current?.error ?? null;
  const [searchQuery, setSearchQuery] = useState('');
  const [filterMode, setFilterMode] = useState<FilterMode>('all');

  useEffect(() => {
    const worker = new Worker(
      new URL('./danmu-parser.worker.ts', import.meta.url),
      { type: 'module' },
    );
    worker.addEventListener('message', (event: MessageEvent<ParseResponse>) => {
      if (event.data.type === 'success') {
        setParsed({ url, comments: event.data.comments, error: null });
      } else {
        setParsed({ url, comments: [], error: event.data.message });
      }
      worker.terminate();
    });
    worker.addEventListener('error', () => {
      setParsed({ url, comments: [], error: PARSE_FAILURE });
      worker.terminate();
    });
    worker.postMessage({ type: 'parse', url });

    return () => {
      worker.terminate();
    };
  }, [url]);

  // Lowercased once per file, so a search only scans these strings.
  const searchTexts = useMemo(
    () =>
      comments.map((c) => ({
        content: c.content.toLowerCase(),
        username: c.username?.toLowerCase(),
      })),
    [comments],
  );

  // A file can hold tens of thousands of comments. Filtering on the deferred
  // query lets each keystroke update the input before the list re-filters in
  // a lower-priority render.
  const deferredQuery = useDeferredValue(searchQuery);

  const filteredComments = useMemo(() => {
    const query = deferredQuery.toLowerCase();
    return comments.filter((c, i) => {
      const text = searchTexts[i];
      const matchesSearch =
        text.content.includes(query) || text.username?.includes(query);
      if (!matchesSearch) return false;

      if (filterMode === 'all') return true;
      if (filterMode === 'scrolling')
        return c.mode === 1 || c.mode === 2 || c.mode === 3;
      if (filterMode === 'top') return c.mode === 5;
      if (filterMode === 'bottom') return c.mode === 4;

      return true;
    });
  }, [comments, searchTexts, deferredQuery, filterMode]);

  // Virtual Scrolling
  const rowHeight = 44;
  const [containerHeight, setContainerHeight] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);
  const containerRef = useRef<HTMLDivElement>(null);

  // Measure container height for virtual scrolling
  useEffect(() => {
    if (!containerRef.current) return;

    const resizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        setContainerHeight(entry.contentRect.height);
      }
    });

    resizeObserver.observe(containerRef.current);
    return () => resizeObserver.disconnect();
  }, []);

  const handleScroll = (e: React.UIEvent<HTMLDivElement>) => {
    setScrollTop(e.currentTarget.scrollTop);
  };

  const virtualData = useMemo(() => {
    const totalItems = filteredComments.length;
    const startIndex = Math.max(0, Math.floor(scrollTop / rowHeight) - 5);
    const endIndex = Math.min(
      totalItems,
      Math.ceil((scrollTop + containerHeight) / rowHeight) + 5,
    );

    return {
      items: filteredComments.slice(startIndex, endIndex),
      start: startIndex,
    };
  }, [filteredComments, scrollTop, containerHeight]);

  const priceFormat = useMemo(
    () =>
      new Intl.NumberFormat(i18n.locale, {
        style: 'currency',
        currency: 'CNY',
      }),
    [i18n.locale],
  );

  return (
    <Card
      surface="solid"
      className="h-[85vh] md:h-[600px] w-full overflow-hidden"
    >
      {/* Header */}
      <header className="flex items-center p-4 border-b bg-muted/30 gap-4 shrink-0 h-16 w-full">
        <div className="flex h-10 w-10 items-center justify-center rounded-full bg-primary/10 text-primary shrink-0 border border-primary/20">
          <MessageSquare className="h-5 w-5" />
        </div>
        <div className="min-w-0 flex-1 flex flex-col justify-center">
          <h3
            className="font-bold text-sm tracking-tight truncate leading-tight w-full"
            title={title}
          >
            {title}
          </h3>
          <div className="flex items-center gap-2 mt-0.5 max-w-full">
            <span className="inline-block w-1.5 h-1.5 rounded-full bg-green-500 animate-pulse shrink-0" />
            <span className="text-[11px] font-medium text-muted-foreground uppercase tracking-wider truncate">
              {t(
                i18n,
              )`${plural(comments.length, { one: '# message', other: '# messages' })}`}
            </span>
          </div>
        </div>
      </header>

      {/* Toolbar - Search & Filter */}
      <div className="flex items-center p-2 px-4 border-b bg-background gap-3 shrink-0 h-12">
        <div className="relative flex-1 group flex items-center">
          <Input
            type="search"
            placeholder={i18n._(msg`Search comments...`)}
            aria-label={i18n._(msg`Search comments...`)}
            className="pl-9 h-8 w-full bg-muted/20 border-border/40 focus-visible:ring-1 focus-visible:ring-primary/20 transition-shadow text-xs rounded-full"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
          />
          <Search className="absolute left-3 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground/60 transition-colors group-focus-within:text-primary pointer-events-none z-10" />
        </div>

        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="sm"
              className="h-8 gap-2 text-xs font-medium text-muted-foreground hover:text-foreground"
            >
              <ListFilter className="h-3.5 w-3.5" />
              <span>{filterModeLabel(i18n, filterMode)}</span>
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-40">
            <DropdownMenuItem
              onClick={() => setFilterMode('all')}
              className="text-xs"
            >
              <Trans>All Types</Trans> {filterMode === 'all' && '✓'}
            </DropdownMenuItem>
            <DropdownMenuItem
              onClick={() => setFilterMode('scrolling')}
              className="text-xs"
            >
              <Trans>Scrolling</Trans> {filterMode === 'scrolling' && '✓'}
            </DropdownMenuItem>
            <DropdownMenuItem
              onClick={() => setFilterMode('top')}
              className="text-xs"
            >
              <Trans>Top Fixed</Trans> {filterMode === 'top' && '✓'}
            </DropdownMenuItem>
            <DropdownMenuItem
              onClick={() => setFilterMode('bottom')}
              className="text-xs"
            >
              <Trans>Bottom Fixed</Trans> {filterMode === 'bottom' && '✓'}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>

      {/* Main List */}
      <div
        className="flex-1 overflow-hidden relative bg-background/20"
        ref={containerRef}
      >
        {loading ? (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-4">
            <Loader2 className="h-10 w-10 animate-spin text-primary opacity-30" />
            <p className="text-xs font-medium text-muted-foreground tracking-widest uppercase">
              <Trans>Loading Danmu</Trans>
            </p>
          </div>
        ) : error ? (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-4 p-8 text-center">
            <div className="h-16 w-16 rounded-full bg-destructive/10 flex items-center justify-center text-destructive">
              <AlertCircle className="h-8 w-8" />
            </div>
            <div className="space-y-1">
              <p className="font-bold text-foreground">
                <Trans>Failed to load content</Trans>
              </p>
              <p className="text-xs text-muted-foreground max-w-[300px] leading-relaxed">
                {typeof error === 'string' ? error : i18n._(error)}
              </p>
            </div>
          </div>
        ) : (
          <div
            className="h-full overflow-y-auto scrollbar-thin scrollbar-thumb-border hover:scrollbar-thumb-muted-foreground/30 transition-colors"
            onScroll={handleScroll}
          >
            <div
              style={{
                height: `${rowHeight * filteredComments.length}px`,
                position: 'relative',
              }}
            >
              <div
                className="absolute inset-x-0 top-0"
                style={{
                  transform: `translateY(${virtualData.start * rowHeight}px)`,
                }}
              >
                {filteredComments.length === 0 ? (
                  <ListPanelEmpty
                    icon={Filter}
                    title={<Trans>No results found</Trans>}
                  />
                ) : (
                  virtualData.items.map((comment, index) => {
                    const actualIndex = virtualData.start + index;
                    return (
                      <div
                        key={`${comment.rowId}-${actualIndex}`}
                        className="group flex gap-4 px-4 py-2 hover:bg-muted/50 transition-colors h-[44px] items-center border-b border-border/10 last:border-0"
                      >
                        <div className="w-16 shrink-0 font-mono text-[10px] text-muted-foreground/50 tabular-nums flex items-center gap-1.5 group-hover:text-muted-foreground transition-colors">
                          <Clock className="h-3 w-3 opacity-50" />
                          {formatDanmuOffset(comment.time)}
                        </div>

                        <div className="min-w-0 flex-1 flex items-center gap-3">
                          <div className="flex items-center gap-2 min-w-0">
                            {comment.username ? (
                              <div className="flex items-center gap-1.5 shrink-0">
                                <span className="p-0.5 rounded bg-primary/20 text-primary text-[10px] font-bold tracking-tight px-1.5 uppercase max-w-[100px] truncate border border-primary/20">
                                  {comment.username}
                                </span>
                              </div>
                            ) : (
                              <div className="flex items-center gap-1.5 shrink-0 text-muted-foreground/40">
                                <User className="h-3.5 w-3.5" />
                                <span className="text-[10px] font-mono">
                                  {comment.userHash}
                                </span>
                              </div>
                            )}
                            <div className="text-[13px] font-medium text-foreground/90 group-hover:text-foreground transition-colors truncate">
                              {comment.content}
                            </div>
                            {comment.price && (
                              <Badge
                                variant="secondary"
                                className="shrink-0 text-[10px] h-5 px-1.5 tabular-nums"
                              >
                                {comment.price.estimated && '≈'}
                                {priceFormat.format(comment.price.yuan)}
                              </Badge>
                            )}
                          </div>
                        </div>

                        {comment.timestampMs !== null && (
                          <div className="shrink-0 hidden sm:flex items-center gap-2 opacity-0 group-hover:opacity-100 transition-opacity">
                            <Badge
                              variant="secondary"
                              className="text-[9px] h-5 tabular-nums font-mono px-1.5 bg-muted transition-all"
                            >
                              {formatDate(
                                i18n.locale,
                                comment.timestampMs,
                                COMMENT_TIME_OPTIONS,
                              )}
                            </Badge>
                          </div>
                        )}
                      </div>
                    );
                  })
                )}
              </div>
            </div>
          </div>
        )}
      </div>

      {/* Footer */}
      <footer className="px-4 py-2 border-t bg-muted/20 flex items-center justify-between h-8 shrink-0">
        <span className="text-[10px] text-muted-foreground/60 font-mono tracking-widest uppercase">
          <Trans>Anonymized Metadata • UTF-8 Format</Trans>
        </span>
        <span className="text-[10px] font-bold text-muted-foreground/40 font-mono">
          <Trans>RUST-SREC PRO VIEWER</Trans>
        </span>
      </footer>
    </Card>
  );
}
