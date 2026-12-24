import {
  useId,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import { Info, Loader2, Plug, TriangleAlert } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { errorDetails, errorMessage } from '@/lib/api-error';
import { cn } from '@/lib/utils';
import { PROCESSOR_INPUT } from './processor-form-layout';

type MissingField = 'server_url' | 'api_token';

function describedBy(...ids: Array<string | false>): string {
  return ids.filter(Boolean).join(' ');
}

/**
 * The server URL and API token of a connection saved on the backend, and the
 * button that connects with them.
 *
 * It sits inside the preset or step form, so it has no `<form>` of its own:
 * Enter in its inputs connects instead of saving the outer form. The API
 * token is write-only: render this only while nothing is saved, so a saved
 * token leaves the page with it.
 */
export function ServerConnectionFields({
  defaultServerUrl = '',
  urlPlaceholder,
  urlHint,
  tokenHint,
  error,
  errorFallback,
  isPending,
  onConnect,
  onEdit,
  autoFocus = false,
}: {
  defaultServerUrl?: string;
  urlPlaceholder: string;
  urlHint: ReactNode;
  tokenHint: ReactNode;
  /** Why the last attempt failed; `onEdit` should clear it. */
  error: Error | null;
  errorFallback: string;
  isPending: boolean;
  onConnect: (request: { server_url: string; api_token: string }) => void;
  onEdit: () => void;
  /**
   * Focus the first empty field on mount, for fields that replace the button
   * that opened them.
   */
  autoFocus?: boolean;
}) {
  const urlId = useId();
  const tokenId = useId();
  const urlRef = useRef<HTMLInputElement>(null);
  const tokenRef = useRef<HTMLInputElement>(null);
  const [serverUrl, setServerUrl] = useState(defaultServerUrl);
  const [apiToken, setApiToken] = useState('');
  const [missing, setMissing] = useState<MissingField | null>(null);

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
    onConnect({ server_url: url, api_token: token });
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
    onEdit();
  };

  const reason = errorDetails(error)?.reason;
  const urlErrorId = `${urlId}-error`;
  const tokenErrorId = `${tokenId}-error`;

  return (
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
            autoFocus={autoFocus && !defaultServerUrl}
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
            placeholder={urlPlaceholder}
            aria-invalid={missing === 'server_url' || undefined}
            aria-describedby={describedBy(
              `${urlId}-hint`,
              missing === 'server_url' && urlErrorId,
            )}
            className={cn(PROCESSOR_INPUT, 'font-mono text-xs')}
          />
          <p id={`${urlId}-hint`} className="text-xs text-muted-foreground">
            {urlHint}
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
            autoFocus={autoFocus && Boolean(defaultServerUrl)}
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
          <p id={`${tokenId}-hint`} className="text-xs text-muted-foreground">
            {tokenHint}
          </p>
          {missing === 'api_token' && (
            <p id={tokenErrorId} className="text-xs text-destructive">
              <Trans>Enter the API token.</Trans>
            </p>
          )}
        </div>
      </div>

      <div aria-live="polite">
        {error && (
          <ConnectionNotice tone="error">
            <span className="block">{errorMessage(error, errorFallback)}</span>
            {typeof reason === 'string' && reason && (
              <span className="mt-1 block break-all font-mono text-muted-foreground">
                {reason}
              </span>
            )}
          </ConnectionNotice>
        )}
      </div>

      <Button
        type="button"
        size="sm"
        className="h-8 text-xs"
        onClick={submit}
        disabled={isPending}
      >
        {isPending ? (
          <Loader2 className="mr-1.5 size-3.5 animate-spin" />
        ) : (
          <Plug className="mr-1.5 size-3.5" />
        )}
        <Trans context="server connection">Connect</Trans>
      </Button>
    </div>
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

/** A short message inside a connection card. */
export function ConnectionNotice({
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
