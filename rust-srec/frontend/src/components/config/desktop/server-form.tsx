import { useId, useState, type ReactNode } from 'react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Check, Loader2, TriangleAlert, X } from 'lucide-react';

import { StatePill } from '@/components/config/desktop/icon-tile';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import {
  testRemoteBackendConnection,
  type RemoteConnectionCheck,
} from '@/desktop/desktop-settings';
import { errorMessage } from '@/lib/api-error';

const LOOPBACK_IPV4 = /^127(?:\.\d{1,3}){3}$/;

/** True for an `http://` URL whose host is not this computer. */
function isInsecureRemoteUrl(value: string): boolean {
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return false;
  }
  if (url.protocol !== 'http:') return false;
  const host = url.hostname.toLowerCase();
  return !(
    host === 'localhost' ||
    host === '[::1]' ||
    LOOPBACK_IPV4.test(host)
  );
}

/** The address of the server to record on, tried out before it is used. */
export function ServerForm({
  remoteUrl,
  onSave,
  autoFocus,
  children,
}: {
  remoteUrl: string | null;
  /** Saves the address and restarts into it. */
  onSave: (url: string) => Promise<void>;
  autoFocus?: boolean;
  /** More buttons beside the one that saves. */
  children?: ReactNode;
}) {
  const { i18n } = useLingui();
  const id = useId();
  const [address, setAddress] = useState(remoteUrl ?? '');
  const [check, setCheck] = useState<RemoteConnectionCheck | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [pending, setPending] = useState<'test' | 'save' | null>(null);
  const url = address.trim();
  const insecure = isInsecureRemoteUrl(url);

  const run = async (
    name: 'test' | 'save',
    action: () => Promise<void>,
    fallback: string,
  ) => {
    setPending(name);
    setProblem(null);
    try {
      await action();
    } catch (error) {
      setProblem(errorMessage(error, fallback));
    } finally {
      setPending(null);
    }
  };
  const test = () =>
    run(
      'test',
      async () => {
        setCheck(null);
        setCheck(await testRemoteBackendConnection(url));
      },
      i18n._(msg`The server does not answer.`),
    );
  const save = () =>
    run(
      'save',
      () => onSave(check?.healthy ? check.normalizedUrl : url),
      i18n._(msg`The server could not be saved.`),
    );

  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        if (url) void save();
      }}
    >
      <label htmlFor={id} className="mb-1.5 block text-sm font-medium">
        <Trans>Server address</Trans>
      </label>
      <div className="flex gap-2">
        <Input
          id={id}
          type="url"
          required
          autoFocus={autoFocus}
          value={address}
          disabled={pending === 'save'}
          autoComplete="off"
          spellCheck={false}
          placeholder="https://srec.example.com"
          aria-describedby={`${id}-notes`}
          className="h-10"
          onChange={(event) => {
            setAddress(event.target.value);
            setCheck(null);
            setProblem(null);
          }}
        />
        <Button
          type="button"
          variant="outline"
          disabled={!url || pending !== null}
          onClick={() => void test()}
          className="h-10"
        >
          {pending === 'test' && (
            <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
          )}
          <Trans>Test</Trans>
        </Button>
      </div>
      <div id={`${id}-notes`} className="text-[0.8rem] leading-snug">
        {insecure && (
          <p className="mt-2.5 flex gap-2 text-amber-600 dark:text-amber-400">
            <TriangleAlert
              className="mt-px size-4 shrink-0"
              aria-hidden="true"
            />
            <Trans>
              This address uses http, so your password travels unencrypted.
            </Trans>
          </p>
        )}
        <div role="status">
          {check && (
            <p className="mt-2.5 flex flex-wrap items-center gap-2 text-muted-foreground">
              {check.healthy ? (
                <StatePill tone="green" icon={Check}>
                  <Trans>Works</Trans>
                </StatePill>
              ) : (
                <StatePill tone="red" icon={X}>
                  <Trans>Does not work</Trans>
                </StatePill>
              )}
              <span className="min-w-0 break-all">
                {check.healthy
                  ? check.normalizedUrl
                  : (check.detail ?? `HTTP ${check.statusCode}`)}
              </span>
            </p>
          )}
        </div>
        {problem && (
          <p role="alert" className="mt-2.5 text-destructive">
            {problem}
          </p>
        )}
      </div>
      <div className="mt-5 flex flex-wrap items-center gap-2">
        <Button type="submit" disabled={!url || pending !== null}>
          {pending === 'save' && (
            <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
          )}
          <Trans>Save and restart</Trans>
        </Button>
        {children}
      </div>
    </form>
  );
}
