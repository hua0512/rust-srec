import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { STAGES, type FileKind, type Stage } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { formatKinds, STAGE_LABELS } from './stage-fit';

/**
 * The stages an action or workflow fits, as compact chips for card footers. Renders nothing when
 * the fit is unknown, so cards look as before against a backend without contracts.
 */
export function StageChips({
  stages,
  skipsAtSegment = [],
}: {
  stages: readonly Stage[] | undefined;
  skipsAtSegment?: readonly FileKind[];
}) {
  const { i18n } = useLingui();
  if (!stages || stages.length === 0) return null;

  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1">
      {STAGES.filter((stage) => stages.includes(stage)).map((stage) => (
        <Badge
          key={stage}
          variant="outline"
          className="h-4 px-1.5 text-[9px] font-medium text-muted-foreground"
        >
          {i18n._(STAGE_LABELS[stage])}
        </Badge>
      ))}
      {stages.includes('segment') && skipsAtSegment.length > 0 && (
        <span className="text-[9px] text-muted-foreground/70">
          <Trans>Skips {formatKinds(i18n, skipsAtSegment)} files</Trans>
        </span>
      )}
    </div>
  );
}
