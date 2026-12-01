import React, { Suspense, useCallback, useMemo, useState } from 'react';
import { createLazyFileRoute } from '@tanstack/react-router';
import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
} from '@tanstack/react-query';
import {
  Activity,
  CheckCircle2,
  Clock,
  Download,
  Filter,
  Loader2,
  Plus,
  SearchX,
  Square,
  XCircle,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import { DashboardHeader } from '@/components/shared/dashboard-header';
import { SearchInput } from '@/components/shared/search-input';
import { FILTER_PILL_GROUP, FilterPill } from '@/components/shared/filter-pill';
import { ListPagination } from '@/components/shared/list-pagination';
import { PageEmptyState } from '@/components/shared/list-panel';
import { QueryError } from '@/components/shared/query-error';
import { CardSkeleton } from '@/components/shared/card-skeleton';
import { Button } from '@/components/ui/button';
import { Switch } from '@/components/ui/switch';
import { Label } from '@/components/ui/label';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { DownloadCard } from '@/components/downloads/download-card';
import { NewDownloadDialog } from '@/components/downloads/new-download-dialog';
import { RetryDownloadDialog } from '@/components/downloads/retry-download-dialog';
import { useDirectDownloadsWs } from '@/hooks/use-direct-downloads-ws';
import { useUpdateSearch } from '@/hooks/use-update-search';
import {
  directDownloadsListQueryOptions,
  directDownloadStatsQueryOptions,
  invalidateDirectDownloadQueries,
} from '@/api/direct-downloads';
import {
  cancelDirectDownload,
  deleteDirectDownload,
} from '@/server/functions/direct-downloads';
import type {
  DirectDownload,
  DirectDownloadFile,
  DirectDownloadStatus,
} from '@/api/schemas/direct-downloads';
import { CARD_GRID, STAT_GRID } from '@/lib/grid';
import { formatSpeed } from '@/lib/format';
import { errorMessage } from '@/lib/api-error';
import {
  getDirectDownloadFileDownloadUrl,
  getDirectDownloadFileUrl,
} from '@/lib/url';
import { resolvePlayerMediaType } from '@/lib/media';
import { isLocalDesktopBackend } from '@/desktop/desktop-auth';
import { openDesktopExternalUrl } from '@/desktop/desktop-settings';
import { isDesktopBuild } from '@/utils/desktop';
import {
  isTauriRuntime,
  openRecordingInPlayer,
  revealItemInDir,
} from '@/utils/tauri';

const PlayerCard = React.lazy(() =>
  import('@/components/player/player-card').then((module) => ({
    default: module.PlayerCard,
  })),
);

export const Route = createLazyFileRoute('/_authed/_dashboard/downloads/')({
  component: DownloadsPage,
});

type DownloadsSearch = ReturnType<typeof Route.useSearch>;
type FilterStatus = NonNullable<DownloadsSearch['status']>;

const DEFAULT_LIMIT = 24;

function saveAs(href: string, filename: string) {
  const anchor = document.createElement('a');
  anchor.href = href;
  anchor.download = filename;
  anchor.rel = 'noopener';
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
}

function DownloadsPage() {
  const { i18n } = useLingui();
  const { user } = Route.useRouteContext();
  const search = Route.useSearch();
  const updateSearch = useUpdateSearch<typeof search>();
  const queryClient = useQueryClient();

  const accessToken = user?.token?.access_token;
  const {
    status: wsStatus,
    liveMetrics,
    activeSpeedBytesPerSec,
  } = useDirectDownloadsWs(accessToken);

  const [newDialogOpen, setNewDialogOpen] = useState(false);
  const [retryTarget, setRetryTarget] = useState<DirectDownload | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<DirectDownload | null>(null);
  const [deleteFilesOnDisk, setDeleteFilesOnDisk] = useState(false);
  const [playingFile, setPlayingFile] = useState<{
    download: DirectDownload;
    file: DirectDownloadFile;
  } | null>(null);
  const [cancellingId, setCancellingId] = useState<string | null>(null);

  const limit = search.limit || DEFAULT_LIMIT;
  const currentPage = search.page || 1;
  const statusFilter: DirectDownloadStatus | undefined =
    search.status && search.status !== 'all' ? search.status : undefined;

  const listQuery = useQuery({
    ...directDownloadsListQueryOptions({
      status: statusFilter,
      search: search.search || undefined,
      limit,
      offset: (currentPage - 1) * limit,
    }),
    placeholderData: keepPreviousData,
    refetchInterval: wsStatus === 'connected' ? false : 15_000,
  });

  const statsQuery = useQuery({
    ...directDownloadStatsQueryOptions,
    refetchInterval: wsStatus === 'connected' ? false : 15_000,
  });

  const cancelMutation = useMutation({
    mutationFn: (id: string) => cancelDirectDownload({ data: id }),
    onMutate: (id) => setCancellingId(id),
    onSuccess: () => {
      void invalidateDirectDownloadQueries(queryClient);
      toast.success(i18n._(msg`Cancellation requested`));
    },
    onError: (err) => {
      toast.error(errorMessage(err, i18n._(msg`Failed to stop download`)));
    },
    onSettled: () => setCancellingId(null),
  });

  const deleteMutation = useMutation({
    mutationFn: (input: { id: string; delete_files: boolean }) =>
      deleteDirectDownload({ data: input }),
    onSuccess: (res) => {
      void invalidateDirectDownloadQueries(queryClient);
      if (res.files_deleted > 0) {
        toast.success(
          i18n._(msg`Download and ${res.files_deleted} file(s) deleted`),
        );
      } else {
        toast.success(i18n._(msg`Download deleted`));
      }
      setDeleteTarget(null);
      setDeleteFilesOnDisk(false);
    },
    onError: (err) => {
      toast.error(errorMessage(err, i18n._(msg`Failed to delete download`)));
    },
  });

  const handleCancel = useCallback(
    (download: DirectDownload) => {
      cancelMutation.mutate(download.id);
    },
    [cancelMutation],
  );

  const handleDeleteOpen = useCallback((download: DirectDownload) => {
    setDeleteFilesOnDisk(false);
    setDeleteTarget(download);
  }, []);

  const handleSaveFile = useCallback(
    (download: DirectDownload, file: DirectDownloadFile) => {
      if (isLocalDesktopBackend()) {
        revealItemInDir(file.path).catch((err: unknown) => {
          toast.error(
            errorMessage(err, i18n._(msg`Could not show the file in folder`)),
          );
        });
        return;
      }

      const url = getDirectDownloadFileDownloadUrl(
        download.id,
        file.index,
        accessToken,
      );
      if (!url) {
        toast.error(i18n._(msg`Invalid download URL`));
        return;
      }

      if (isDesktopBuild() && isTauriRuntime()) {
        openDesktopExternalUrl(url).catch((err: unknown) => {
          toast.error(
            errorMessage(err, i18n._(msg`Failed to open the download link`)),
          );
        });
        return;
      }

      saveAs(url, file.filename);
    },
    [accessToken, i18n],
  );

  const handleOpenExternalFile = useCallback(
    (_download: DirectDownload, file: DirectDownloadFile) => {
      openRecordingInPlayer(file.path).catch((err: unknown) => {
        toast.error(
          errorMessage(err, i18n._(msg`Could not open in external player`)),
        );
      });
    },
    [i18n],
  );

  const handlePlayFile = useCallback(
    (download: DirectDownload, file: DirectDownloadFile) => {
      setPlayingFile({ download, file });
    },
    [],
  );

  const handlePageIndexChange = useCallback(
    (index: number) =>
      updateSearch({ page: index > 0 ? index + 1 : undefined }),
    [updateSearch],
  );

  const statusFilters: {
    value: FilterStatus;
    label: string;
    icon: typeof Filter;
  }[] = useMemo(
    () => [
      { value: 'all', label: i18n._(msg`All`), icon: Filter },
      { value: 'DOWNLOADING', label: i18n._(msg`Downloading`), icon: Activity },
      { value: 'PENDING', label: i18n._(msg`Pending`), icon: Clock },
      { value: 'COMPLETED', label: i18n._(msg`Completed`), icon: CheckCircle2 },
      { value: 'FAILED', label: i18n._(msg`Failed`), icon: XCircle },
      { value: 'CANCELLED', label: i18n._(msg`Cancelled`), icon: Square },
    ],
    [i18n],
  );

  const stats = statsQuery.data;
  const items = listQuery.data?.items ?? [];
  const activeCount = (stats?.pending ?? 0) + (stats?.downloading ?? 0);
  const displaySpeed =
    wsStatus === 'connected'
      ? activeSpeedBytesPerSec
      : (stats?.active_speed_bytes_per_sec ?? 0);
  const hasFilters = Boolean(
    (search.status && search.status !== 'all') || search.search?.trim(),
  );

  const playingUrl = playingFile
    ? getDirectDownloadFileUrl(
        playingFile.download.id,
        playingFile.file.index,
        accessToken,
      )
    : null;

  return (
    <div className="min-h-screen space-y-6">
      <DashboardHeader
        icon={Download}
        title={<Trans>Downloads</Trans>}
        subtitle={
          <Trans>
            One-shot downloads for live and VOD FLV or HLS (M3U8) streams
          </Trans>
        }
        actions={
          <Button
            onClick={() => setNewDialogOpen(true)}
            size="sm"
            className="gap-1.5"
          >
            <Plus className="h-4 w-4" />
            <Trans>New Download</Trans>
          </Button>
        }
      >
        <div className="flex flex-wrap items-center gap-3">
          <div className={FILTER_PILL_GROUP}>
            {statusFilters.map((option) => (
              <FilterPill
                key={option.value}
                isActive={(search.status ?? 'all') === option.value}
                onClick={() =>
                  updateSearch({
                    status: option.value === 'all' ? undefined : option.value,
                    page: undefined,
                  })
                }
              >
                <option.icon className="h-3.5 w-3.5" />
                {option.label}
              </FilterPill>
            ))}
          </div>
          <SearchInput
            defaultValue={search.search ?? ''}
            onSearch={(value) =>
              updateSearch({ search: value || undefined, page: undefined })
            }
            placeholder={i18n._(msg`Search downloads...`)}
            className="w-full sm:w-64"
          />
        </div>
      </DashboardHeader>

      <div className="space-y-6 px-4 pb-10 md:px-8">
        {/* Stats tiles */}
        <div className="@container">
          <div className={`${STAT_GRID} gap-3`}>
            <div className="rounded-xl border border-border/50 bg-card/60 p-4 backdrop-blur-sm">
              <p className="text-xs text-muted-foreground">
                <Trans context="downloads">Active</Trans>
              </p>
              <div className="mt-1 flex items-baseline justify-between gap-2">
                <span className="text-2xl font-bold tracking-tight">
                  {activeCount}
                </span>
                {displaySpeed > 0 && (
                  <span className="text-xs font-medium text-blue-600 dark:text-blue-400">
                    {formatSpeed(displaySpeed)}
                  </span>
                )}
              </div>
            </div>

            <div className="rounded-xl border border-border/50 bg-card/60 p-4 backdrop-blur-sm">
              <p className="text-xs text-muted-foreground">
                <Trans>Completed</Trans>
              </p>
              <p className="mt-1 text-2xl font-bold tracking-tight text-emerald-600 dark:text-emerald-400">
                {stats?.completed ?? 0}
              </p>
            </div>

            <div className="rounded-xl border border-border/50 bg-card/60 p-4 backdrop-blur-sm">
              <p className="text-xs text-muted-foreground">
                <Trans>Failed</Trans>
              </p>
              <p className="mt-1 text-2xl font-bold tracking-tight text-destructive">
                {stats?.failed ?? 0}
              </p>
            </div>

            <div className="rounded-xl border border-border/50 bg-card/60 p-4 backdrop-blur-sm">
              <p className="text-xs text-muted-foreground">
                <Trans>Total</Trans>
              </p>
              <p className="mt-1 text-2xl font-bold tracking-tight">
                {stats?.total ?? 0}
              </p>
            </div>
          </div>
        </div>

        {/* Downloads Grid */}
        {listQuery.isError ? (
          <QueryError
            title={<Trans>Failed to load downloads</Trans>}
            error={listQuery.error}
            onRetry={() => void listQuery.refetch()}
          />
        ) : listQuery.isLoading ||
          (items.length === 0 &&
            currentPage > 1 &&
            (listQuery.data?.total ?? 0) > 0) ? (
          <div className={`${CARD_GRID} gap-4`}>
            {Array.from({ length: 6 }).map((_, idx) => (
              <CardSkeleton key={idx} />
            ))}
          </div>
        ) : items.length === 0 ? (
          <PageEmptyState
            icon={hasFilters ? SearchX : Download}
            title={
              hasFilters ? (
                <Trans>No matching downloads</Trans>
              ) : (
                <Trans>No downloads yet</Trans>
              )
            }
            help={
              hasFilters ? (
                <Trans>Try adjusting your status filter or search query.</Trans>
              ) : (
                <Trans>
                  Paste an FLV or HLS (M3U8) URL to start a direct download.
                </Trans>
              )
            }
            action={
              hasFilters ? (
                <Button
                  variant="outline"
                  onClick={() =>
                    updateSearch({
                      status: undefined,
                      search: undefined,
                      page: undefined,
                    })
                  }
                >
                  <Trans>Clear filters</Trans>
                </Button>
              ) : (
                <Button
                  onClick={() => setNewDialogOpen(true)}
                  className="gap-1.5"
                >
                  <Plus className="h-4 w-4" />
                  <Trans>New Download</Trans>
                </Button>
              )
            }
          />
        ) : (
          <div className={`${CARD_GRID} gap-4`}>
            {items.map((download) => (
              <DownloadCard
                key={download.id}
                download={download}
                liveMetrics={liveMetrics[download.id]}
                isCancelling={cancellingId === download.id}
                onCancel={handleCancel}
                onRetry={setRetryTarget}
                onDelete={handleDeleteOpen}
                onPlayFile={handlePlayFile}
                onSaveFile={handleSaveFile}
                onOpenExternalFile={handleOpenExternalFile}
              />
            ))}
          </div>
        )}

        <ListPagination
          pageIndex={currentPage - 1}
          totalCount={listQuery.data?.total}
          pageSize={limit}
          onPageIndexChange={handlePageIndexChange}
          onPageSizeChange={(size) =>
            updateSearch({ limit: size, page: undefined })
          }
        />
      </div>

      <NewDownloadDialog open={newDialogOpen} onOpenChange={setNewDialogOpen} />

      <RetryDownloadDialog
        download={retryTarget}
        onOpenChange={(open) => {
          if (!open) setRetryTarget(null);
        }}
      />

      {/* Delete confirmation */}
      <AlertDialog
        open={Boolean(deleteTarget)}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              <Trans>Delete Download</Trans>
            </AlertDialogTitle>
            <AlertDialogDescription>
              <Trans>
                Remove “{deleteTarget?.name}” from download history?
              </Trans>
            </AlertDialogDescription>
          </AlertDialogHeader>

          {deleteTarget && deleteTarget.files.length > 0 && (
            <div className="flex items-center justify-between rounded-lg border border-border/60 p-3">
              <div className="space-y-0.5 pr-4">
                <Label htmlFor="delete-files-switch" className="text-sm">
                  <Trans>Also delete files on disk</Trans>
                </Label>
                <p className="text-xs text-muted-foreground">
                  <Trans>
                    Permanently deletes {deleteTarget.files.length} saved output
                    file(s).
                  </Trans>
                </p>
              </div>
              <Switch
                id="delete-files-switch"
                checked={deleteFilesOnDisk}
                onCheckedChange={setDeleteFilesOnDisk}
              />
            </div>
          )}

          <AlertDialogFooter>
            <AlertDialogCancel disabled={deleteMutation.isPending}>
              <Trans>Cancel</Trans>
            </AlertDialogCancel>
            <AlertDialogAction
              disabled={deleteMutation.isPending}
              className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
              onClick={(e) => {
                e.preventDefault();
                if (!deleteTarget) return;
                deleteMutation.mutate({
                  id: deleteTarget.id,
                  delete_files: deleteFilesOnDisk,
                });
              }}
            >
              {deleteMutation.isPending && (
                <Loader2 className="mr-2 h-4 w-4 animate-spin" />
              )}
              <Trans>Delete</Trans>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      {/* Inline output playback dialog */}
      <Dialog
        open={Boolean(playingFile)}
        onOpenChange={(open) => {
          if (!open) setPlayingFile(null);
        }}
      >
        <DialogContent className="sm:max-w-4xl">
          <DialogHeader>
            <DialogTitle className="truncate">
              {playingFile?.download.name}
            </DialogTitle>
            <DialogDescription className="truncate font-mono text-xs">
              {playingFile?.file.filename}
            </DialogDescription>
          </DialogHeader>
          {playingFile && playingUrl && (
            <div className="w-full min-h-[360px]">
              <Suspense
                fallback={
                  <div className="flex h-[360px] items-center justify-center rounded-xl bg-muted/20">
                    <Loader2 className="h-8 w-8 animate-spin text-muted-foreground" />
                  </div>
                }
              >
                <PlayerCard
                  url={playingUrl}
                  title={playingFile.file.filename}
                  mediaType={resolvePlayerMediaType(
                    undefined,
                    playingFile.file.filename,
                  )}
                  isLive={false}
                />
              </Suspense>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </div>
  );
}
