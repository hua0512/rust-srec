import { FastForward, ShieldCheck } from 'lucide-react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { DagStepDefinition } from '@/api/schemas';
import { cn } from '@/lib/utils';

const BADGE_CLASS =
  'inline-flex shrink-0 items-center gap-1 rounded bg-foreground/5 px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground';

/** Marks a step that may fail, and one whose files also go to the next stage. */
export function StepFlowBadges({
  step,
  className,
}: {
  step: DagStepDefinition;
  className?: string;
}) {
  const { i18n } = useLingui();
  return (
    <>
      {step.continue_on_failure && (
        <span
          className={cn(BADGE_CLASS, className)}
          title={i18n._(msg`The next steps still run if this one fails.`)}
        >
          <ShieldCheck className="h-3 w-3" />
          <Trans context="pipeline step">Optional</Trans>
        </span>
      )}
      {step.pass_to_next_stage && (
        <span
          className={cn(BADGE_CLASS, className)}
          title={i18n._(msg`Its files also go to the next stage.`)}
        >
          <FastForward className="h-3 w-3" />
          <Trans>To next stage</Trans>
        </span>
      )}
    </>
  );
}
