import { memo, type ReactNode } from 'react';
import { Trans } from '@lingui/react/macro';

import { LanguageSwitcher } from '@/components/language-switcher';
import { ModeToggle } from '@/components/sidebar/mode-toggle';
import { cn } from '@/lib/utils';

const AuthBackdrop = memo(function AuthBackdrop() {
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 overflow-hidden select-none"
    >
      <div className="rs-auth-mesh absolute inset-0" />
      <div className="rs-auth-sheen absolute -top-32 left-1/2 h-[380px] w-[860px] -translate-x-1/2 -rotate-6 blur-[84px]" />
      <div className="rs-auth-grain absolute inset-0" />
    </div>
  );
});

export interface AuthShellProps {
  title: ReactNode;
  description?: ReactNode;
  /** Optional status pill shown above the heading inside the card. */
  badge?: ReactNode;
  /** Optional control anchored at the top-left of the utility bar. */
  topLeft?: ReactNode;
  /** Optional companion surface rendered directly below the main auth card. */
  afterCard?: ReactNode;
  children: ReactNode;
}

export function AuthShell({
  title,
  description,
  badge,
  topLeft,
  afterCard,
  children,
}: AuthShellProps) {
  return (
    <div className="relative flex min-h-dvh w-full flex-col overflow-x-clip bg-background text-foreground selection:bg-primary/20">
      <AuthBackdrop />

      <header
        className={cn(
          'relative z-20 flex h-16 w-full shrink-0 items-center px-4 sm:px-6',
          topLeft ? 'justify-between' : 'justify-end',
        )}
      >
        {topLeft}
        <div className="flex items-center gap-2">
          <LanguageSwitcher />
          <ModeToggle showSettingsLink={false} />
        </div>
      </header>

      <main className="relative z-10 flex flex-1 flex-col items-center justify-center px-4 pt-2 pb-10 sm:px-6">
        <div className="rs-auth-card-enter w-full max-w-[420px] space-y-4">
          <div className="relative overflow-hidden rounded-2xl border-solid [border-width:var(--card-border-width,1px)] [border-color:var(--card-border,var(--border))] bg-card/90 [box-shadow:var(--card-shadow,0_18px_50px_-16px_rgba(0,0,0,0.1))] [backdrop-filter:var(--card-backdrop,blur(20px))] dark:bg-card/85">
            <div
              aria-hidden="true"
              className="pointer-events-none absolute inset-x-0 top-0 h-px bg-gradient-to-r from-transparent via-primary/50 to-transparent"
            />

            <div className="p-6 sm:p-8">
              <div className="mb-6 flex flex-col items-center text-center">
                <div className="mb-5 inline-flex items-center gap-2.5">
                  <div className="flex size-9 shrink-0 items-center justify-center rounded-xl bg-primary shadow-md shadow-primary/25 ring-1 ring-inset ring-white/20 dark:ring-white/15">
                    <div
                      aria-hidden="true"
                      className="size-5 bg-primary-foreground [mask-image:url(/stream-rec-white.svg)] [mask-size:contain] [mask-repeat:no-repeat] [mask-position:center]"
                    />
                  </div>
                  <span className="text-lg font-semibold tracking-tight text-foreground">
                    Rust-Srec
                  </span>
                </div>

                {badge && <div className="mb-3">{badge}</div>}

                <h1 className="text-xl font-semibold tracking-tight text-foreground sm:text-[1.375rem]">
                  {title}
                </h1>
                {description && (
                  <p className="mt-1.5 text-sm text-muted-foreground text-balance">
                    {description}
                  </p>
                )}
              </div>

              {children}
            </div>
          </div>

          {afterCard}
        </div>
      </main>

      <footer className="relative z-10 px-4 pb-6 text-center">
        <p className="text-xs text-muted-foreground/80">
          <Trans>
            Automate your stream recordings with ease and reliability.
          </Trans>
        </p>
      </footer>
    </div>
  );
}
