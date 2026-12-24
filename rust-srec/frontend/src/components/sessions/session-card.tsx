import { memo, useState, type CSSProperties, type ReactNode } from 'react';
import { Link, useRouter } from '@tanstack/react-router';
import { useQueryClient } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import { deleteSession } from '@/server/functions/sessions';
import { toast } from 'sonner';
import { Check, Eye, MoreHorizontal, Trash2 } from 'lucide-react';
import { CardHoverGlow, cardSurfaceVariants } from '@/components/ui/card';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { StreamerAvatar } from '@/components/shared/streamer-avatar';
import type { Session } from '@/api/schemas/session';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { formatBytes, formatTimecode } from '@/lib/format';
import { cn } from '@/lib/utils';
import { errorMessage } from '@/lib/api-error';
import { getMediaUrl, getProxiedUrl } from '@/lib/url';
import { formatDate, formatLocalizedDuration } from '@/lib/datetime';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { useMenuDialog } from '@/hooks/use-menu-dialog';

interface SessionCardProps {
  session: Session;
  /** Access token the backend expects on thumbnail requests. */
  token?: string;
  /** Whether the card says whose recording it is. */
  showStreamer?: boolean;
  selectionMode?: boolean;
  isSelected?: boolean;
  onSelectChange?: (id: string, selected: boolean) => void;
}

const START_TIME: Intl.DateTimeFormatOptions = {
  month: 'short',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
};
const START_TIME_WITH_YEAR: Intl.DateTimeFormatOptions = {
  ...START_TIME,
  year: 'numeric',
};

/** Labels laid over the cover: always white on a dark chip, whatever is behind. */
const COVER_CHIP =
  'absolute rounded-md bg-black/70 px-1.5 py-0.5 text-[10px] leading-4 font-medium text-white';

/**
 * What a cover without a thumbnail shows when the streamer has no avatar, or
 * the avatar fails to load: a soft gradient tinted by `--cover-hue`.
 */
const COVER_TINT =
  'bg-[linear-gradient(135deg,oklch(0.95_0.035_var(--cover-hue)),oklch(0.87_0.085_calc(var(--cover-hue)+50)))] dark:bg-[linear-gradient(135deg,oklch(0.4_0.07_var(--cover-hue)),oklch(0.28_0.09_calc(var(--cover-hue)+50)))]';

/** A stable hue for a name, so every session of a streamer has one colour. */
function nameHue(name: string): number {
  let hue = 0;
  for (const char of name) {
    hue = (hue * 31 + (char.codePointAt(0) ?? 0)) % 360;
  }
  return hue;
}

/** The session thumbnail as a 16:9 cover; `children` are the labels over it. */
function SessionThumbnail({
  url,
  onError,
  children,
}: {
  url: string;
  onError: () => void;
  children: ReactNode;
}) {
  // Keyed by the URL it describes, so a new thumbnail starts clean.
  const [uncroppedUrl, setUncroppedUrl] = useState<string>();
  const showWhole = uncroppedUrl === url;

  return (
    <div className="relative aspect-video shrink-0 overflow-hidden border-b border-border/50 bg-muted">
      {showWhole && (
        // The copy is scaled up so the blur's faded edge falls outside the
        // cover.
        <img
          src={url}
          alt=""
          className="absolute inset-0 size-full scale-150 object-cover blur-2xl"
        />
      )}
      <img
        src={url}
        alt=""
        loading="lazy"
        decoding="async"
        onLoad={(event) => {
          // A portrait stream cropped to 16:9 keeps a third of the frame and
          // a square one little more than half, so anything that is not
          // clearly landscape is shown whole over a blurred copy of itself.
          const { naturalWidth, naturalHeight } = event.currentTarget;
          if (naturalWidth < naturalHeight * 1.2) setUncroppedUrl(url);
        }}
        onError={onError}
        className={cn(
          'absolute inset-0 size-full duration-500 ease-out group-hover/card:scale-[1.04] motion-safe:transition-transform',
          showWhole ? 'object-contain' : 'object-cover',
        )}
      />
      {children}
    </div>
  );
}

export const SessionCard = memo(
  ({
    session,
    token,
    showStreamer = true,
    selectionMode,
    isSelected,
    onSelectChange,
  }: SessionCardProps) => {
    const router = useRouter();
    const queryClient = useQueryClient();
    const { i18n } = useLingui();
    const isLive = !session.end_time;
    const [confirmDelete, setConfirmDelete] = useState(false);
    const { menuButtonRef, openDialog, onCloseAutoFocus } = useMenuDialog();

    const toggleSelection = () => {
      if (selectionMode) onSelectChange?.(session.id, !isSelected);
    };

    const handleDelete = async () => {
      try {
        await deleteSession({ data: session.id });
        toast.success(i18n._(msg`Recording deleted successfully`));
        void queryClient.invalidateQueries({
          queryKey: queryKeys.sessions.all,
        });
        void router.invalidate();
      } catch (error) {
        console.error('Failed to delete session:', error);
        toast.error(
          errorMessage(error, i18n._(msg`Failed to delete recording`)),
        );
      }
    };

    const title = session.title || i18n._(msg`Untitled Stream`);
    const startedAt = new Date(session.start_time);
    const durationSecs =
      session.duration_secs && session.duration_secs > 0
        ? session.duration_secs
        : null;

    // Keyed by the URL it describes, so a new thumbnail starts clean.
    const [failedThumbnail, setFailedThumbnail] = useState<string>();
    const thumbnailUrl = getMediaUrl(session.thumbnail_url, token);
    const hasThumbnail =
      thumbnailUrl != null && failedThumbnail !== thumbnailUrl;
    const avatarUrl = getProxiedUrl(session.streamer_avatar);

    const chips = (
      <>
        {isLive && (
          <span
            className={cn(
              COVER_CHIP,
              'top-2 left-2 inline-flex items-center gap-1.5 bg-red-600 font-semibold tracking-wide',
            )}
          >
            <span
              aria-hidden="true"
              className="size-1.5 rounded-full bg-white"
            />
            <Trans>LIVE</Trans>
          </span>
        )}
        {durationSecs != null && (
          <span className={cn(COVER_CHIP, 'right-2 bottom-2 tabular-nums')}>
            <span aria-hidden="true">{formatTimecode(durationSecs)}</span>
            <span className="sr-only">
              {formatLocalizedDuration(durationSecs, i18n.locale)}
            </span>
          </span>
        )}
      </>
    );

    return (
      <>
        <article
          data-slot="card"
          className={cn(
            cardSurfaceVariants({ hover: 'interactive' }),
            'group/card relative flex h-full flex-col overflow-hidden',
            // Outlines rather than rings: the card surface sets `box-shadow`
            // itself, which a ring is drawn with. The title link covers the
            // whole card, so its focus outline is drawn on the card.
            'outline-offset-2 outline-ring has-[[data-card-link]:focus-visible]:outline-2',
            selectionMode && 'select-none focus-visible:outline-2',
            isSelected &&
              'border-primary outline-2 -outline-offset-1 outline-primary focus-visible:outline-offset-2',
          )}
          onClick={toggleSelection}
          role={selectionMode ? 'checkbox' : undefined}
          aria-checked={selectionMode ? Boolean(isSelected) : undefined}
          tabIndex={selectionMode ? 0 : undefined}
          onKeyDown={(event) => {
            if (selectionMode && (event.key === 'Enter' || event.key === ' ')) {
              event.preventDefault();
              toggleSelection();
            }
          }}
        >
          <CardHoverGlow />

          {hasThumbnail ? (
            <SessionThumbnail
              url={thumbnailUrl}
              onError={() => setFailedThumbnail(thumbnailUrl)}
            >
              {chips}
            </SessionThumbnail>
          ) : (
            // Without a thumbnail, which is every session unless a pipeline
            // step produces them, the cover is the avatar, blurred.
            <div
              style={
                {
                  '--cover-hue': nameHue(session.streamer_name),
                } as CSSProperties
              }
              className={cn(
                'relative aspect-video shrink-0 overflow-hidden border-b border-border/50',
                COVER_TINT,
              )}
            >
              {avatarUrl && (
                // Scaled up so the blur's faded edge falls outside the cover.
                // A picture that fails to load paints nothing and leaves the
                // tint.
                <img
                  src={avatarUrl}
                  alt=""
                  loading="lazy"
                  decoding="async"
                  className="absolute inset-0 size-full scale-150 object-cover blur-lg saturate-150 dark:brightness-75"
                />
              )}
              {chips}
            </div>
          )}

          <div className="px-4 pt-3.5 pb-3.5">
            {/* Two lines are reserved even for a short title, so every card
                is the same height. */}
            <h3 className="mb-3 line-clamp-2 min-h-10 text-sm leading-5 font-semibold wrap-break-word text-foreground transition-colors duration-300 group-hover/card:text-primary">
              {selectionMode ? (
                title
              ) : (
                <Link
                  to="/sessions/$sessionId"
                  params={{ sessionId: session.id }}
                  data-card-link=""
                  title={title}
                  className="after:absolute after:inset-0 focus-visible:outline-hidden"
                >
                  {title}
                </Link>
              )}
            </h3>
            <div className="flex items-center gap-2.5">
              {showStreamer && (
                <StreamerAvatar
                  src={session.streamer_avatar}
                  name={session.streamer_name}
                  className="size-8 shrink-0 border border-border/60"
                  fallbackClassName="text-[10px] font-semibold"
                />
              )}
              <div className="min-w-0 flex-1">
                {showStreamer && (
                  <p className="truncate text-xs font-medium text-foreground/90">
                    {session.streamer_name}
                  </p>
                )}
                <p
                  className={cn(
                    'flex text-[11px] text-muted-foreground tabular-nums',
                    // In a narrow card some dates leave no room for the size,
                    // so without the name it always gets the second line.
                    showStreamer
                      ? 'mt-0.5 items-baseline justify-between gap-x-3'
                      : 'flex-col gap-y-0.5',
                  )}
                >
                  <time dateTime={session.start_time} className="truncate">
                    {formatDate(
                      i18n.locale,
                      startedAt,
                      startedAt.getFullYear() === new Date().getFullYear()
                        ? START_TIME
                        : START_TIME_WITH_YEAR,
                    )}
                  </time>
                  <span className="shrink-0">
                    {formatBytes(session.total_size_bytes)}
                  </span>
                </p>
              </div>
            </div>
          </div>

          {selectionMode ? (
            <span
              aria-hidden="true"
              className={cn(
                'absolute top-2 right-2 flex size-6 items-center justify-center rounded-full border-2 transition-colors',
                isSelected
                  ? 'border-primary bg-primary text-primary-foreground'
                  : 'border-white bg-black/40 text-transparent ring-1 ring-black/20',
              )}
            >
              <Check className="size-3.5" />
            </span>
          ) : (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                {/* Above the title link's overlay. Hidden until the card is
                    hovered or focused, and always shown where nothing can
                    hover. */}
                <button
                  ref={menuButtonRef}
                  type="button"
                  aria-label={i18n._(msg`Open menu`)}
                  className="absolute top-2 right-2 z-10 flex size-8 items-center justify-center rounded-full bg-black/60 text-white opacity-0 transition-[opacity,background-color] group-focus-within/card:opacity-100 group-hover/card:opacity-100 hover:bg-black/80 focus-visible:ring-2 focus-visible:ring-white focus-visible:outline-hidden data-[state=open]:opacity-100 [@media(hover:none)]:opacity-100"
                >
                  <MoreHorizontal className="size-4" />
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent
                align="end"
                className="w-44"
                onCloseAutoFocus={onCloseAutoFocus}
              >
                <DropdownMenuItem asChild>
                  <Link
                    to="/sessions/$sessionId"
                    params={{ sessionId: session.id }}
                  >
                    <Eye className="mr-2 h-4 w-4" />
                    <Trans>View Details</Trans>
                  </Link>
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  className="text-destructive focus:text-destructive"
                  onSelect={openDialog(() => setConfirmDelete(true))}
                >
                  <Trash2 className="mr-2 h-4 w-4" />
                  <Trans>Delete</Trans>
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </article>
        {/* Outside the card: React events bubble through the dialog's portal,
            and the card treats a click as a selection toggle. */}
        <ConfirmDialog
          open={confirmDelete}
          onOpenChange={setConfirmDelete}
          title={<Trans>Delete recording</Trans>}
          description={
            <Trans>
              Are you sure you want to delete this recording? This action cannot
              be undone.
            </Trans>
          }
          onConfirm={() => void handleDelete()}
        />
      </>
    );
  },
);
