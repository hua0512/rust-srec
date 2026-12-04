import { memo, useCallback, useState } from 'react';
import { createLazyFileRoute, useRouter } from '@tanstack/react-router';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { KeyRound, Loader2, Lock, Server, User } from 'lucide-react';
import { toast } from 'sonner';
import type { z } from 'zod';

import { LoginRequestSchema } from '@/api/schemas';
import { sessionQueryOptions } from '@/api/session';
import { AuthInput, PasswordInput } from '@/components/auth/auth-input';
import {
  AuthProviderSection,
  type AuthProviderOption,
} from '@/components/auth/auth-provider-section';
import { AuthShell } from '@/components/auth/auth-shell';
import { Button } from '@/components/ui/button';
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';
import { switchDesktopToLocalBackend } from '@/desktop/desktop-backend-switch';
import { getDesktopSettings } from '@/desktop/desktop-settings';
import { isLoginFailedError } from '@/lib/api-error';
import { safeRedirectPath } from '@/lib/url';
import { desktopAutoLoginFn, loginFn } from '@/server/functions';
import { isDesktopBuild } from '@/utils/desktop';
import {
  getDesktopBackendMode,
  getDesktopRemoteUrl,
} from '@/utils/session-storage';
import { isTauriRuntime } from '@/utils/tauri';

export const Route = createLazyFileRoute('/_public/login')({
  component: LoginPage,
});

type LoginFormValues = z.infer<typeof LoginRequestSchema>;

// Populated once backend OAuth/OIDC provider discovery is enabled.
const EMPTY_AUTH_PROVIDERS: readonly AuthProviderOption[] = [];

function LoginPage() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const router = useRouter();
  const search = Route.useSearch();

  const isDesktopRuntime = isDesktopBuild() && isTauriRuntime();
  const desktopBackendMode = isDesktopRuntime
    ? getDesktopBackendMode()
    : 'local';
  const desktopRemoteUrl =
    isDesktopRuntime && desktopBackendMode === 'remote'
      ? getDesktopRemoteUrl()
      : null;
  // Offered whenever the shell signs in without a password, not only after an
  // explicit logout: if an automatic sign-in failed, a user who never set a
  // password has no other way in than retrying it.
  const canCheckLocalAutoLogin =
    isDesktopRuntime && desktopBackendMode === 'local';

  const { data: desktopSettings } = useQuery({
    queryKey: ['desktop', 'settings', 'login-check'],
    queryFn: getDesktopSettings,
    enabled: canCheckLocalAutoLogin,
    retry: false,
  });

  const showContinueWithoutPassword =
    canCheckLocalAutoLogin && desktopSettings?.requireLogin === false;

  const handleLoginSuccess = useCallback(
    async (mustChangePassword: boolean) => {
      // Confirm the session actually persisted before announcing success or
      // navigating: on plain HTTP outside localhost, browsers silently drop a
      // `Secure` session cookie and `/_authed` would bounce right back here.
      // Priming the session cache here also lets the `/_authed` guard reuse
      // the verified session without a second check.
      const verifiedSession = await queryClient.fetchQuery({
        ...sessionQueryOptions,
        staleTime: 0,
      });

      if (!verifiedSession) {
        const isInsecureHttp =
          !isDesktopBuild() &&
          typeof window !== 'undefined' &&
          window.location.protocol === 'http:';
        toast.error(
          isInsecureHttp
            ? i18n._(
                msg`Sign-in succeeded, but the browser did not save the session cookie. Use HTTPS, configure your reverse proxy to send X-Forwarded-Proto: http, or set COOKIE_SECURE=false.`,
              )
            : i18n._(
                msg`Sign-in succeeded, but the browser did not save the session cookie. Check that cookies are enabled for this site and try again.`,
              ),
        );
        return;
      }

      if (mustChangePassword || verifiedSession.mustChangePassword) {
        toast.warning(i18n._(msg`Password change required`));
        await router.navigate({ to: '/change-password', replace: true });
        return;
      }

      toast.success(i18n._(msg`Logged in successfully`));

      // `/_authed` records the page that turned the visitor away, search string
      // included, so navigate by href: `to` would fold a query string into the
      // pathname instead of parsing it.
      const target = safeRedirectPath(search.redirect);
      if (target) {
        await router.navigate({ href: target, replace: true });
        return;
      }
      await router.navigate({ to: '/dashboard', replace: true });
    },
    [i18n, queryClient, router, search.redirect],
  );

  return (
    <AuthShell
      title={<Trans>Welcome back</Trans>}
      description={<Trans>Enter your credentials to access your account</Trans>}
      afterCard={
        isDesktopRuntime && desktopBackendMode === 'remote' ? (
          <RemoteBackendEscapeHatch remoteUrl={desktopRemoteUrl} />
        ) : undefined
      }
    >
      <LoginForm
        onSuccess={handleLoginSuccess}
        showContinueWithoutPassword={showContinueWithoutPassword}
        providers={EMPTY_AUTH_PROVIDERS}
      />
    </AuthShell>
  );
}

const RemoteBackendEscapeHatch = memo(function RemoteBackendEscapeHatch({
  remoteUrl,
}: {
  remoteUrl: string | null;
}) {
  const { i18n } = useLingui();
  const [isSwitching, setIsSwitching] = useState(false);

  const handleSwitchToLocal = useCallback(async () => {
    setIsSwitching(true);
    try {
      await switchDesktopToLocalBackend();
    } catch (error: unknown) {
      const message =
        error instanceof Error
          ? error.message
          : i18n._(msg`Failed to switch to local backend`);
      toast.error(message);
      setIsSwitching(false);
    }
  }, [i18n]);

  return (
    <div className="space-y-3 rounded-xl border border-border/80 bg-card/85 p-4 shadow-xs backdrop-blur-md dark:border-white/[0.08] dark:bg-card/70">
      <div className="flex items-start gap-3">
        <div
          aria-hidden="true"
          className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground"
        >
          <Server className="size-4" />
        </div>
        <div className="min-w-0 flex-1 space-y-0.5">
          <p className="text-xs font-medium text-foreground">
            <Trans>Using remote server</Trans>
          </p>
          {remoteUrl && (
            <p className="font-mono text-xs text-muted-foreground break-all">
              {remoteUrl}
            </p>
          )}
        </div>
      </div>
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="h-9 w-full rounded-lg"
        disabled={isSwitching}
        onClick={() => void handleSwitchToLocal()}
      >
        {isSwitching ? (
          <>
            <Loader2 className="size-4 animate-spin" aria-hidden="true" />
            <Trans>Switching to local backend...</Trans>
          </>
        ) : (
          <Trans>Switch to local backend</Trans>
        )}
      </Button>
    </div>
  );
});

const LoginForm = memo(function LoginForm({
  onSuccess,
  showContinueWithoutPassword,
  providers = EMPTY_AUTH_PROVIDERS,
  loadingProviderId = null,
}: {
  onSuccess: (mustChangePassword: boolean) => Promise<void> | void;
  showContinueWithoutPassword: boolean;
  providers?: readonly AuthProviderOption[];
  loadingProviderId?: string | null;
}) {
  const { i18n } = useLingui();
  const [isAutoLoggingIn, setIsAutoLoggingIn] = useState(false);

  const form = useForm<LoginFormValues>({
    resolver: zodResolver(LoginRequestSchema),
    defaultValues: {
      username: '',
      password: '',
    },
  });

  const isCredentialBusy = form.formState.isSubmitting || isAutoLoggingIn;
  const isBusy = isCredentialBusy || loadingProviderId !== null;

  const onSubmit = async (values: LoginFormValues) => {
    try {
      const response = await loginFn({
        data: {
          username: values.username,
          password: values.password,
          device_info: navigator.userAgent,
        },
      });

      await onSuccess(!!response.mustChangePassword);
    } catch (error: unknown) {
      const errorMessage =
        error instanceof Error && !isLoginFailedError(error)
          ? error.message
          : i18n._(msg`Login failed`);
      toast.error(errorMessage);
    }
  };

  const handleContinueWithoutPassword = useCallback(async () => {
    setIsAutoLoggingIn(true);
    try {
      const session = await desktopAutoLoginFn();
      if (session) {
        await onSuccess(!!session.mustChangePassword);
        return;
      }
      toast.info(
        i18n._(msg`Password sign-in is required to access this server`),
      );
    } catch (error: unknown) {
      const errorMessage =
        error instanceof Error
          ? error.message
          : i18n._(msg`Automatic sign-in failed`);
      toast.error(errorMessage);
    } finally {
      setIsAutoLoggingIn(false);
    }
  }, [i18n, onSuccess]);

  return (
    <div className="space-y-5">
      <Form {...form}>
        <form onSubmit={form.handleSubmit(onSubmit)} className="space-y-4">
          <FormField
            control={form.control}
            name="username"
            render={({ field }) => (
              <FormItem>
                <FormLabel>
                  <Trans>Username</Trans>
                </FormLabel>
                <FormControl>
                  <AuthInput
                    leadingIcon={<User />}
                    placeholder={i18n._(msg`Enter your username`)}
                    disabled={isBusy}
                    autoComplete="username"
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    {...field}
                  />
                </FormControl>
                <FormMessage />
              </FormItem>
            )}
          />

          <FormField
            control={form.control}
            name="password"
            render={({ field }) => (
              <FormItem>
                <FormLabel>
                  <Trans>Password</Trans>
                </FormLabel>
                <FormControl>
                  <PasswordInput
                    leadingIcon={<Lock />}
                    placeholder="••••••••"
                    disabled={isBusy}
                    autoComplete="current-password"
                    {...field}
                  />
                </FormControl>
                <FormMessage />
              </FormItem>
            )}
          />

          <div className="space-y-2.5 pt-1">
            <Button
              type="submit"
              className="h-10 w-full rounded-lg font-medium shadow-sm shadow-primary/20"
              disabled={isBusy}
            >
              {form.formState.isSubmitting ? (
                <>
                  <Loader2 className="size-4 animate-spin" aria-hidden="true" />
                  <Trans>Signing in...</Trans>
                </>
              ) : (
                <Trans>Sign In</Trans>
              )}
            </Button>

            {showContinueWithoutPassword && (
              <Button
                type="button"
                variant="secondary"
                className="h-10 w-full rounded-lg font-medium"
                disabled={isBusy}
                onClick={() => void handleContinueWithoutPassword()}
              >
                {isAutoLoggingIn ? (
                  <>
                    <Loader2
                      className="size-4 animate-spin"
                      aria-hidden="true"
                    />
                    <Trans>Signing in...</Trans>
                  </>
                ) : (
                  <>
                    <KeyRound className="size-4" aria-hidden="true" />
                    <Trans>Continue without password</Trans>
                  </>
                )}
              </Button>
            )}
          </div>
        </form>
      </Form>

      <AuthProviderSection
        providers={providers}
        loadingProviderId={loadingProviderId}
        disabled={isCredentialBusy}
      />
    </div>
  );
});
