import { Trans } from '@lingui/react/macro';

import type { BootStage } from './bridge-types';

function StageText({ stage }: { stage: BootStage | null }) {
  switch (stage) {
    case 'database':
      return <Trans>Opening the database…</Trans>;
    case 'migrations':
      return <Trans>Updating the database…</Trans>;
    case 'services':
    case 'api_server':
      return <Trans>Starting the recorder…</Trans>;
    default:
      return <Trans>Starting up…</Trans>;
  }
}

/** Shown while the backend starts, when that takes longer than usual. */
export function StartingScreen({ stage }: { stage: BootStage | null }) {
  return (
    <main className="flex min-h-dvh flex-col items-center justify-center gap-6 bg-background px-6 text-foreground">
      <img src="/stream-rec-color.svg" alt="" className="size-16" />
      <div className="text-center">
        <h1 className="text-2xl font-semibold tracking-tight">Rust-Srec</h1>
        <p role="status" className="mt-1 text-sm text-muted-foreground">
          <StageText stage={stage} />
        </p>
      </div>
    </main>
  );
}
