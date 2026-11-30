import { useCallback, useEffect, useRef, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { queryKeys } from '@/api/query-keys';
import type { AliyunPanLoginStartResponse } from '@/api/schemas/aliyunpan';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Check,
  Clock,
  Copy,
  ExternalLink,
  Loader2,
  RefreshCw,
  TriangleAlert,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import {
  cancelAliyunPanLogin,
  completeAliyunPanLogin,
  startAliyunPanLogin,
} from '@/server/functions/aliyunpan';
import { openDesktopExternalUrl } from '@/desktop/desktop-settings';
import { isDesktopBuild } from '@/utils/desktop';
import { isTauriRuntime } from '@/utils/tauri';

interface AliyunPanLoginDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  binaryPath?: string;
  configDir?: string;
}

type LoginPhase =
  | { kind: 'idle' }
  | { kind: 'starting' }
  | { kind: 'ready'; session: AliyunPanLoginStartResponse }
  | { kind: 'error'; message: string };

function formatCountdown(remainingMs: number): string {
  const totalSecs = Math.max(0, Math.ceil(remainingMs / 1000));
  const mins = Math.floor(totalSecs / 60);
  const secs = totalSecs % 60;
  return `${mins}:${secs.toString().padStart(2, '0')}`;
}

/**
 * Two-step Aliyun Drive OAuth login dialog:
 * 1. Opening starts a server-side `aliyunpan login` session and receives its
 *    authorization URL (5-minute TTL).
 * 2. After authorizing in the browser, clicking "Complete login" tells the
 *    server to exchange the ticket and write `aliyunpan_config.json`.
 * Closing or unmounting cancels any unfinished session so the CLI lock is
 * released immediately.
 */
export function AliyunPanLoginDialog({
  open,
  onOpenChange,
  binaryPath,
  configDir,
}: AliyunPanLoginDialogProps) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const [phase, setPhase] = useState<LoginPhase>({ kind: 'idle' });
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [copied, setCopied] = useState(false);

  const pendingSessionIdRef = useRef<string | null>(null);
  const requestSeqRef = useRef(0);
  const copiedTimerRef = useRef<number | null>(null);
  const i18nRef = useRef(i18n);
  useEffect(() => {
    i18nRef.current = i18n;
  }, [i18n]);

  const clearCopiedTimer = useCallback(() => {
    if (copiedTimerRef.current != null) {
      window.clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = null;
    }
  }, []);

  const cancelPending = useCallback(() => {
    const id = pendingSessionIdRef.current;
    if (!id) return;
    pendingSessionIdRef.current = null;
    void cancelAliyunPanLogin({ data: { session_id: id } }).catch(() => {});
  }, []);

  const beginSession = useCallback(async () => {
    cancelPending();
    clearCopiedTimer();
    const seq = ++requestSeqRef.current;
    setPhase({ kind: 'starting' });
    setCopied(false);

    try {
      const started = await startAliyunPanLogin({
        data: {
          binary_path: binaryPath || undefined,
          config_dir: configDir || undefined,
        },
      });
      if (requestSeqRef.current !== seq) {
        void cancelAliyunPanLogin({
          data: { session_id: started.session_id },
        }).catch(() => {});
        return;
      }
      pendingSessionIdRef.current = started.session_id;
      setNowMs(Date.now());
      setPhase({ kind: 'ready', session: started });
    } catch (error) {
      if (requestSeqRef.current !== seq) return;
      setPhase({
        kind: 'error',
        message:
          error instanceof Error
            ? error.message
            : i18nRef.current._(msg`Failed to start Aliyun Drive login`),
      });
    }
  }, [binaryPath, cancelPending, clearCopiedTimer, configDir]);

  useEffect(() => {
    if (!open) {
      setPhase({ kind: 'idle' });
      setCopied(false);
      return;
    }
    void beginSession();
    return () => {
      requestSeqRef.current += 1;
      clearCopiedTimer();
      cancelPending();
    };
  }, [open, beginSession, cancelPending, clearCopiedTimer]);

  const session = phase.kind === 'ready' ? phase.session : null;

  useEffect(() => {
    if (!open || !session) return;
    const timer = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => window.clearInterval(timer);
  }, [open, session]);

  const completeMutation = useMutation({
    mutationFn: ({ sessionId }: { sessionId: string; seq: number }) =>
      completeAliyunPanLogin({ data: { session_id: sessionId } }),
    onSuccess: (result, variables) => {
      if (result.success) {
        void queryClient.invalidateQueries({
          queryKey: queryKeys.aliyunPan.all,
        });
      }
      if (variables.seq !== requestSeqRef.current) return;
      if (result.success) {
        toast.success(
          result.nickname
            ? i18nRef.current._(
                msg`Logged in to Aliyun Drive as ${result.nickname}`,
              )
            : i18nRef.current._(msg`Logged in to Aliyun Drive`),
        );
        onOpenChange(false);
      } else {
        setPhase({
          kind: 'error',
          message:
            result.message ||
            i18nRef.current._(msg`Aliyun Drive login did not complete`),
        });
      }
    },
    onError: (error, variables) => {
      if (variables.seq !== requestSeqRef.current) return;
      setPhase({
        kind: 'error',
        message:
          error instanceof Error
            ? error.message
            : i18nRef.current._(msg`Aliyun Drive login failed`),
      });
    },
  });

  const handleOpenChange = (nextOpen: boolean) => {
    if (!nextOpen && completeMutation.isPending) return;
    onOpenChange(nextOpen);
  };

  const handleComplete = () => {
    if (!session) return;
    // The completion endpoint consumes the server-side session; clear the
    // pending ref immediately so a forced unmount does not race with cancel.
    pendingSessionIdRef.current = null;
    completeMutation.mutate({
      sessionId: session.session_id,
      seq: requestSeqRef.current,
    });
  };

  const remainingMs = session ? session.expires_at_ms - nowMs : 0;
  const expired = session != null && remainingMs <= 0;

  const handleCopy = async () => {
    if (!session) return;
    try {
      await navigator.clipboard.writeText(session.auth_url);
      setCopied(true);
      toast.success(i18n._(msg`Authorization link copied`));
      clearCopiedTimer();
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        setCopied(false);
      }, 2000);
    } catch {
      toast.error(i18n._(msg`Could not copy authorization link`));
    }
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>
            <Trans>Aliyun Drive Login</Trans>
          </DialogTitle>
          <DialogDescription>
            <Trans>
              Authorize in your browser using the link below, then return here
              and confirm to save the OAuth session in aliyunpan's config
              directory on the server.
            </Trans>
          </DialogDescription>
        </DialogHeader>

        {phase.kind === 'starting' ? (
          <div className="flex items-center gap-3 rounded-lg border border-border/50 bg-muted/20 p-4 text-sm text-muted-foreground">
            <Loader2 className="h-4 w-4 animate-spin shrink-0" />
            <Trans>Generating Aliyun Drive authorization link…</Trans>
          </div>
        ) : phase.kind === 'error' ? (
          <div className="space-y-3 rounded-lg border border-destructive/30 bg-destructive/5 p-4">
            <p className="flex items-start gap-2 text-sm text-destructive">
              <TriangleAlert className="mt-0.5 h-4 w-4 shrink-0" />
              <span className="break-words">{phase.message}</span>
            </p>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void beginSession()}
            >
              <RefreshCw className="mr-2 h-3.5 w-3.5" />
              <Trans>Try again</Trans>
            </Button>
          </div>
        ) : phase.kind === 'ready' ? (
          <div className="space-y-4">
            <ol className="list-decimal space-y-1.5 pl-4 text-xs text-muted-foreground">
              <li>
                <Trans>
                  Open the authorization link and sign in with the Aliyun Drive
                  app or web page.
                </Trans>
              </li>
              <li>
                <Trans>
                  After the browser confirms authorization succeeded, click{' '}
                  <strong className="text-foreground">Complete login</strong>{' '}
                  below.
                </Trans>
              </li>
            </ol>

            <div className="space-y-2">
              <div className="flex items-center justify-between">
                <Label htmlFor="aliyunpan-auth-url">
                  <Trans>Authorization link</Trans>
                </Label>
                <span
                  className={`inline-flex items-center gap-1 text-xs ${
                    expired ? 'text-destructive' : 'text-muted-foreground'
                  }`}
                >
                  <Clock className="h-3.5 w-3.5" />
                  {expired ? (
                    <Trans>Link expired</Trans>
                  ) : (
                    <Trans>Expires in {formatCountdown(remainingMs)}</Trans>
                  )}
                </span>
              </div>
              <div className="flex gap-2">
                <Input
                  id="aliyunpan-auth-url"
                  value={phase.session.auth_url}
                  readOnly
                  className="font-mono text-xs"
                  onFocus={(e) => e.currentTarget.select()}
                />
                <Button
                  type="button"
                  variant="outline"
                  size="icon"
                  aria-label={i18n._(msg`Copy authorization link`)}
                  onClick={() => void handleCopy()}
                >
                  {copied ? (
                    <Check className="h-4 w-4 text-emerald-500" />
                  ) : (
                    <Copy className="h-4 w-4" />
                  )}
                </Button>
              </div>
            </div>

            <div className="flex flex-wrap gap-2">
              <Button type="button" variant="secondary" size="sm" asChild>
                <a
                  href={phase.session.auth_url}
                  target="_blank"
                  rel="noopener noreferrer"
                  onClick={(e) => {
                    if (isDesktopBuild() && isTauriRuntime()) {
                      e.preventDefault();
                      void openDesktopExternalUrl(phase.session.auth_url).catch(
                        () => {
                          window.open(
                            phase.session.auth_url,
                            '_blank',
                            'noopener,noreferrer',
                          );
                        },
                      );
                    }
                  }}
                >
                  <ExternalLink className="mr-2 h-4 w-4" />
                  <Trans>Open authorization page</Trans>
                </a>
              </Button>
              {expired && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => void beginSession()}
                >
                  <RefreshCw className="mr-2 h-3.5 w-3.5" />
                  <Trans>Generate new link</Trans>
                </Button>
              )}
            </div>
          </div>
        ) : null}

        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            onClick={() => handleOpenChange(false)}
            disabled={completeMutation.isPending}
          >
            <Trans>Cancel</Trans>
          </Button>
          <Button
            type="button"
            onClick={handleComplete}
            disabled={
              !session ||
              expired ||
              phase.kind === 'starting' ||
              completeMutation.isPending
            }
          >
            {completeMutation.isPending && (
              <Loader2 className="mr-2 h-4 w-4 animate-spin" />
            )}
            <Trans>Complete login</Trans>
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
