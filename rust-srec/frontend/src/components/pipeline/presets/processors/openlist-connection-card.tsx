import { useId, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { KeyRound, Loader2, Unplug } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { queryKeys } from '@/api/query-keys';
import type { OpenListStatusResponse } from '@/api/schemas/openlist';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { errorMessage } from '@/lib/api-error';
import { cn } from '@/lib/utils';
import {
  connectOpenList,
  disconnectOpenList,
  getOpenListStatus,
} from '@/server/functions/openlist';
import {
  ConnectionNotice,
  ServerConnectionFields,
} from './server-connection-fields';

const SERVER_URL_PLACEHOLDER = 'http://192.168.1.10:5244';

/**
 * The one saved AList/OpenList connection, which every STRM step signs its
 * links to that server with. Most links need no signature, so the fields stay
 * behind a button until the user asks for them.
 */
export function OpenListConnectionCard() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const titleId = useId();
  const [open, setOpen] = useState(false);
  // Reconnecting to the same server then needs only a new token.
  const [lastServerUrl, setLastServerUrl] = useState('');

  const statusQuery = useQuery({
    queryKey: queryKeys.openList.status(),
    queryFn: () => getOpenListStatus(),
    staleTime: 30_000,
    refetchOnWindowFocus: false,
  });

  const showResult = (result: OpenListStatusResponse) =>
    queryClient.setQueryData(queryKeys.openList.status(), result);

  const connectMutation = useMutation({
    mutationFn: (request: { server_url: string; api_token: string }) =>
      connectOpenList({ data: request }),
    onSuccess: (result) => {
      showResult(result);
      toast.success(i18n._(msg`Connected to the AList / OpenList server`));
    },
  });

  const disconnectMutation = useMutation({
    mutationFn: () => disconnectOpenList(),
    onSuccess: (result) => {
      setLastServerUrl(statusQuery.data?.server_url ?? '');
      setOpen(true);
      connectMutation.reset();
      showResult(result);
      toast.success(i18n._(msg`Disconnected from the AList / OpenList server`));
    },
    onError: (error) => {
      toast.error(
        errorMessage(error, i18n._(msg`Could not disconnect from the server`)),
      );
    },
  });

  const data = statusQuery.data;
  const configured = Boolean(data?.configured);
  const linkPrefix = `${data?.server_url ?? ''}/d/`;

  return (
    <div
      role="group"
      aria-labelledby={titleId}
      className={cn(cardSurfaceVariants(), 'space-y-3 p-4')}
    >
      <div className="flex flex-wrap items-center gap-2">
        <KeyRound className="size-4 shrink-0 text-primary" aria-hidden="true" />
        <h3
          id={titleId}
          className="text-sm font-semibold tracking-tight text-foreground"
        >
          <Trans>AList / OpenList Link Signing</Trans>
        </h3>
        {statusQuery.isPending ? (
          <Skeleton className="h-5 w-24 rounded-md" />
        ) : data?.state === 'connected' ? (
          <Badge className="bg-emerald-500/15 text-emerald-600 hover:bg-emerald-500/15 dark:text-emerald-400">
            <Trans>Connected</Trans>
          </Badge>
        ) : data?.state === 'unreachable' ? (
          <Badge variant="destructive">
            <Trans context="openlist status">Unreachable</Trans>
          </Badge>
        ) : data?.state === 'token_rejected' ? (
          <Badge variant="destructive">
            <Trans context="openlist status">Token not accepted</Trans>
          </Badge>
        ) : null}
        {configured && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="ml-auto h-8 text-xs"
            onClick={() => disconnectMutation.mutate()}
            disabled={disconnectMutation.isPending}
          >
            {disconnectMutation.isPending ? (
              <Loader2 className="mr-1.5 size-3.5 animate-spin" />
            ) : (
              <Unplug className="mr-1.5 size-3.5" />
            )}
            <Trans context="server connection">Disconnect</Trans>
          </Button>
        )}
      </div>

      {configured ? (
        <p className="text-xs text-muted-foreground">
          <Trans>
            Links that start with{' '}
            <span className="break-all font-mono text-foreground">
              {linkPrefix}
            </span>{' '}
            are signed when their .strm file is written. Signatures stay valid
            until the server's token is reset.
          </Trans>
        </p>
      ) : (
        <p className="text-xs text-muted-foreground">
          <Trans>
            Only needed for AList and OpenList, which refuse /d/ links without a
            signature by default. Connect the server and its links are signed
            for you.
          </Trans>
        </p>
      )}

      {statusQuery.isError && (
        <ConnectionNotice tone="error">
          <Trans>Could not check the AList / OpenList connection.</Trans>{' '}
          {errorMessage(statusQuery.error, '')}
        </ConnectionNotice>
      )}
      {data?.state === 'unreachable' && (
        <ConnectionNotice tone="warning">
          <Trans>
            The server did not answer. Links are still signed with the saved
            token.
          </Trans>
          {data.error && (
            <span className="mt-1 block break-all font-mono text-muted-foreground">
              {data.error}
            </span>
          )}
        </ConnectionNotice>
      )}
      {data?.state === 'token_rejected' && (
        <ConnectionNotice tone="error">
          <Trans>
            The server's API token has changed, so links signed with the old one
            no longer open. Disconnect, connect with the new token, then create
            the .strm files again.
          </Trans>
        </ConnectionNotice>
      )}

      {/* Connecting replaces whatever is saved, so it stays possible when
          the saved connection could not be checked. */}
      {!statusQuery.isPending &&
        !configured &&
        (open ? (
          <ServerConnectionFields
            autoFocus
            defaultServerUrl={lastServerUrl}
            urlPlaceholder={SERVER_URL_PLACEHOLDER}
            urlHint={
              <Trans>
                Use the same address as in the link template, up to /d/.
              </Trans>
            }
            tokenHint={
              <Trans>
                Copy it from Settings › Other › Token on the server. It gives
                full admin access there, and is saved unencrypted in rust-srec's
                database.
              </Trans>
            }
            error={connectMutation.error}
            errorFallback={i18n._(msg`Could not connect to the server.`)}
            isPending={connectMutation.isPending}
            onConnect={connectMutation.mutate}
            onEdit={() => {
              if (connectMutation.isError) connectMutation.reset();
            }}
          />
        ) : (
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="h-8 text-xs"
            onClick={() => setOpen(true)}
          >
            <Trans>Connect a server</Trans>
          </Button>
        ))}
    </div>
  );
}
