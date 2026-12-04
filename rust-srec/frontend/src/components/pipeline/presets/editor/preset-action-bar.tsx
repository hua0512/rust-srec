import { Link } from '@tanstack/react-router';
import { Loader2, RotateCcw, Save } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { AnimatePresence, motion } from 'motion/react';
import { Button } from '@/components/ui/button';

interface PresetActionBarProps {
  isCreate: boolean;
  isDirty: boolean;
  isUpdating: boolean;
  onDiscard: () => void;
  onSave: () => void;
}

/**
 * Sticky bottom save bar for the preset editor.
 *
 * Always visible when creating a new preset; in edit mode it slides in whenever
 * there are unsaved changes and provides a one-click Discard action.
 */
export function PresetActionBar({
  isCreate,
  isDirty,
  isUpdating,
  onDiscard,
  onSave,
}: PresetActionBarProps) {
  const visible = isCreate || isDirty;

  return (
    <AnimatePresence>
      {visible && (
        <motion.div
          initial={{ opacity: 0, y: 16 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: 16 }}
          transition={{ duration: 0.18 }}
          className="sticky bottom-4 z-40"
        >
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-primary/25 bg-card/95 px-4 py-3 shadow-lg backdrop-blur-md">
            <div className="flex items-center gap-2 text-xs text-muted-foreground">
              <span
                className="size-2 shrink-0 rounded-full bg-primary"
                aria-hidden="true"
              />
              {isCreate ? (
                <Trans>Configure this preset and save when ready.</Trans>
              ) : (
                <Trans>You have unsaved changes.</Trans>
              )}
            </div>

            <div className="ml-auto flex items-center gap-2">
              {isCreate ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-9 text-xs"
                  asChild
                >
                  <Link to="/pipeline/presets">
                    <Trans>Cancel</Trans>
                  </Link>
                </Button>
              ) : (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-9 gap-1.5 text-xs"
                  disabled={isUpdating}
                  onClick={onDiscard}
                >
                  <RotateCcw className="size-3.5" />
                  <Trans context="form action">Discard</Trans>
                </Button>
              )}

              <Button
                type="button"
                size="sm"
                className="h-9 gap-2 px-4 text-xs font-semibold"
                disabled={isUpdating}
                onClick={onSave}
              >
                {isUpdating ? (
                  <Loader2 className="size-3.5 animate-spin" />
                ) : (
                  <Save className="size-3.5" />
                )}
                {isCreate ? (
                  <Trans>Create Preset</Trans>
                ) : (
                  <Trans>Save Changes</Trans>
                )}
              </Button>
            </div>
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
