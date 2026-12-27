import { type ComponentProps, lazy, Suspense, useState } from 'react';
import { Trans } from '@lingui/react/macro';
import { FlaskConical } from 'lucide-react';
import { Button } from '@/components/ui/button';
import type { SimulationDialogProps } from './simulation-dialog';

const SimulationDialog = lazy(() =>
  import('./simulation-dialog').then((m) => ({ default: m.SimulationDialog })),
);

/** Opens the simulation of the given steps, whose code loads the first time. */
export function SimulateButton({
  disabled,
  className,
  size = 'sm',
  ...simulation
}: Omit<SimulationDialogProps, 'open' | 'onOpenChange'> &
  Pick<ComponentProps<typeof Button>, 'disabled' | 'className' | 'size'>) {
  // Null until first opened. It stays mounted afterwards, so that closing it is animated.
  const [open, setOpen] = useState<boolean | null>(null);
  return (
    <>
      <Button
        type="button"
        size={size}
        variant="outline"
        disabled={disabled}
        onClick={() => setOpen(true)}
        className={className}
      >
        <FlaskConical />
        <Trans>Simulate</Trans>
      </Button>
      {open !== null && (
        <Suspense>
          <SimulationDialog
            {...simulation}
            open={open}
            onOpenChange={setOpen}
          />
        </Suspense>
      )}
    </>
  );
}
