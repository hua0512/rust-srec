import { Link } from '@tanstack/react-router';
import { AnimatePresence, motion } from 'motion/react';
import { ListChecks } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Button } from '@/components/ui/button';
import { Callout } from '@/components/shared/callout';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { useUndismissedLintEntries } from './use-lint-report';

/**
 * One-time notice on the post-processing pages that some stored setups have steps with nothing to
 * work with. Existing setups keep running unchanged; the notice only points to Review setups.
 */
export function ReviewSetupsNotice() {
  const { i18n } = useLingui();
  const { entries, dismiss } = useUndismissedLintEntries();
  const reducedMotion = usePrefersReducedMotion();
  const count = entries.length;

  return (
    <AnimatePresence initial={false}>
      {count > 0 && (
        <motion.div
          key="review-setups"
          initial={reducedMotion ? false : { opacity: 0, y: -6 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.2 }}
          className="mb-6"
        >
          <Callout
            tone="warning"
            icon={ListChecks}
            role="status"
            title={<Trans>Some setups may be doing nothing</Trans>}
            action={
              <div className="mt-2 flex flex-wrap gap-2">
                <Button asChild size="sm">
                  <Link to="/pipeline/review">
                    <Trans>Review setups</Trans>
                  </Link>
                </Button>
                <Button size="sm" variant="ghost" onClick={dismiss}>
                  <Trans>Dismiss</Trans>
                </Button>
              </div>
            }
          >
            {t(i18n)`${plural(count, {
              one: '# setup has steps that never have anything to work with. Nothing has changed in how it runs.',
              other:
                '# setups have steps that never have anything to work with. Nothing has changed in how they run.',
            })}`}
          </Callout>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
