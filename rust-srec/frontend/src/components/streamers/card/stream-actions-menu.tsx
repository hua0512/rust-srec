import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Button } from '@/components/ui/button';
import {
  ArrowRight,
  ExternalLink,
  MoreHorizontal,
  Pause,
  Pencil,
  Play,
  Power,
  Trash2,
} from 'lucide-react';
import { Link } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { useState } from 'react';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { useMenuDialog } from '@/hooks/use-menu-dialog';
import { z } from 'zod';
import { StreamerSchema } from '@/api/schemas';
import { useLosslessCutItem } from './lossless-cut-action';

interface StreamActionsMenuProps {
  downloadId?: string;
  streamer: z.infer<typeof StreamerSchema>;
  /** Called once the person has confirmed the delete. */
  onDelete: (id: string) => void;
  onToggle: (id: string, enabled: boolean) => void;
}

export const StreamActionsMenu = ({
  downloadId,
  streamer,
  onDelete,
  onToggle,
}: StreamActionsMenuProps) => {
  const cutAction = useLosslessCutItem(downloadId);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const canWatch = downloadId !== undefined || streamer.state === 'LIVE';
  const { menuButtonRef, openDialog, onCloseAutoFocus } = useMenuDialog();
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            ref={menuButtonRef}
            variant="ghost"
            size="icon"
            className="h-7 w-7 -mr-1.5 text-muted-foreground/45 group-hover/card:text-muted-foreground hover:text-foreground focus-visible:text-foreground transition-colors"
          >
            <MoreHorizontal className="h-4 w-4" />
            <span className="sr-only">
              <Trans>Open menu</Trans>
            </span>
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align="end"
          className="w-56"
          onCloseAutoFocus={onCloseAutoFocus}
        >
          <DropdownMenuItem asChild className="font-medium">
            <Link to="/streamers/$id" params={{ id: streamer.id }}>
              <ArrowRight />
              <Trans>Open</Trans>
            </Link>
          </DropdownMenuItem>
          {canWatch && (
            <DropdownMenuItem asChild>
              <Link to="/player" search={{ url: streamer.url }}>
                <Play />
                <Trans>Watch</Trans>
              </Link>
            </DropdownMenuItem>
          )}
          <DropdownMenuItem asChild>
            <a href={streamer.url} target="_blank" rel="noopener noreferrer">
              <ExternalLink />
              <Trans>Open channel</Trans>
            </a>
          </DropdownMenuItem>
          {cutAction && (
            <>
              <DropdownMenuSeparator />
              {cutAction}
            </>
          )}
          <DropdownMenuSeparator />
          <DropdownMenuItem asChild>
            <Link
              to="/streamers/$id"
              params={{ id: streamer.id }}
              search={{ tab: 'settings' }}
            >
              <Pencil />
              <Trans>Edit</Trans>
            </Link>
          </DropdownMenuItem>
          <DropdownMenuItem
            onClick={() => onToggle(streamer.id, !streamer.enabled)}
          >
            {streamer.enabled ? (
              <>
                <Pause />
                <Trans>Disable</Trans>
              </>
            ) : (
              <>
                <Power />
                <Trans>Enable</Trans>
              </>
            )}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            variant="destructive"
            onSelect={openDialog(() => setConfirmDelete(true))}
          >
            <Trash2 />
            <Trans>Delete</Trans>
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <ConfirmDialog
        open={confirmDelete}
        onOpenChange={setConfirmDelete}
        title={<Trans>Delete streamer</Trans>}
        description={
          <Trans>Are you sure you want to delete this streamer?</Trans>
        }
        onConfirm={() => onDelete(streamer.id)}
      />
    </>
  );
};
