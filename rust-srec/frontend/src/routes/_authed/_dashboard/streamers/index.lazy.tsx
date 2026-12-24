import { createLazyFileRoute, useNavigate } from '@tanstack/react-router';
import {
  useQuery,
  useQueryClient,
  keepPreviousData,
} from '@tanstack/react-query';
import { motion, AnimatePresence } from 'motion/react';
import { useMemo, useCallback, useState } from 'react';
import { queryKeys } from '@/api/query-keys';
import { batchUpdateStreamers } from '@/server/functions';
import { platformConfigsQueryOptions } from '@/api/platform-configs';
import type { BatchStreamerAction } from '@/api/schemas';
import {
  StreamerGroupSchema,
  type Streamer,
  type StreamerGroup,
  type StreamerGroupCounts,
} from '@/api/schemas/streamer';
import { templatesQueryOptions } from '@/api/templates';
import { streamersListQueryOptions } from '@/api/streamers';

import { Button } from '@/components/ui/button';
import {
  Plus,
  Users,
  Video,
  Radio,
  LayoutTemplate,
  ListFilter,
  RotateCcw,
  ListChecks,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import type { MessageDescriptor } from '@lingui/core';
import { useLingui } from '@lingui/react';
import { msg, plural } from '@lingui/core/macro';
import { StreamerCard } from '@/components/streamers/streamer-card';
import { StreamerSectionHeading } from '@/components/streamers/streamer-section-heading';
import { SearchInput } from '@/components/shared/search-input';
import { BigoNotificationsAlert } from '@/components/shared/bigo-notifications';
import { getPlatformFromUrl } from '@/lib/platform';
import { useUpdateSearch } from '@/hooks/use-update-search';
import { useListPagination } from '@/hooks/use-list-pagination';
import {
  useBatchActionMutation,
  useBatchSelection,
} from '@/hooks/use-batch-selection';
import { ListPagination } from '@/components/shared/list-pagination';
import { PageEmptyState } from '@/components/shared/list-panel';
import { CreateFab } from '@/components/shared/page-actions';
import { QueryError } from '@/components/shared/query-error';
import { useLiveTitles } from '@/hooks/use-live-titles';
import { useStreamerMutations } from '@/hooks/use-streamer-mutations';
import { Skeleton } from '@/components/ui/skeleton';
import { CardSkeleton } from '@/components/shared/card-skeleton';
import { Badge } from '@/components/ui/badge';
import { DashboardHeader } from '@/components/shared/dashboard-header';
import { containerVariants, itemVariants } from '@/lib/animation';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import { Label } from '@/components/ui/label';
import { StreamerBatchActionBar } from '@/components/streamers/streamer-batch-action-bar';
import { CARD_GRID } from '@/lib/grid';
import { cn } from '@/lib/utils';

export const Route = createLazyFileRoute('/_authed/_dashboard/streamers/')({
  component: StreamersPage,
});

type PriorityFilter = 'all' | 'HIGH' | 'NORMAL' | 'LOW';
type SortOption =
  | 'default'
  | 'name-asc'
  | 'name-desc'
  | 'priority-desc'
  | 'priority-asc'
  | 'updated-desc';

type GroupFilter = 'all' | StreamerGroup;

const GROUP_TABS: { value: GroupFilter; label: MessageDescriptor }[] = [
  { value: 'all', label: msg`All` },
  { value: 'live', label: msg`Live` },
  { value: 'attention', label: msg`Attention` },
  { value: 'waiting', label: msg`Waiting` },
  { value: 'disabled', label: msg`Disabled` },
];

const NO_COUNTS: StreamerGroupCounts = {
  live: 0,
  attention: 0,
  waiting: 0,
  disabled: 0,
};

/**
 * The page's streamers by group, without the empty ones. Disabled streamers
 * can be folded away unless they are all there is, or are being selected.
 */
function sectionsOf(streamers: Streamer[], canFold: boolean) {
  const sections = StreamerGroupSchema.options
    .map((group) => ({
      group,
      items: streamers.filter((streamer) => streamer.group === group),
    }))
    .filter(({ items }) => items.length > 0);
  return sections.map((section) => ({
    ...section,
    foldable: canFold && section.group === 'disabled' && sections.length > 1,
  }));
}

function StreamersPage() {
  const { i18n } = useLingui();
  const navigate = useNavigate();
  const queryClient = useQueryClient();

  const [showsDisabled, setShowsDisabled] = useState(false);

  const search = Route.useSearch();
  const updateSearch = useUpdateSearch<typeof search>();

  // Filters/search/pagination live in the URL so they survive navigation into a
  // streamer detail/edit page and reloads. Selection state stays local.
  const { page, pageSize, paginationProps } = useListPagination({
    search,
    updateSearch,
  });
  const debouncedSearch = search.q ?? '';
  const platformFilter = search.platform ?? 'all';
  const templateFilter = search.template ?? 'all';
  const groupFilter: GroupFilter = search.group ?? 'all';
  const priorityFilter: PriorityFilter = search.priority ?? 'all';
  const sortOption: SortOption = search.sort ?? 'default';

  const activeSecondaryFilterCount =
    Number(priorityFilter !== 'all') + Number(sortOption !== 'default');

  const hasActiveFilters =
    debouncedSearch !== '' ||
    platformFilter !== 'all' ||
    templateFilter !== 'all' ||
    groupFilter !== 'all' ||
    priorityFilter !== 'all';

  // Every filter change goes back to the first page (`page: undefined`).
  const handleGroupChange = useCallback(
    (value: GroupFilter) => {
      updateSearch({
        group: value === 'all' ? undefined : value,
        page: undefined,
      });
    },
    [updateSearch],
  );

  const handlePlatformChange = useCallback(
    (value: string) => {
      updateSearch({
        platform: value === 'all' ? undefined : value,
        page: undefined,
      });
    },
    [updateSearch],
  );

  const handleTemplateChange = useCallback(
    (value: string) => {
      updateSearch({
        template: value === 'all' ? undefined : value,
        page: undefined,
      });
    },
    [updateSearch],
  );

  const clearSecondaryFilters = useCallback(() => {
    updateSearch({
      priority: undefined,
      sort: undefined,
      page: undefined,
    });
  }, [updateSearch]);

  // Fetch Platforms
  const { data: platforms = [] } = useQuery({
    ...platformConfigsQueryOptions,
    staleTime: 60000,
  });

  const { data: templates = [] } = useQuery(templatesQueryOptions);

  // Fetch Streamers
  const {
    data: streamersData,
    isLoading,
    isError,
    error,
    isPlaceholderData,
    refetch,
  } = useQuery({
    ...streamersListQueryOptions({ ...search, size: pageSize }),
    placeholderData: keepPreviousData,
    // Live download state reaches the cards over the live connection, so this
    // only has to catch changes made elsewhere: the same relaxed interval the
    // other list pages use.
    refetchInterval: 10000,
  });

  const streamers = useMemo(() => streamersData?.items ?? [], [streamersData]);
  const totalCount = streamersData?.total || 0;
  const groupCounts = streamersData?.group_counts ?? NO_COUNTS;
  const attentionCount = groupCounts.attention;
  const liveTitles = useLiveTitles(
    streamers.some((streamer) => streamer.group === 'live'),
  );

  // While another page loads, `keepPreviousData` shows the rows of the old one. They are not the
  // ones asked for, so a batch action must not reach them.
  const pageIds = useMemo(
    () => (isPlaceholderData ? [] : streamers.map((streamer) => streamer.id)),
    [streamers, isPlaceholderData],
  );

  const {
    selectionMode,
    selectedIds,
    setSelectedIds,
    allPageSelected,
    handleSelectionChange,
    selectPage,
    clearSelection,
    toggleSelectionMode,
    exitSelectionMode,
  } = useBatchSelection({
    pageIds,
    scope: [
      page,
      pageSize,
      debouncedSearch,
      platformFilter,
      templateFilter,
      groupFilter,
      priorityFilter,
      sortOption,
    ].join('|'),
  });

  const { handleDelete, handleToggle } = useStreamerMutations();

  // The groups follow the default order of the list. Another order spreads
  // each group over the page, and a chosen group needs no heading.
  const isSectioned = groupFilter === 'all' && sortOption === 'default';
  const sections = isSectioned
    ? sectionsOf(streamers, !selectionMode)
    : [{ group: null, items: streamers, foldable: false }];

  const batchMutation = useBatchActionMutation({
    mutationFn: ({
      ids,
      action,
    }: {
      ids: string[];
      action: BatchStreamerAction;
    }) => batchUpdateStreamers({ data: { ids, action } }),
    invalidate: () =>
      void queryClient.invalidateQueries({ queryKey: queryKeys.streamers.all }),
    selection: { setSelectedIds, exitSelectionMode },
    successMessage: (succeeded) =>
      i18n._(
        msg`${plural(succeeded, {
          one: 'Processed # streamer',
          other: 'Processed # streamers',
        })}`,
      ),
    partialMessage: (succeeded, failed) =>
      i18n._(
        msg`${plural(succeeded, {
          one: 'Processed # streamer',
          other: 'Processed # streamers',
        })}; ${failed} failed`,
      ),
    errorMessage: i18n._(msg`Failed to process selected streamers`),
  });

  const handleBatchAction = useCallback(
    (action: BatchStreamerAction) => {
      if (selectedIds.size === 0 || batchMutation.isPending) return;
      batchMutation.mutate({ ids: Array.from(selectedIds), action });
    },
    [selectedIds, batchMutation],
  );

  return (
    <div className="space-y-6">
      {/* Header */}
      <DashboardHeader
        icon={Video}
        title={<Trans>Streamers</Trans>}
        subtitle={<Trans>Manage your monitored channels and downloads</Trans>}
        actions={
          <>
            <SearchInput
              defaultValue={debouncedSearch}
              onSearch={(value) =>
                updateSearch({ q: value || undefined, page: undefined })
              }
              placeholder={i18n._(msg`Search streamers...`)}
              className="flex-1 md:w-56 min-w-[200px]"
            />

            <Badge
              variant="secondary"
              className="h-9 px-3 text-sm whitespace-nowrap"
            >
              {totalCount} <Trans>total</Trans>
            </Badge>
          </>
        }
      >
        <div className="flex w-full flex-col gap-1 rounded-2xl border border-border/60 bg-muted/30 p-1 shadow-xs sm:inline-flex sm:w-auto sm:flex-row sm:items-center sm:gap-0.5 sm:rounded-full">
          {/* On phones the row is shared out by the length of each name, since
              five equal parts would cut the longest one off. */}
          <nav className="flex w-full gap-0.5 sm:w-auto sm:items-center">
            {GROUP_TABS.map((tab) => {
              const isActive = groupFilter === tab.value;
              return (
                <button
                  key={tab.value}
                  onClick={() => handleGroupChange(tab.value)}
                  aria-pressed={isActive}
                  className={cn(
                    'flex h-8 min-w-0 flex-1 basis-auto items-center justify-center gap-1.5 rounded-full px-1.5 text-xs font-medium transition-colors sm:flex-none sm:px-3 sm:text-sm',
                    isActive
                      ? 'bg-background text-primary shadow-xs ring-1 ring-border/50'
                      : 'text-muted-foreground hover:bg-background/60 hover:text-foreground',
                  )}
                >
                  <span className="truncate">{i18n._(tab.label)}</span>{' '}
                  {tab.value === 'attention' && attentionCount > 0 && (
                    <span className="rounded-full bg-amber-500/15 px-1.5 text-[11px] leading-4 font-semibold tabular-nums text-amber-700 dark:text-amber-400">
                      {attentionCount}
                    </span>
                  )}
                </button>
              );
            })}
          </nav>

          <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto_auto_auto] gap-1 sm:contents">
            <Select value={platformFilter} onValueChange={handlePlatformChange}>
              <SelectTrigger
                aria-label={i18n._(msg`Platform`)}
                className={`h-8 w-full rounded-full border-none px-2.5 shadow-none transition-colors hover:bg-background/60 focus-visible:ring-2 sm:w-40 ${
                  platformFilter === 'all'
                    ? 'text-muted-foreground dark:bg-transparent'
                    : 'bg-background text-foreground shadow-xs dark:bg-background'
                }`}
              >
                <div className="flex min-w-0 items-center gap-2">
                  <Radio
                    className={`h-3.5 w-3.5 shrink-0 ${
                      platformFilter === 'all'
                        ? 'text-muted-foreground'
                        : 'text-primary'
                    }`}
                  />
                  <span className="truncate">
                    <SelectValue placeholder={i18n._(msg`Platform`)} />
                  </span>
                </div>
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">
                  <Trans>All Platforms</Trans>
                </SelectItem>
                {platforms.map((p) => (
                  <SelectItem key={p.id} value={p.id}>
                    {p.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>

            <Select value={templateFilter} onValueChange={handleTemplateChange}>
              <SelectTrigger
                aria-label={i18n._(msg`Template`)}
                className={`h-8 w-full rounded-full border-none px-2.5 shadow-none transition-colors hover:bg-background/60 focus-visible:ring-2 sm:w-40 ${
                  templateFilter === 'all'
                    ? 'text-muted-foreground dark:bg-transparent'
                    : 'bg-background text-foreground shadow-xs dark:bg-background'
                }`}
              >
                <div className="flex min-w-0 items-center gap-2">
                  <LayoutTemplate
                    className={`h-3.5 w-3.5 shrink-0 ${
                      templateFilter === 'all'
                        ? 'text-muted-foreground'
                        : 'text-primary'
                    }`}
                  />
                  <span className="truncate">
                    <SelectValue placeholder={i18n._(msg`Template`)} />
                  </span>
                </div>
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">
                  <Trans>All Templates</Trans>
                </SelectItem>
                <SelectItem value="__unassigned__">
                  <Trans>No template assigned</Trans>
                </SelectItem>
                {templates.map((template) => (
                  <SelectItem key={template.id} value={template.id}>
                    {template.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>

            <Popover>
              <PopoverTrigger asChild>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={i18n._(msg`More filters`)}
                  className={`h-8 rounded-full px-2.5 ${
                    activeSecondaryFilterCount > 0
                      ? 'bg-background text-primary shadow-xs ring-1 ring-border/50'
                      : 'text-muted-foreground hover:bg-background/60 hover:text-foreground'
                  }`}
                >
                  <ListFilter className="h-3.5 w-3.5" />
                  <span className="hidden md:inline">
                    <Trans>Filters</Trans>
                  </span>
                  {activeSecondaryFilterCount > 0 && (
                    <span className="flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[10px] font-semibold text-primary-foreground">
                      {activeSecondaryFilterCount}
                    </span>
                  )}
                </Button>
              </PopoverTrigger>
              <PopoverContent
                align="end"
                className="w-[calc(100vw-2rem)] rounded-2xl p-0 sm:w-80"
              >
                <div className="flex items-center justify-between border-b px-4 py-3">
                  <div>
                    <p className="font-semibold">
                      <Trans>More filters</Trans>
                    </p>
                    <p className="text-xs text-muted-foreground">
                      <Trans>Refine and sort streamers</Trans>
                    </p>
                  </div>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={activeSecondaryFilterCount === 0}
                    onClick={clearSecondaryFilters}
                    className="rounded-full text-muted-foreground"
                  >
                    <RotateCcw className="h-3.5 w-3.5" />
                    <Trans>Clear</Trans>
                  </Button>
                </div>

                <div className="space-y-5 p-4">
                  <div className="grid grid-cols-2 gap-3">
                    <div className="space-y-2">
                      <Label htmlFor="streamer-filter-priority">
                        <Trans>Priority</Trans>
                      </Label>
                      <Select
                        value={priorityFilter}
                        onValueChange={(value) => {
                          updateSearch({
                            priority:
                              value === 'all'
                                ? undefined
                                : (value as Exclude<PriorityFilter, 'all'>),
                            page: undefined,
                          });
                        }}
                      >
                        <SelectTrigger
                          id="streamer-filter-priority"
                          className="w-full rounded-xl"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="all">
                            <Trans>Any priority</Trans>
                          </SelectItem>
                          <SelectItem value="HIGH">
                            <Trans>High</Trans>
                          </SelectItem>
                          <SelectItem value="NORMAL">
                            <Trans>Normal</Trans>
                          </SelectItem>
                          <SelectItem value="LOW">
                            <Trans>Low</Trans>
                          </SelectItem>
                        </SelectContent>
                      </Select>
                    </div>

                    <div className="space-y-2">
                      <Label htmlFor="streamer-filter-sort">
                        <Trans>Sort by</Trans>
                      </Label>
                      <Select
                        value={sortOption}
                        onValueChange={(value) => {
                          updateSearch({
                            sort:
                              value === 'default'
                                ? undefined
                                : (value as Exclude<SortOption, 'default'>),
                            page: undefined,
                          });
                        }}
                      >
                        <SelectTrigger
                          id="streamer-filter-sort"
                          className="w-full rounded-xl"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="default">
                            <Trans>Default</Trans>
                          </SelectItem>
                          <SelectItem value="updated-desc">
                            <Trans>Recently updated</Trans>
                          </SelectItem>
                          <SelectItem value="name-asc">
                            <Trans>Name A-Z</Trans>
                          </SelectItem>
                          <SelectItem value="name-desc">
                            <Trans>Name Z-A</Trans>
                          </SelectItem>
                          <SelectItem value="priority-desc">
                            <Trans>Priority high-low</Trans>
                          </SelectItem>
                          <SelectItem value="priority-asc">
                            <Trans>Priority low-high</Trans>
                          </SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                  </div>
                </div>
              </PopoverContent>
            </Popover>

            <div
              className="h-5 w-px shrink-0 self-center bg-border"
              aria-hidden="true"
            />

            <Button
              variant="ghost"
              size="sm"
              onClick={toggleSelectionMode}
              aria-pressed={selectionMode}
              aria-label={i18n._(msg`Select streamers`)}
              className={`h-8 rounded-full px-2.5 ${
                selectionMode
                  ? 'bg-background text-primary shadow-xs ring-1 ring-border/50'
                  : 'text-muted-foreground hover:bg-background/60 hover:text-foreground'
              }`}
            >
              <ListChecks className="h-3.5 w-3.5" />
              <span className="hidden lg:inline">
                <Trans>Select</Trans>
              </span>
            </Button>
          </div>
        </div>
      </DashboardHeader>

      {/* Content Content */}
      <div className="pb-20">
        <BigoNotificationsAlert
          hasBigoStreamers={streamers.some(
            (streamer) => getPlatformFromUrl(streamer.url) === 'bigo',
          )}
          className="mb-6"
        />
        {/* initial={false}: a list already there on the first render (server
            rendered, or loaded while hovering the link) shows at once rather
            than fading in from invisible; later swaps still animate. */}
        <AnimatePresence mode="wait" initial={false}>
          {isError && !streamersData ? (
            <QueryError
              key="error"
              title={<Trans>Failed to load streamers</Trans>}
              error={error}
              onRetry={() => void refetch()}
            />
          ) : isLoading ? (
            <motion.div
              key="loading"
              initial={false}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0, transition: { duration: 0.1 } }}
              className={cn(CARD_GRID, 'gap-6')}
            >
              {[1, 2, 3, 4, 5, 6, 7, 8].map((i) => (
                <CardSkeleton key={i}>
                  <div className="flex items-center gap-3">
                    <Skeleton className="h-10 w-10 rounded-full" />
                    <div className="space-y-1 flex-1">
                      <Skeleton className="h-4 w-3/4" />
                      <Skeleton className="h-3 w-1/2" />
                    </div>
                  </div>
                  <Skeleton className="h-24 w-full rounded-md" />
                </CardSkeleton>
              ))}
            </motion.div>
          ) : streamers.length > 0 ? (
            <motion.div
              key="list"
              className={cn(
                CARD_GRID,
                'gap-6 transition-opacity duration-200',
                isPlaceholderData && 'opacity-60',
              )}
              inert={isPlaceholderData}
              aria-busy={isPlaceholderData}
              variants={containerVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
            >
              {/* One list of siblings, so a card that changes section keeps its
                  state, such as an open menu. */}
              {sections.flatMap(({ group, items, foldable }) => [
                ...(group
                  ? [
                      <motion.div
                        key={`section-${group}`}
                        variants={itemVariants}
                        className="col-span-full -mb-2 not-first:mt-2"
                      >
                        <StreamerSectionHeading
                          group={group}
                          count={groupCounts[group]}
                          {...(foldable && {
                            expanded: showsDisabled,
                            onToggle: () => setShowsDisabled((shown) => !shown),
                          })}
                        />
                      </motion.div>,
                    ]
                  : []),
                ...(foldable && !showsDisabled ? [] : items).map((streamer) => (
                  <motion.div key={streamer.id} variants={itemVariants}>
                    <StreamerCard
                      streamer={streamer}
                      title={liveTitles.get(streamer.id)}
                      selectionMode={selectionMode}
                      isSelected={selectedIds.has(streamer.id)}
                      onSelectionChange={handleSelectionChange}
                      onDelete={handleDelete}
                      onToggle={handleToggle}
                    />
                  </motion.div>
                )),
              ])}
            </motion.div>
          ) : (
            <PageEmptyState
              key="empty"
              icon={Users}
              title={
                hasActiveFilters ? (
                  <Trans>No streamers found</Trans>
                ) : (
                  <Trans>No streamers yet</Trans>
                )
              }
              help={
                hasActiveFilters ? (
                  <Trans>
                    Try adjusting your search or filters, or add a new streamer
                    to start monitoring.
                  </Trans>
                ) : (
                  <Trans>
                    Paste the address of a channel to record it whenever it goes
                    live.
                  </Trans>
                )
              }
              action={
                <Button
                  onClick={() => navigate({ to: '/streamers/new' })}
                  size="lg"
                >
                  <Plus className="mr-2 h-5 w-5" />
                  <Trans>Add Streamer</Trans>
                </Button>
              }
            />
          )}
        </AnimatePresence>

        <ListPagination
          {...paginationProps}
          totalCount={streamersData?.total}
          aria-label={i18n._(msg`Streamer pagination`)}
        />

        <AnimatePresence>
          {!selectionMode && (
            <CreateFab
              label={i18n._(msg`Add Streamer`)}
              onClick={() => navigate({ to: '/streamers/new' })}
            />
          )}
        </AnimatePresence>
      </div>

      <AnimatePresence>
        {selectionMode && (
          <StreamerBatchActionBar
            selectedCount={selectedIds.size}
            pageCount={pageIds.length}
            allPageSelected={allPageSelected}
            templates={templates}
            isPending={batchMutation.isPending}
            onSelectPage={selectPage}
            onClearSelection={clearSelection}
            onAction={handleBatchAction}
            onExit={toggleSelectionMode}
          />
        )}
      </AnimatePresence>
    </div>
  );
}
