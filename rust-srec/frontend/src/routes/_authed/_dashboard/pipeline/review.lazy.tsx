import { createLazyFileRoute } from '@tanstack/react-router';
import { CheckCircle2, Info, ListChecks } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { LintReportEntry } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Callout } from '@/components/shared/callout';
import { CardSkeleton } from '@/components/shared/card-skeleton';
import { DashboardHeader } from '@/components/shared/dashboard-header';
import { PageEmptyState } from '@/components/shared/list-panel';
import { QueryError } from '@/components/shared/query-error';
import { ReviewEntryCard } from '@/components/pipeline/review/review-entry-card';
import { useLintReport } from '@/components/pipeline/review/use-lint-report';

export const Route = createLazyFileRoute('/_authed/_dashboard/pipeline/review')(
  {
    component: ReviewSetupsPage,
  },
);

const KIND_ORDER: LintReportEntry['scope_kind'][] = [
  'global',
  'platform',
  'template',
  'streamer',
  'workflow',
];

function ReviewSetupsPage() {
  const { i18n } = useLingui();
  const { data, isLoading, isError, error, refetch } = useLintReport();
  const entries = [...(data ?? [])].sort(
    (a, b) =>
      KIND_ORDER.indexOf(a.scope_kind) - KIND_ORDER.indexOf(b.scope_kind) ||
      a.scope_name.localeCompare(b.scope_name, i18n.locale),
  );

  return (
    <div className="min-h-screen space-y-6">
      <DashboardHeader
        icon={ListChecks}
        title={<Trans>Review setups</Trans>}
        subtitle={<Trans>Steps that never have anything to work with</Trans>}
        actions={
          data && (
            <Badge
              variant="secondary"
              className="h-9 px-3 text-sm whitespace-nowrap"
            >
              {data.length}
            </Badge>
          )
        }
      />

      <div className="p-4 md:px-8 pb-20 w-full max-w-4xl space-y-4">
        <Callout tone="info" icon={Info}>
          <Trans>
            rust-srec now checks what each step can work with. Nothing has
            changed in how your setups run; fixing an item may start new work.
          </Trans>
        </Callout>

        {isError && !data ? (
          <QueryError
            title={<Trans>Failed to load the review</Trans>}
            error={error}
            onRetry={() => void refetch()}
          />
        ) : isLoading ? (
          <div className="space-y-3">
            <CardSkeleton />
            <CardSkeleton />
          </div>
        ) : entries.length === 0 ? (
          <PageEmptyState
            icon={CheckCircle2}
            title={<Trans>Nothing to review</Trans>}
            help={
              <Trans>
                Every step in your setups has something to work with.
              </Trans>
            }
          />
        ) : (
          <div className="space-y-3">
            {entries.map((entry) => (
              <ReviewEntryCard
                key={`${entry.scope_kind}:${entry.scope_id}:${entry.platform ?? ''}:${entry.stage ?? ''}`}
                entry={entry}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
