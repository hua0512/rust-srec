import { useCallback, useEffect, useRef, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { KeyRound, Loader2, ShieldAlert } from 'lucide-react';
import { toast } from 'sonner';

import { systemHealthQueryOptions } from '@/api/dashboard';
import { queryKeys } from '@/api/query-keys';
import type { LicenseStatus } from '@/api/schemas/license';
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
import {
  clearPendingLicenseDeepLink,
  listenLicenseDeepLinkReceived,
  maskLicenseToken,
  peekPendingLicenseDeepLink,
} from '@/desktop/desktop-license-deep-link';
import { errorMessage, isConflictError } from '@/lib/api-error';
import { getLicenseStatus, updateLicense } from '@/server/functions/license';
import { isDesktopBuild } from '@/utils/desktop';
import {
  getDesktopBackendMode,
  getDesktopRemoteUrl,
} from '@/utils/session-storage';
import { isTauriRuntime } from '@/utils/tauri';

interface PendingLicensePrompt {
  token: string;
  currentLicense: LicenseStatus;
}

/**
 * Listens for `rust-srec://license?token=...` deep links in the desktop app and
 * always prompts the user for explicit confirmation before calling
 * `PUT /api/license`, guarding against local URI CSRF and accidental overwrites.
 */
export function DesktopLicenseDeepLinkListener() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const i18nRef = useRef(i18n);
  i18nRef.current = i18n;
  const requestSeqRef = useRef(0);
  const aliveRef = useRef(true);
  const promptOpenRef = useRef(false);
  const mutatingRef = useRef(false);

  const [pendingPrompt, setPendingPrompt] =
    useState<PendingLicensePrompt | null>(null);

  const inspectPendingDeepLink = useCallback(async () => {
    // Defer inspection while a confirmation prompt is open or a mutation is in
    // flight so overlapping deep links never swap tokens in place, race with
    // stale `getLicenseStatus()` reads, or get wiped on mutation settlement.
    if (promptOpenRef.current || mutatingRef.current) {
      return;
    }

    let token: string | null;
    try {
      token = await peekPendingLicenseDeepLink();
    } catch {
      return;
    }
    if (
      !token ||
      !aliveRef.current ||
      promptOpenRef.current ||
      mutatingRef.current
    ) {
      return;
    }

    const seq = ++requestSeqRef.current;

    try {
      const health = await queryClient.fetchQuery(systemHealthQueryOptions);
      if (
        !aliveRef.current ||
        seq !== requestSeqRef.current ||
        promptOpenRef.current ||
        mutatingRef.current
      ) {
        return;
      }

      if (!health.capabilities.includes('license_management')) {
        await clearPendingLicenseDeepLink(token).catch(() => {});
        toast.info(
          i18nRef.current._(
            msg`This server does not support license management.`,
          ),
        );
        return;
      }

      const currentLicense = await queryClient.fetchQuery({
        queryKey: queryKeys.license,
        queryFn: () => getLicenseStatus(),
        staleTime: 0,
      });
      if (
        !aliveRef.current ||
        seq !== requestSeqRef.current ||
        promptOpenRef.current ||
        mutatingRef.current
      ) {
        return;
      }

      if (currentLicense.source === 'env') {
        await clearPendingLicenseDeepLink(token).catch(() => {});
        toast.error(
          i18nRef.current._(
            msg`This license is managed by a server environment variable and cannot be replaced from a link.`,
          ),
        );
        return;
      }

      promptOpenRef.current = true;
      setPendingPrompt({ token, currentLicense });
    } catch (error) {
      if (!aliveRef.current || seq !== requestSeqRef.current) return;
      // Leave the pending token queued in Rust so transient network errors or
      // a 401 redirect to `/login` re-prompt cleanly once authenticated.
      toast.error(
        errorMessage(
          error,
          i18nRef.current._(msg`Failed to load license status`),
        ),
      );
    }
  }, [queryClient]);

  useEffect(() => {
    if (!isDesktopBuild() || !isTauriRuntime()) return;

    aliveRef.current = true;
    let unlisten: (() => void) | null = null;

    void inspectPendingDeepLink();

    void listenLicenseDeepLinkReceived(() => {
      if (!aliveRef.current) return;
      void inspectPendingDeepLink();
    })
      .then((cleanup) => {
        if (aliveRef.current) {
          unlisten = cleanup;
        } else {
          cleanup();
        }
      })
      .catch(() => {
        // Ignore listener setup errors outside a live Tauri window.
      });

    return () => {
      aliveRef.current = false;
      if (unlisten) unlisten();
    };
  }, [inspectPendingDeepLink]);

  const finishPromptAndRecheck = useCallback(
    (handledToken: string) => {
      promptOpenRef.current = false;
      mutatingRef.current = false;
      setPendingPrompt((prev) => (prev?.token === handledToken ? null : prev));
      void clearPendingLicenseDeepLink(handledToken)
        .catch(() => {})
        .finally(() => {
          if (aliveRef.current) {
            void inspectPendingDeepLink();
          }
        });
    },
    [inspectPendingDeepLink],
  );

  const activateMutation = useMutation({
    mutationFn: ({ token }: { token: string; isReplacing: boolean }) =>
      updateLicense({ data: { token } }),
    onSuccess: (nextStatus, variables) => {
      queryClient.setQueryData(queryKeys.license, nextStatus);
      void queryClient.invalidateQueries({
        queryKey: systemHealthQueryOptions.queryKey,
      });
      toast.success(
        variables.isReplacing
          ? i18nRef.current._(msg`License replaced`)
          : i18nRef.current._(msg`License activated`),
      );
      finishPromptAndRecheck(variables.token);
    },
    onError: (error, variables) => {
      toast.error(
        errorMessage(error, i18nRef.current._(msg`Failed to activate license`)),
      );
      if (isConflictError(error)) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.license });
        void queryClient.invalidateQueries({
          queryKey: systemHealthQueryOptions.queryKey,
        });
      }
      finishPromptAndRecheck(variables.token);
    },
  });

  if (!pendingPrompt) return null;

  const isReplacing = pendingPrompt.currentLicense.status !== 'none';
  const existingLicenseId = pendingPrompt.currentLicense.license_id;
  const maskedToken = maskLicenseToken(pendingPrompt.token);
  const remoteTarget =
    getDesktopBackendMode() === 'remote' ? getDesktopRemoteUrl() : null;

  return (
    <AlertDialog
      open
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !activateMutation.isPending) {
          finishPromptAndRecheck(pendingPrompt.token);
        }
      }}
    >
      <AlertDialogContent key={pendingPrompt.token}>
        <AlertDialogHeader>
          <AlertDialogTitle className="flex items-center gap-2">
            {isReplacing ? (
              <ShieldAlert
                className="h-5 w-5 text-amber-600 dark:text-amber-400 shrink-0"
                aria-hidden="true"
              />
            ) : (
              <KeyRound
                className="h-5 w-5 text-primary shrink-0"
                aria-hidden="true"
              />
            )}
            {isReplacing ? (
              <Trans>Replace existing license?</Trans>
            ) : (
              <Trans>Activate license?</Trans>
            )}
          </AlertDialogTitle>

          <AlertDialogDescription asChild>
            <div className="space-y-3 text-sm text-muted-foreground">
              <p>
                {isReplacing ? (
                  <Trans>
                    An external link requested replacing the license currently
                    installed on this instance. Confirm only if you opened this
                    link yourself.
                  </Trans>
                ) : (
                  <Trans>
                    An external link requested activating a license on this
                    instance. Confirm only if you opened this link yourself.
                  </Trans>
                )}
              </p>

              <dl className="rounded-lg border border-border/60 bg-muted/40 px-3 py-2.5 text-xs space-y-1.5">
                {remoteTarget && (
                  <div className="flex items-center justify-between gap-3">
                    <dt className="text-muted-foreground shrink-0">
                      <Trans context="license-deep-link">Target server</Trans>
                    </dt>
                    <dd className="font-mono text-foreground truncate">
                      {remoteTarget}
                    </dd>
                  </div>
                )}

                {isReplacing && existingLicenseId && (
                  <div className="flex items-center justify-between gap-3">
                    <dt className="text-muted-foreground shrink-0">
                      <Trans context="license-deep-link">Current license</Trans>
                    </dt>
                    <dd className="font-mono text-foreground truncate">
                      {existingLicenseId}
                    </dd>
                  </div>
                )}

                <div className="flex items-center justify-between gap-3">
                  <dt className="text-muted-foreground shrink-0">
                    <Trans context="license-deep-link">Incoming token</Trans>
                  </dt>
                  <dd className="font-mono text-foreground truncate">
                    {maskedToken}
                  </dd>
                </div>
              </dl>
            </div>
          </AlertDialogDescription>
        </AlertDialogHeader>

        <AlertDialogFooter>
          <AlertDialogCancel disabled={activateMutation.isPending}>
            <Trans>Cancel</Trans>
          </AlertDialogCancel>
          <AlertDialogAction
            disabled={activateMutation.isPending}
            onClick={(event) => {
              event.preventDefault();
              if (activateMutation.isPending || mutatingRef.current) return;
              mutatingRef.current = true;
              activateMutation.mutate({
                token: pendingPrompt.token,
                isReplacing,
              });
            }}
          >
            {activateMutation.isPending ? (
              <span className="inline-flex items-center gap-1.5">
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                <Trans>Saving…</Trans>
              </span>
            ) : isReplacing ? (
              <Trans>Replace license</Trans>
            ) : (
              <Trans>Activate license</Trans>
            )}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
