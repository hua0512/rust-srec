import { useEffect, type ReactNode } from 'react';
import { createLazyFileRoute, Link, useRouter } from '@tanstack/react-router';
import { useQueryClient } from '@tanstack/react-query';
import { useForm, useWatch } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { ArrowLeft, Check, Loader2, Lock, ShieldAlert } from 'lucide-react';
import { toast } from 'sonner';
import type { z } from 'zod';

import {
  ChangePasswordRequestSchema,
  evaluatePasswordStrength,
} from '@/api/schemas';
import { sessionQueryOptions } from '@/api/session';
import { PasswordInput } from '@/components/auth/auth-input';
import { AuthShell } from '@/components/auth/auth-shell';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';
import { cn } from '@/lib/utils';
import { changePassword } from '@/server/functions';

export const Route = createLazyFileRoute('/_authed/change-password')({
  component: ChangePasswordPage,
});

function PasswordRequirement({
  met,
  label,
}: {
  met: boolean;
  label: ReactNode;
}) {
  return (
    <li
      className={cn(
        'flex items-center gap-1.5 text-xs transition-colors',
        met
          ? 'text-emerald-600 dark:text-emerald-400'
          : 'text-muted-foreground',
      )}
    >
      <span
        aria-hidden="true"
        className={cn(
          'flex size-3.5 shrink-0 items-center justify-center rounded-full border transition-colors',
          met
            ? 'border-emerald-500/40 bg-emerald-500/15 text-emerald-600 dark:text-emerald-400'
            : 'border-border bg-muted/40',
        )}
      >
        {met && <Check className="size-2.5 stroke-[2.75]" />}
      </span>
      <span>{label}</span>
    </li>
  );
}

function ChangePasswordPage() {
  const { user } = Route.useRouteContext();
  const mustChangePassword = !!user?.mustChangePassword;
  const { i18n } = useLingui();
  const router = useRouter();
  const queryClient = useQueryClient();

  // Client-side redirect check after hydration
  useEffect(() => {
    if (!user?.token) {
      void router.navigate({
        to: '/login',
        search: { redirect: '/change-password' },
      });
    }
  }, [user, router]);

  const form = useForm<z.infer<typeof ChangePasswordRequestSchema>>({
    resolver: zodResolver(ChangePasswordRequestSchema),
    defaultValues: {
      current_password: '',
      new_password: '',
      confirm_password: '',
    },
  });

  const watchedNewPassword = useWatch({
    control: form.control,
    name: 'new_password',
  });
  const { hasMinLength, hasLetter, hasNumber } =
    evaluatePasswordStrength(watchedNewPassword);

  const onSubmit = async (
    values: z.infer<typeof ChangePasswordRequestSchema>,
  ) => {
    try {
      await changePassword({ data: values });

      // Session is cleared after password change (all tokens revoked)
      toast.success(
        i18n._(
          msg`Password changed successfully. Please login with your new password.`,
        ),
      );

      // The tokens this session was built on no longer exist, so the cached
      // session check has to be replaced with an explicit "signed out". An
      // entry holding `null` also keeps the provider's `initialData` from
      // seeding the old user back in, which removing the entry would allow.
      queryClient.setQueryData(sessionQueryOptions.queryKey, null);
      await router.invalidate();
      void router.navigate({ to: '/login', replace: true });
    } catch (error: unknown) {
      const message =
        error instanceof Error
          ? error.message
          : i18n._(msg`Failed to change password`);
      toast.error(message);
    }
  };

  return (
    <AuthShell
      topLeft={
        !mustChangePassword ? (
          <Button
            variant="ghost"
            size="sm"
            asChild
            className="gap-1.5 rounded-full text-muted-foreground hover:text-foreground"
          >
            <Link to="/dashboard">
              <ArrowLeft className="size-4" aria-hidden="true" />
              <Trans>Back to dashboard</Trans>
            </Link>
          </Button>
        ) : undefined
      }
      badge={
        mustChangePassword ? (
          <Badge
            variant="outline"
            className="gap-1.5 rounded-full border-amber-500/30 bg-amber-500/10 px-2.5 py-0.5 text-amber-700 dark:text-amber-400"
          >
            <ShieldAlert className="size-3.5" aria-hidden="true" />
            <Trans>Action required</Trans>
          </Badge>
        ) : undefined
      }
      title={
        mustChangePassword ? (
          <Trans>Change Password Required</Trans>
        ) : (
          <Trans>Change Password</Trans>
        )
      }
      description={
        mustChangePassword ? (
          <Trans>Update your password before continuing to your account.</Trans>
        ) : (
          <Trans>Please enter your new password details</Trans>
        )
      }
    >
      <Form {...form}>
        <form onSubmit={form.handleSubmit(onSubmit)} className="space-y-4">
          {/* Lets password managers file the new password under this
              account's saved login. */}
          <input
            type="text"
            name="username"
            autoComplete="username"
            value={user?.username ?? ''}
            readOnly
            hidden
          />

          <FormField
            control={form.control}
            name="current_password"
            render={({ field }) => (
              <FormItem>
                <FormLabel>
                  <Trans>Current Password</Trans>
                </FormLabel>
                <FormControl>
                  <PasswordInput
                    leadingIcon={<Lock />}
                    placeholder={i18n._(msg`Current password`)}
                    disabled={form.formState.isSubmitting}
                    autoComplete="current-password"
                    {...field}
                  />
                </FormControl>
                <FormMessage />
              </FormItem>
            )}
          />

          <FormField
            control={form.control}
            name="new_password"
            render={({ field }) => (
              <FormItem>
                <FormLabel>
                  <Trans>New Password</Trans>
                </FormLabel>
                <FormControl>
                  <PasswordInput
                    leadingIcon={<Lock />}
                    placeholder={i18n._(msg`New password (min 8 chars)`)}
                    disabled={form.formState.isSubmitting}
                    autoComplete="new-password"
                    {...field}
                  />
                </FormControl>
                <ul className="flex flex-wrap gap-x-4 gap-y-1 pt-0.5">
                  <PasswordRequirement
                    met={hasMinLength}
                    label={<Trans>8+ characters</Trans>}
                  />
                  <PasswordRequirement
                    met={hasLetter}
                    label={<Trans>One letter</Trans>}
                  />
                  <PasswordRequirement
                    met={hasNumber}
                    label={<Trans>One number</Trans>}
                  />
                </ul>
                <FormMessage />
              </FormItem>
            )}
          />

          <FormField
            control={form.control}
            name="confirm_password"
            render={({ field }) => (
              <FormItem>
                <FormLabel>
                  <Trans>Confirm Password</Trans>
                </FormLabel>
                <FormControl>
                  <PasswordInput
                    leadingIcon={<Lock />}
                    placeholder={i18n._(msg`Confirm new password`)}
                    disabled={form.formState.isSubmitting}
                    autoComplete="new-password"
                    {...field}
                  />
                </FormControl>
                <FormMessage />
              </FormItem>
            )}
          />

          <div className="pt-1">
            <Button
              type="submit"
              className="h-10 w-full rounded-lg font-medium shadow-sm shadow-primary/20"
              disabled={form.formState.isSubmitting}
            >
              {form.formState.isSubmitting ? (
                <>
                  <Loader2 className="size-4 animate-spin" aria-hidden="true" />
                  <Trans>Changing Password...</Trans>
                </>
              ) : (
                <Trans>Change Password</Trans>
              )}
            </Button>
          </div>
        </form>
      </Form>
    </AuthShell>
  );
}
