import { ArrowRight, CopyPlus, Link2, Sparkles } from 'lucide-react';
import type { I18n } from '@lingui/core';
import { plural, t } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { StepUser } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import { StepUsersList } from './step-in-use-dialog';
import type { IoFlow } from './preset-summary';
import { cn } from '@/lib/utils';

/**
 * Summarises a list of pipeline owners as a short localised phrase, e.g.
 * "2 workflows and 3 streamers" or "Global settings".
 */
export function formatUsageCounts(
  i18n: I18n,
  users: readonly StepUser[],
): string {
  const counts: Record<StepUser['kind'], number> = {
    recipe: 0,
    workflow: 0,
    streamer: 0,
    template: 0,
    platform: 0,
    global: 0,
  };
  for (const user of users) {
    counts[user.kind] += 1;
  }

  const phrases: string[] = [];
  if (counts.recipe > 0) {
    phrases.push(
      t(i18n)`${plural(counts.recipe, {
        one: '# recipe',
        other: '# recipes',
      })}`,
    );
  }
  if (counts.workflow > 0) {
    phrases.push(
      t(i18n)`${plural(counts.workflow, {
        one: '# workflow',
        other: '# workflows',
      })}`,
    );
  }
  if (counts.streamer > 0) {
    phrases.push(
      t(i18n)`${plural(counts.streamer, {
        one: '# streamer',
        other: '# streamers',
      })}`,
    );
  }
  if (counts.template > 0) {
    phrases.push(
      t(i18n)`${plural(counts.template, {
        one: '# template',
        other: '# templates',
      })}`,
    );
  }
  if (counts.platform > 0) {
    phrases.push(
      t(i18n)`${plural(counts.platform, {
        one: '# platform',
        other: '# platforms',
      })}`,
    );
  }
  if (counts.global > 0) {
    phrases.push(t(i18n)`Global settings`);
  }

  return new Intl.ListFormat(i18n.locale, {
    style: 'long',
    type: 'conjunction',
  }).format(phrases);
}

/** Compact `input → output` pill for preset cards and step library items. */
export function IoFlowChip({
  flow,
  className,
}: {
  flow: IoFlow | null;
  className?: string;
}) {
  if (!flow) return null;
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 rounded-md border border-border/50 bg-muted/40 px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground whitespace-nowrap',
        className,
      )}
    >
      <span>{flow.input}</span>
      <ArrowRight className="h-2.5 w-2.5 opacity-60 shrink-0" />
      <span className="text-foreground/80">{flow.output}</span>
    </span>
  );
}

/**
 * Interactive "Used by …" badge for preset and workflow cards. Clicking opens
 * a popover with clickable links to every workflow, template, platform,
 * streamer, or global config referencing the item.
 */
export function StepUsageBadge({
  users,
  className,
}: {
  users: readonly StepUser[] | undefined;
  className?: string;
}) {
  const { i18n } = useLingui();
  if (!users || users.length === 0) return null;

  const summary = formatUsageCounts(i18n, users);

  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          onClick={(event) => event.stopPropagation()}
          className={cn(
            'inline-flex items-center gap-1.5 rounded-full border border-border/60 bg-background/70 px-2 py-0.5 text-[11px] font-medium text-muted-foreground transition-colors hover:border-primary/40 hover:text-foreground',
            className,
          )}
        >
          <Link2 className="h-3 w-3 shrink-0 opacity-70" />
          <span className="truncate">
            <Trans>Used by {summary}</Trans>
          </span>
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-80 p-3 space-y-2"
        onClick={(event) => event.stopPropagation()}
      >
        <p className="text-xs font-medium text-foreground">
          <Trans>Used by {summary}</Trans>
        </p>
        <StepUsersList users={[...users]} />
      </PopoverContent>
    </Popover>
  );
}

function calloutDescription(
  kind: 'preset' | 'workflow',
  isBuiltIn: boolean,
  hasUsers: boolean,
) {
  if (isBuiltIn && hasUsers) {
    return (
      <Trans>
        Saving changes updates every pipeline below. Duplicate this built-in
        preset to customise your own copy without affecting them.
      </Trans>
    );
  }
  if (isBuiltIn) {
    return (
      <Trans>
        This is a built-in preset. Duplicate it to create your own variant while
        keeping the default settings intact.
      </Trans>
    );
  }
  if (kind === 'preset') {
    return (
      <Trans>
        Saving changes here applies to every pipeline referencing this preset.
      </Trans>
    );
  }
  return (
    <Trans>
      Saving changes here applies to every pipeline referencing this workflow.
    </Trans>
  );
}

/**
 * Editor banner explaining how many pipelines an edit affects, plus a
 * "Duplicate to customise" shortcut for built-in presets.
 */
export function StepUsageCallout({
  kind,
  users,
  isBuiltIn = false,
  onDuplicate,
  isDuplicating = false,
}: {
  kind: 'preset' | 'workflow';
  users: readonly StepUser[] | undefined;
  isBuiltIn?: boolean;
  onDuplicate?: () => void;
  isDuplicating?: boolean;
}) {
  const { i18n } = useLingui();
  const hasUsers = !!users && users.length > 0;
  if (!hasUsers && !isBuiltIn) return null;

  const summary = hasUsers ? formatUsageCounts(i18n, users) : '';

  return (
    <div className="rounded-xl border border-border/60 bg-muted/20 p-4 space-y-3">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            {isBuiltIn && (
              <Badge
                variant="secondary"
                className="gap-1 text-[10px] font-medium"
              >
                <Sparkles className="h-3 w-3" />
                <Trans>Built-in</Trans>
              </Badge>
            )}
            {hasUsers && (
              <span className="text-sm font-medium text-foreground">
                {kind === 'preset' ? (
                  <Trans>Affects {summary}</Trans>
                ) : (
                  <Trans>Used by {summary}</Trans>
                )}
              </span>
            )}
          </div>
          <p className="text-xs text-muted-foreground leading-relaxed">
            {calloutDescription(kind, isBuiltIn, hasUsers)}
          </p>
        </div>
        {isBuiltIn && onDuplicate && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={onDuplicate}
            disabled={isDuplicating}
            className="gap-1.5 shrink-0"
          >
            <CopyPlus className="h-3.5 w-3.5" />
            <Trans>Duplicate to customise</Trans>
          </Button>
        )}
      </div>
      {hasUsers && <StepUsersList users={[...users]} />}
    </div>
  );
}
