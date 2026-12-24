import { Link } from '@tanstack/react-router';
import { ExternalLink, Info, TriangleAlert, Workflow } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { LintReportEntry } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import { OWNER_ICONS } from '@/components/shared/owner-link';
import { STAGE_TITLES } from '@/components/pipeline/stage-fit';
import { issueText } from '@/components/pipeline/workflows/issue-text';
import { formatPlatformName } from '@/lib/platform';

/**
 * Opens the editor of the setup an entry describes; a configuration opens on its post-processing
 * tab at the entry's stage, and a template's per-platform override on its platform overrides.
 */
function OpenButton({ entry }: { entry: LintReportEntry }) {
  const search = entry.stage ? { stage: entry.stage } : {};
  const label = <Trans context="review setups">Open</Trans>;
  const icon = <ExternalLink className="h-3.5 w-3.5" />;
  const props = { size: 'sm', variant: 'outline', asChild: true } as const;
  switch (entry.scope_kind) {
    case 'global':
      return (
        <Button {...props}>
          <Link to="/config/global" search={search}>
            {icon}
            {label}
          </Link>
        </Button>
      );
    case 'platform':
      return (
        <Button {...props}>
          <Link
            to="/config/platforms/$platformId"
            params={{ platformId: entry.scope_id }}
            search={search}
          >
            {icon}
            {label}
          </Link>
        </Button>
      );
    case 'template':
      return (
        <Button {...props}>
          <Link
            to="/config/templates/$templateId"
            params={{ templateId: entry.scope_id }}
            search={
              entry.platform ? { platform: entry.platform, ...search } : search
            }
          >
            {icon}
            {label}
          </Link>
        </Button>
      );
    case 'streamer':
      return (
        <Button {...props}>
          <Link
            to="/streamers/$id"
            params={{ id: entry.scope_id }}
            search={{ tab: 'settings', ...search }}
          >
            {icon}
            {label}
          </Link>
        </Button>
      );
    case 'workflow':
      return (
        <Button {...props}>
          <Link
            to="/pipeline/workflows/$workflowId"
            params={{ workflowId: entry.scope_id }}
          >
            {icon}
            {label}
          </Link>
        </Button>
      );
  }
}

const KIND_LABELS = {
  global: <Trans>Global</Trans>,
  platform: <Trans context="setup kind">Platform</Trans>,
  template: <Trans context="setup kind">Template</Trans>,
  streamer: <Trans context="setup kind">Streamer</Trans>,
  workflow: <Trans context="setup kind">Workflow</Trans>,
} as const;

/** A stored stage or workflow with warnings, with its issues and a link to fix them. */
export function ReviewEntryCard({ entry }: { entry: LintReportEntry }) {
  const { i18n } = useLingui();
  const Icon =
    entry.scope_kind === 'workflow' ? Workflow : OWNER_ICONS[entry.scope_kind];
  const name =
    entry.scope_kind === 'platform'
      ? formatPlatformName(entry.scope_name)
      : entry.scope_name;

  return (
    <article className={cn(cardSurfaceVariants(), 'p-4 space-y-3')}>
      <header className="flex flex-wrap items-center gap-2">
        <Icon className="h-4 w-4 text-muted-foreground" />
        <h3 className="min-w-0 truncate font-semibold">{name}</h3>
        <Badge variant="outline" className="text-[10px]">
          {KIND_LABELS[entry.scope_kind]}
        </Badge>
        {entry.stage && (
          <Badge variant="secondary" className="text-[10px]">
            {i18n._(STAGE_TITLES[entry.stage])}
          </Badge>
        )}
        <div className="ml-auto">
          <OpenButton entry={entry} />
        </div>
      </header>
      <ul className="space-y-1.5">
        {entry.issues.map((issue) => {
          const warning = issue.severity === 'warning';
          const IssueIcon = warning ? TriangleAlert : Info;
          return (
            <li
              key={`${issue.code}:${issue.step_id ?? ''}:${issue.message}`}
              className={
                warning
                  ? 'flex gap-2 text-sm text-amber-700 dark:text-amber-400'
                  : 'flex gap-2 text-sm text-muted-foreground'
              }
            >
              <IssueIcon className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span className="min-w-0">
                {issue.step_id && (
                  <span className="mr-1.5 font-mono text-xs opacity-80">
                    {issue.step_id}
                  </span>
                )}
                {issueText(i18n, issue)}
              </span>
            </li>
          );
        })}
      </ul>
    </article>
  );
}
