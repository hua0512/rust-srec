import { memo, type ReactNode } from 'react';
import { KeyRound, Loader2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';

import { Button } from '@/components/ui/button';
import { Separator } from '@/components/ui/separator';
import { cn } from '@/lib/utils';

export interface AuthProviderOption {
  /** Stable provider identifier, e.g. 'github', 'google', 'oidc:authentik'. */
  id: string;
  /** User-facing provider label displayed on the button. */
  label: string;
  /** Optional provider icon; falls back to a generic sign-in icon when omitted. */
  icon?: ReactNode;
  /** Handler invoked when the user chooses this provider. */
  onSelect: () => void | Promise<void>;
}

export interface AuthProviderSectionProps {
  providers: readonly AuthProviderOption[];
  /** Provider ID currently authenticating/redirecting. */
  loadingProviderId?: string | null;
  /** Disables all provider actions (e.g. while credential sign-in is in flight). */
  disabled?: boolean;
  /** Show the horizontal divider above provider buttons (default true). */
  showDivider?: boolean;
  /** Optional custom divider caption; defaults to "Or continue with". */
  dividerLabel?: ReactNode;
  className?: string;
}

const COMPACT_LABEL_MAX_CHARS = 16;

/**
 * Use a 2-column grid only when multiple providers all have short names
 * (such as "GitHub", "Google", "Discord"). Custom self-hosted OIDC labels
 * stack full-width so long provider titles are never truncated awkwardly.
 */
function shouldUseTwoColumnProviderLayout(
  providers: readonly AuthProviderOption[],
): boolean {
  return (
    providers.length >= 2 &&
    providers.every((p) => p.label.trim().length <= COMPACT_LABEL_MAX_CHARS)
  );
}

/**
 * Extensible OAuth / OIDC / external identity provider section for the sign-in
 * card. Renders nothing when no external providers are configured.
 */
export const AuthProviderSection = memo(function AuthProviderSection({
  providers,
  loadingProviderId = null,
  disabled = false,
  showDivider = true,
  dividerLabel,
  className,
}: AuthProviderSectionProps) {
  if (providers.length === 0) {
    return null;
  }

  const twoColumn = shouldUseTwoColumnProviderLayout(providers);
  const hasOddCount = providers.length % 2 === 1;
  const anyBusy = disabled || loadingProviderId !== null;

  return (
    <div className={cn('space-y-4', className)}>
      {showDivider && (
        <div className="relative flex items-center gap-3">
          <Separator className="flex-1" />
          <span className="shrink-0 text-xs font-medium text-muted-foreground">
            {dividerLabel ?? <Trans>Or continue with</Trans>}
          </span>
          <Separator className="flex-1" />
        </div>
      )}

      <div
        className={cn(
          'grid gap-2.5',
          twoColumn ? 'grid-cols-1 sm:grid-cols-2' : 'grid-cols-1',
        )}
      >
        {providers.map((provider, index) => {
          const isLoading = loadingProviderId === provider.id;
          const isLastOddItem =
            twoColumn && hasOddCount && index === providers.length - 1;

          return (
            <Button
              key={provider.id}
              type="button"
              variant="outline"
              disabled={anyBusy}
              onClick={() => void provider.onSelect()}
              className={cn(
                'h-10 w-full justify-center gap-2.5 rounded-lg border-border/80 bg-background/70 font-medium shadow-2xs transition-colors',
                'hover:border-border hover:bg-accent/70 dark:bg-background/40 dark:hover:bg-accent/50',
                isLastOddItem && 'sm:col-span-2',
              )}
            >
              {isLoading ? (
                <Loader2
                  className="size-4 shrink-0 animate-spin"
                  aria-hidden="true"
                />
              ) : (
                <span
                  aria-hidden="true"
                  className="inline-flex shrink-0 items-center justify-center [&_svg]:size-4"
                >
                  {provider.icon ?? (
                    <KeyRound className="size-4 text-muted-foreground" />
                  )}
                </span>
              )}
              <span className="truncate">{provider.label}</span>
            </Button>
          );
        })}
      </div>
    </div>
  );
});
