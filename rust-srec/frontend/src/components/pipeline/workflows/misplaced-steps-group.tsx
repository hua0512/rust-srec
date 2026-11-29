import { motion } from 'motion/react';
import { ArrowRightLeft, Plus } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { Stage } from '@/api/schemas';
import { Button } from '@/components/ui/button';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { STAGE_TITLES } from '@/components/pipeline/stage-fit';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';

export interface MisplacedItem {
  key: string;
  icon: React.ElementType;
  name: string;
  /** First stage the item fits, or null when it fits none this form can show. */
  suggested: Stage | null;
  /** The action needs a video together with its chat, which explains the mismatch best. */
  needsVideoWithChat?: boolean;
  /** The action needs all recorded parts together, which only the session stage provides. */
  needsAllParts?: boolean;
  isWorkflow?: boolean;
  onAddHere: () => void;
  /** Absent when the suggested stage cannot be edited from here. */
  onAddThere?: () => void;
  /** The suggested stage has no steps of its own here; adding this there stops it inheriting. */
  addThereReplacesInherited?: boolean;
}

function addThereButton(onClick: () => void) {
  return (
    <Button type="button" size="sm" className="gap-1.5" onClick={onClick}>
      <ArrowRightLeft className="h-3.5 w-3.5" />
      <Trans>Add there instead</Trans>
    </Button>
  );
}

/**
 * Library items that fit another stage better, dimmed and explained, with a way to add them
 * where they fit or here regardless (mismatches warn but never block).
 */
export function MisplacedStepsGroup({
  items,
  replacing,
}: {
  items: MisplacedItem[];
  replacing: boolean;
}) {
  const { i18n } = useLingui();
  const reducedMotion = usePrefersReducedMotion();
  if (items.length === 0) return null;

  return (
    <section className="mt-8 space-y-3">
      <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
        <Trans>Fits another stage better</Trans>
      </h4>
      <div className="space-y-2">
        {items.map((item) => {
          const Icon = item.icon;
          const stageTitle = item.suggested
            ? i18n._(STAGE_TITLES[item.suggested])
            : null;
          return (
            <motion.div
              key={item.key}
              initial={reducedMotion ? false : { opacity: 0 }}
              animate={{ opacity: 1 }}
              transition={{ duration: 0.2 }}
              className="flex flex-col gap-3 rounded-xl border border-dashed border-border/60 bg-muted/20 p-4 sm:flex-row sm:items-center"
            >
              <div className="flex min-w-0 flex-1 items-start gap-3 opacity-70">
                <div className="rounded-lg border border-border/50 bg-background p-2">
                  <Icon className="h-4 w-4" />
                </div>
                <div className="min-w-0 space-y-0.5">
                  <p className="truncate text-sm font-medium">{item.name}</p>
                  <p className="text-xs text-muted-foreground leading-relaxed">
                    {stageTitle === null ? (
                      <Trans>Does not fit this stage.</Trans>
                    ) : item.needsVideoWithChat ? (
                      <Trans>
                        Needs a video and its chat together, which only “
                        {stageTitle}” provides.
                      </Trans>
                    ) : item.needsAllParts ? (
                      <Trans>
                        Needs all parts of the stream together, which only “
                        {stageTitle}” provides.
                      </Trans>
                    ) : item.isWorkflow ? (
                      <Trans>
                        Some of its steps fit “{stageTitle}” better.
                      </Trans>
                    ) : (
                      <Trans>Fits “{stageTitle}” better.</Trans>
                    )}
                  </p>
                </div>
              </div>
              <div className="flex shrink-0 gap-2">
                {item.onAddThere &&
                  !replacing &&
                  (item.addThereReplacesInherited ? (
                    <Tooltip>
                      <TooltipTrigger asChild>
                        {addThereButton(item.onAddThere)}
                      </TooltipTrigger>
                      <TooltipContent className="max-w-xs">
                        <Trans>
                          “{stageTitle}” has no steps of its own here. Adding
                          this there makes it use its own steps instead of
                          inheriting.
                        </Trans>
                      </TooltipContent>
                    </Tooltip>
                  ) : (
                    addThereButton(item.onAddThere)
                  ))}
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  className="gap-1.5"
                  onClick={item.onAddHere}
                >
                  <Plus className="h-3.5 w-3.5" />
                  {replacing ? (
                    <Trans>Use here anyway</Trans>
                  ) : (
                    <Trans>Add here anyway</Trans>
                  )}
                </Button>
              </div>
            </motion.div>
          );
        })}
      </div>
    </section>
  );
}
