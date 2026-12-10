import {
  useId,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import {
  Info,
  Loader2,
  Plug,
  RefreshCw,
  Server,
  TriangleAlert,
  Unplug,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { queryKeys } from '@/api/query-keys';
import type {
  CloudDrive2ConnectionStatus,
  CloudDrive2StatusResponse,
} from '@/api/schemas/clouddrive2';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Skeleton } from '@/components/ui/skeleton';
import { errorDetails, errorMessage } from '@/lib/api-error';
import { formatRelativeTime } from '@/lib/datetime';
import { cn } from '@/lib/utils';
import {
  connectCloudDrive2,
  disconnectCloudDrive2,
  getCloudDrive2Status,
} from '@/server/functions/clouddrive2';
import { PROCESSOR_INPUT } from './processor-form-layout';

/** Readable names of the token permissions the backend reports as missing. */
const PERMISSION_LABELS: Record<string, MessageDescriptor> = {
  allow_write: msg`Upload files`,
  allow_list: msg`List files`,
  allow_create_folder: msg`Create folders`,
  allow_get_transfer_tasks: msg`View transfer tasks`,
  allow_modify_transfer_tasks: msg`Manage transfer tasks`,
  allow_push_message: msg`Receive push messages`,
};

const SERVER_URL_PLACEHOLDER = 'http://192.168.1.10:19798';

type Health =
  | 'connected'
  | 'unreachable'
  | 'token_not_accepted'
  | 'not_ready'
  | 'signed_out';

/** The most pressing problem a check of the saved connection found, if any. */
function connectionHealth(status: CloudDrive2ConnectionStatus): Health {
  if (!status.reachable) return 'unreachable';
  if (!status.token_accepted) return 'token_not_accepted';
  if (!status.server_ready) return 'not_ready';
  if (!status.cd2_logged_in) return 'signed_out';
  return 'connected';
}

const HEALTH_LABELS: Record<Exclude<Health, 'connected'>, MessageDescriptor> = {
  unreachable: msg({ message: 'Unreachable', context: 'clouddrive2 status' }),
  token_not_accepted: msg({
    message: 'Token not accepted',
    context: 'clouddrive2 status',
  }),
  not_ready: msg({ message: 'Not ready', context: 'clouddrive2 status' }),
  signed_out: msg({ message: 'Not signed in', context: 'clouddrive2 status' }),
};

type MissingField = 'server_url' | 'api_token';

function describedBy(...ids: Array<string | false>): string {
  return ids.filter(Boolean).join(' ');
}

/**
 * The one saved CloudDrive2 connection that every CloudDrive2 upload step
 * uses: its check against CloudDrive2, and connecting or disconnecting it.
 *
 * It sits inside the preset or step form, so it has no `<form>` of its own:
 * Enter in its inputs connects instead of saving the outer form. The API
 * token is write-only; it is never prefilled and is cleared once saved.
 */
export function CloudDrive2ConnectionCard() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const titleId = useId();
  const urlId = useId();
  const tokenId = useId();
  const urlRef = useRef<HTMLInputElement>(null);
  const tokenRef = useRef<HTMLInputElement>(null);

  const [serverUrl, setServerUrl] = useState('');
  const [apiToken, setApiToken] = useState('');
  const [missing, setMissing] = useState<MissingField | null>(null);

  const statusQuery = useQuery({
    queryKey: queryKeys.cloudDrive2.status(),
    queryFn: () => getCloudDrive2Status(),
    staleTime: 30_000,
    refetchOnWindowFocus: false,
  });

  const showResult = (result: CloudDrive2StatusResponse) =>
    queryClient.setQueryData(queryKeys.cloudDrive2.status(), result);

  const connectMutation = useMutation({
    mutationFn: (request: { server_url: string; api_token: string }) =>
      connectCloudDrive2({ data: request }),
    onSuccess: (result) => {
      setApiToken('');
      showResult(result);
      toast.success(i18n._(msg`Connected to CloudDrive2`));
    },
  });

  const disconnectMutation = useMutation({
    mutationFn: () => disconnectCloudDrive2(),
    onSuccess: (result) => {
      // Reconnecting to the same server then needs only a new token.
      const saved = statusQuery.data?.server_url;
      if (saved) setServerUrl(saved);
      connectMutation.reset();
      showResult(result);
      toast.success(i18n._(msg`Disconnected from CloudDrive2`));
    },
    onError: (error) => {
      toast.error(
        errorMessage(error, i18n._(msg`Could not disconnect from CloudDrive2`)),
      );
    },
  });

  const submit = () => {
    const url = serverUrl.trim();
    const token = apiToken.trim();
    const empty: MissingField | null = !url
      ? 'server_url'
      : !token
        ? 'api_token'
        : null;
    setMissing(empty);
    if (empty) {
      (empty === 'server_url' ? urlRef : tokenRef).current?.focus();
      return;
    }
    connectMutation.mutate({ server_url: url, api_token: token });
  };

  const onInputKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== 'Enter') return;
    // The outer form would otherwise be submitted.
    event.preventDefault();
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.currentTarget === urlRef.current && !apiToken.trim()) {
      tokenRef.current?.focus();
      return;
    }
    submit();
  };

  const clearErrors = () => {
    setMissing(null);
    if (connectMutation.isError) connectMutation.reset();
  };

  const data = statusQuery.data;
  const status = data?.status ?? null;
  const health = status ? connectionHealth(status) : null;
  const configured = Boolean(data?.configured);
  const connectError = connectMutation.error;
  const connectReason = errorDetails(connectError)?.reason;
  const urlErrorId = `${urlId}-error`;
  const tokenErrorId = `${tokenId}-error`;

  return (
    <div
      role="group"
      aria-labelledby={titleId}
      className={cn(
        cardSurfaceVariants(),
        'space-y-3 px-4 py-3',
        statusQuery.isError || (health && health !== 'connected')
          ? 'border-destructive/40 bg-destructive/5'
          : data && !configured && 'border-amber-500/35',
      )}
    >
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
          <div className="flex size-8 shrink-0 items-center justify-center rounded-lg border border-primary/20 bg-primary/10 text-primary">
            <Server className="size-4" />
          </div>
          <span id={titleId} className="text-sm font-semibold text-foreground">
            <Trans>CloudDrive2 Connection</Trans>
          </span>
          {statusQuery.isPending ? (
            <Skeleton className="h-5 w-24 rounded-md" />
          ) : statusQuery.isError ? null : !configured ? (
            <Badge
              variant="secondary"
              className="bg-amber-500/12 text-amber-700 dark:text-amber-400"
            >
              <Trans>Not connected</Trans>
            </Badge>
          ) : health === 'connected' ? (
            <Badge className="bg-emerald-500/15 text-emerald-600 hover:bg-emerald-500/15 dark:text-emerald-400">
              <Trans>Connected</Trans>
            </Badge>
          ) : health ? (
            <Badge variant="destructive">{i18n._(HEALTH_LABELS[health])}</Badge>
          ) : null}
        </div>

        <div className="ml-auto flex shrink-0 flex-wrap items-center gap-2">
          {configured && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-8 text-xs"
              onClick={() => disconnectMutation.mutate()}
              disabled={disconnectMutation.isPending}
            >
              {disconnectMutation.isPending ? (
                <Loader2 className="mr-1.5 size-3.5 animate-spin" />
              ) : (
                <Unplug className="mr-1.5 size-3.5" />
              )}
              <Trans context="clouddrive2">Disconnect</Trans>
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8 text-muted-foreground hover:text-foreground"
            aria-label={i18n._(msg`Refresh status`)}
            onClick={() => void statusQuery.refetch()}
            disabled={statusQuery.isFetching}
          >
            <RefreshCw
              className={cn(
                'size-3.5',
                statusQuery.isFetching && 'animate-spin',
              )}
            />
          </Button>
        </div>
      </div>

      <p className="text-xs text-muted-foreground">
        <Trans>
          Every CloudDrive2 upload step uses this connection. It always connects
          directly, without a proxy.
        </Trans>
      </p>

      {statusQuery.isError && (
        <Notice tone="error">
          <Trans>Could not check the CloudDrive2 connection.</Trans>{' '}
          {errorMessage(statusQuery.error, '')}
        </Notice>
      )}

      {configured && data && (
        <ConnectedDetails serverUrl={data.server_url} status={status} />
      )}

      {/* Connecting replaces whatever is saved, so it stays possible when
          the saved connection could not be checked. */}
      {!statusQuery.isPending && !configured && (
        <div className="space-y-3">
          <div className="grid grid-cols-1 gap-3 @2xl:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor={urlId} className="text-xs">
                <Trans>Server URL</Trans>
              </Label>
              <Input
                ref={urlRef}
                id={urlId}
                type="text"
                inputMode="url"
                autoComplete="off"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                enterKeyHint="next"
                value={serverUrl}
                onChange={(event) => {
                  setServerUrl(event.target.value);
                  clearErrors();
                }}
                onKeyDown={onInputKeyDown}
                placeholder={SERVER_URL_PLACEHOLDER}
                aria-invalid={missing === 'server_url' || undefined}
                aria-describedby={describedBy(
                  `${urlId}-hint`,
                  missing === 'server_url' && urlErrorId,
                )}
                className={cn(PROCESSOR_INPUT, 'font-mono text-xs')}
              />
              <p id={`${urlId}-hint`} className="text-xs text-muted-foreground">
                <Trans>
                  The address CloudDrive2 is reached at, with its port (19798 by
                  default).
                </Trans>
              </p>
              {missing === 'server_url' && (
                <p id={urlErrorId} className="text-xs text-destructive">
                  <Trans>Enter the server URL.</Trans>
                </p>
              )}
            </div>
            <div className="space-y-1.5">
              <Label htmlFor={tokenId} className="text-xs">
                <Trans>API Token</Trans>
              </Label>
              <Input
                ref={tokenRef}
                id={tokenId}
                type="password"
                autoComplete="new-password"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                enterKeyHint="done"
                value={apiToken}
                onChange={(event) => {
                  setApiToken(event.target.value);
                  clearErrors();
                }}
                onKeyDown={onInputKeyDown}
                aria-invalid={missing === 'api_token' || undefined}
                aria-describedby={describedBy(
                  `${tokenId}-hint`,
                  missing === 'api_token' && tokenErrorId,
                )}
                className={cn(PROCESSOR_INPUT, 'font-mono text-xs')}
              />
              <p
                id={`${tokenId}-hint`}
                className="text-xs text-muted-foreground"
              >
                <Trans>
                  Create an API token in CloudDrive2's settings. It is saved on
                  the server and never shown again.
                </Trans>
              </p>
              {missing === 'api_token' && (
                <p id={tokenErrorId} className="text-xs text-destructive">
                  <Trans>Enter the API token.</Trans>
                </p>
              )}
            </div>
          </div>

          <div aria-live="polite">
            {connectError && (
              <Notice tone="error">
                <span className="block">
                  {errorMessage(
                    connectError,
                    i18n._(msg`Could not connect to CloudDrive2.`),
                  )}
                </span>
                {typeof connectReason === 'string' && connectReason && (
                  <span className="mt-1 block break-all font-mono text-muted-foreground">
                    {connectReason}
                  </span>
                )}
              </Notice>
            )}
          </div>

          <Button
            type="button"
            size="sm"
            className="h-8 text-xs"
            onClick={submit}
            disabled={connectMutation.isPending}
          >
            {connectMutation.isPending ? (
              <Loader2 className="mr-1.5 size-3.5 animate-spin" />
            ) : (
              <Plug className="mr-1.5 size-3.5" />
            )}
            <Trans context="clouddrive2">Connect</Trans>
          </Button>
        </div>
      )}
    </div>
  );
}

/** What the check of a saved connection found. */
function ConnectedDetails({
  serverUrl,
  status,
}: {
  serverUrl: string | null | undefined;
  status: CloudDrive2ConnectionStatus | null;
}) {
  const { i18n } = useLingui();
  // CloudDrive2 describes only the API tokens created in its settings; the
  // root directory is reported for every token it describes.
  const tokenDescribed = status?.token_root_dir != null;
  const rootDir = status?.token_root_dir;
  const restricted = rootDir != null && rootDir !== '/';
  const missingPermissions = status?.missing_permissions ?? [];
  const expiresIn = status?.token_expires_in_secs;

  return (
    <div className="space-y-2.5">
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-xs">
        <DetailRow label={<Trans>Server URL</Trans>}>
          <span className="break-all font-mono">{serverUrl}</span>
        </DetailRow>
        {status?.cd2_user && (
          <DetailRow label={<Trans>CloudDrive2 account</Trans>}>
            {status.cd2_user}
          </DetailRow>
        )}
        {status?.token_name && (
          <DetailRow label={<Trans>Token name</Trans>}>
            {status.token_name}
          </DetailRow>
        )}
        {tokenDescribed && (
          <DetailRow label={<Trans>Token expires</Trans>}>
            {expiresIn != null
              ? formatRelativeTime(Date.now() + expiresIn * 1000, i18n.locale)
              : i18n._(msg({ message: 'Never', context: 'token expiry' }))}
          </DetailRow>
        )}
      </dl>

      {status?.error && (
        <Notice tone="error">
          <span className="break-all">{status.error}</span>
        </Notice>
      )}

      {missingPermissions.length > 0 && (
        <Notice tone="warning">
          <span className="block">
            <Trans>
              The token may be missing permissions that uploads need. If uploads
              fail, allow these for the token in CloudDrive2:
            </Trans>
          </span>
          <span className="mt-1.5 flex flex-wrap gap-1.5">
            {missingPermissions.map((name) => (
              <Badge key={name} variant="outline" className="text-[11px]">
                {Object.hasOwn(PERMISSION_LABELS, name)
                  ? i18n._(PERMISSION_LABELS[name])
                  : name}
              </Badge>
            ))}
          </span>
        </Notice>
      )}

      {restricted && (
        <Notice tone="warning">
          <Trans>
            This token is limited to the folder {rootDir}. Uploads through a
            token limited to a folder are untested; use a token without a root
            directory.
          </Trans>
        </Notice>
      )}

      {status?.token_accepted && !status.permissions_known && (
        <Notice tone="info">
          <Trans>CloudDrive2 did not report this token's permissions.</Trans>
        </Notice>
      )}
    </div>
  );
}

function DetailRow({
  label,
  children,
}: {
  label: ReactNode;
  children: ReactNode;
}) {
  return (
    <>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0 text-foreground">{children}</dd>
    </>
  );
}

const NOTICE_TONES = {
  error: { icon: TriangleAlert, className: 'text-destructive' },
  warning: {
    icon: TriangleAlert,
    className: 'text-amber-700 dark:text-amber-400',
  },
  info: { icon: Info, className: 'text-muted-foreground' },
} as const;

function Notice({
  tone,
  children,
}: {
  tone: keyof typeof NOTICE_TONES;
  children: ReactNode;
}) {
  const { icon: Icon, className } = NOTICE_TONES[tone];
  return (
    <div className={cn('flex items-start gap-1.5 text-xs', className)}>
      <Icon className="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
      <div className="min-w-0">{children}</div>
    </div>
  );
}
