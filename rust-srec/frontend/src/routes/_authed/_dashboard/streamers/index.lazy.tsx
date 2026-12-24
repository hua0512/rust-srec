import { createLazyFileRoute, useNavigate } from '@tanstack/react-router';
import {
  useQuery,
  useQueryClient,
  keepPreviousData,
} from '@tanstack/react-query';
import { motion, AnimatePresence } from 'motion/react';
import { useMemo, useCallback } from 'react';
import { queryKeys } from '@/api/query-keys';
import { batchUpdateStreamers } from '@/server/functions';
import { platformConfigsQueryOptions } from '@/api/platform-configs';
import type { BatchStreamerAction } from '@/api/schemas';
import { templatesQueryOptions } from '@/api/templates';
import { streamersListQueryOptions } from '@/api/streamers';

import { Button } from '@/components/ui/button';
import {
  Plus,
  Users,
  Video,
  Wifi,
  WifiOff,
  AlertTriangle,
  Ban,
  Radio,
  LayoutTemplate,
  ListFilter,
  RotateCcw,
  ListChecks,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg, plural } from '@lingui/core/macro';
import { StreamerCard } from '@/components/streamers/streamer-card';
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
import { Checkbox } from '@/components/ui/checkbox';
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
  | 'state-asc'
  | 'updated-desc';

function StreamersPage() {
  const { i18n } = useLingui();
  const navigate = useNavigate();
  const queryClient = useQueryClient();

  // State filters defined inside the component to ensure they are re-translated when locale changes
  const STATE_FILTERS = [
    { value: 'all', label: i18n._(msg`All`), icon: Users },
    { value: 'LIVE', label: i18n._(msg`Live`), icon: Wifi },
    { value: 'NOT_LIVE', label: i18n._(msg`Offline`), icon: WifiOff },
    { value: 'ERROR', label: i18n._(msg`Error`), icon: AlertTriangle },
    { value: 'DISABLED', label: i18n._(msg`Disabled`), icon: Ban },
  ];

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
  const stateFilter = search.state ?? 'all';
  const priorityFilter: PriorityFilter = search.priority ?? 'all';
  const exceptionalStates = useMemo(
    () => search.exceptional ?? [],
    [search.exceptional],
  );
  const sortOption: SortOption = search.sort ?? 'default';

  const exceptionalStateOptions = [
    { value: 'OUT_OF_SPACE', label: i18n._(msg`Out of space`) },
    { value: 'FATAL_ERROR', label: i18n._(msg`Fatal error`) },
    { value: 'NOT_FOUND', label: i18n._(msg`Streamer not found`) },
    {
      value: 'TEMPORAL_DISABLED',
      label: i18n._(msg`Temporarily disabled`),
    },
  ];

  const activeSecondaryFilterCount =
    Number(priorityFilter !== 'all') +
    Number(exceptionalStates.length > 0) +
    Number(sortOption !== 'default');

  const hasActiveFilters =
    debouncedSearch !== '' ||
    platformFilter !== 'all' ||
    templateFilter !== 'all' ||
    stateFilter !== 'all' ||
    priorityFilter !== 'all' ||
    exceptionalStates.length > 0;

  // Handlers — selecting a primary state clears exceptional-state checkboxes and
  // vice versa (the two feed the same `state` query arg); every filter change
  // resets to the first page via `page: undefined`.
  const handleStateChange = useCallback(
    (value: string) => {
      updateSearch({
        state: value === 'all' ? undefined : value,
        exceptional: undefined,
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

  const handleExceptionalStateChange = useCallback(
    (value: string, checked: boolean) => {
      const next = checked
        ? exceptionalStates.includes(value)
          ? exceptionalStates
          : [...exceptionalStates, value]
        : exceptionalStates.filter((state) => state !== value);
      updateSearch({
        exceptional: next.length > 0 ? next : undefined,
        state: undefined,
        page: undefined,
      });
    },
    [exceptionalStates, updateSearch],
  );

  const clearSecondaryFilters = useCallback(() => {
    updateSearch({
      priority: undefined,
      exceptional: undefined,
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
      stateFilter,
      priorityFilter,
      exceptionalStates.join(','),
      sortOption,
    ].join('|'),
  });

  const { handleDelete, handleToggle } = useStreamerMutations();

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
          <nav className="grid w-full grid-cols-5 gap-0.5 sm:flex sm:w-auto sm:items-center">
            {STATE_FILTERS.map((filter) => {
              const Icon = filter.icon;
              const isActive =
                exceptionalStates.length === 0 && stateFilter === filter.value;
              return (
                <button
                  key={filter.value}
                  onClick={() => handleStateChange(filter.value)}
                  aria-pressed={isActive}
                  className={`flex h-8 min-w-0 items-center justify-center gap-2 rounded-full px-1.5 text-xs font-medium transition-colors sm:px-3 sm:text-sm ${
                    isActive
                      ? 'bg-background text-primary shadow-xs ring-1 ring-border/50'
                      : 'text-muted-foreground hover:bg-background/60 hover:text-foreground'
                  }`}
                >
                  <Icon className="hidden h-3.5 w-3.5 shrink-0 sm:block" />
                  <span className="truncate">{filter.label}</span>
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
                          <SelectItem value="state-asc">
                            <Trans>State</Trans>
                          </SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                  </div>

                  <div className="space-y-3 border-t pt-4">
                    <Label>
                      <Trans>Exceptional states</Trans>
                    </Label>
                    <div className="grid grid-cols-2 gap-3">
                      {exceptionalStateOptions.map((option) => {
                        const checked = exceptionalStates.includes(
                          option.value,
                        );
                        const id = `exception-state-${option.value}`;
                        return (
                          <Label
                            key={option.value}
                            htmlFor={id}
                            className="cursor-pointer font-normal"
                          >
                            <Checkbox
                              id={id}
                              checked={checked}
                              onCheckedChange={(nextChecked) =>
                                handleExceptionalStateChange(
                                  option.value,
                                  nextChecked === true,
                                )
                              }
                            />
                            <span className="truncate">{option.label}</span>
                          </Label>
                        );
                      })}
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
              {streamers.map((streamer) => (
                <motion.div key={streamer.id} variants={itemVariants}>
                  <StreamerCard
                    streamer={streamer}
                    selectionMode={selectionMode}
                    isSelected={selectedIds.has(streamer.id)}
                    onSelectionChange={handleSelectionChange}
                    onDelete={handleDelete}
                    onToggle={handleToggle}
                  />
                </motion.div>
              ))}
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
