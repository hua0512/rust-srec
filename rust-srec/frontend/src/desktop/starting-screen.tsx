import { Trans } from '@lingui/react/macro';

import { cn } from '@/lib/utils';

import night from './art/night.svg';
import type { BootProgress } from './bridge-types';
import { desktopInitialState } from './bridge';
import { ArtCard } from './full-window';

/**
 * Shown while the backend starts, when that takes longer than usual. An update
 * of the database says how far it is.
 */
export function StartingScreen({
  progress,
}: {
  progress: BootProgress | null;
}) {
  return (
    <main
      className="flex min-h-dvh flex-col justify-end bg-[#0a0918] bg-cover bg-[50%_100%] p-10 text-white sm:p-14"
      style={{
        backgroundImage: `linear-gradient(to top, rgb(5 4 12 / 70%), transparent 45%), url(${night})`,
      }}
    >
      {progress ? (
        <UpdateProgress {...progress} />
      ) : (
        <div>
          <img src="/stream-rec-color.svg" alt="" className="size-16" />
          <h1 className="mt-3.5 text-[2.75rem] leading-none font-bold tracking-[-0.04em]">
            Rust-Srec
          </h1>
          <p role="status" className="mt-3 text-white/80">
            <Trans>Starting the recorder</Trans>
          </p>
        </div>
      )}
    </main>
  );
}

function UpdateProgress({ step, steps }: BootProgress) {
  const initial = desktopInitialState();
  const current = initial?.appVersion;
  const previous = initial?.previousVersion;
  return (
    <ArtCard className="w-full max-w-[30rem] p-7">
      <h1 className="text-2xl font-bold tracking-tight">
        <Trans>Updating your library</Trans>
      </h1>
      <p className="mt-2 text-[0.92rem] text-muted-foreground">
        <Trans>
          Only once after an update. Your recordings stay as they are, and
          recording starts right after.
        </Trans>
      </p>
      <div
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={steps}
        aria-valuenow={step - 1}
        aria-labelledby="desktop-update-step"
        className="mt-5 flex gap-1"
      >
        {Array.from({ length: steps }, (_, index) => (
          <span
            key={index}
            className={cn(
              'h-2 min-w-0 flex-1 rounded-[3px]',
              index + 1 < step && 'bg-orange-500',
              index + 1 === step && 'bg-orange-500/45',
              index + 1 > step && 'bg-white/15',
            )}
          />
        ))}
      </div>
      <div className="mt-3 flex justify-between gap-4 text-[0.82rem] text-muted-foreground tabular-nums">
        <span id="desktop-update-step">
          <Trans>
            Step {step} of {steps}
          </Trans>
        </span>
        {current && (
          <span>
            {previous ? (
              <Trans>
                {previous} to {current}
              </Trans>
            ) : (
              current
            )}
          </span>
        )}
      </div>
    </ArtCard>
  );
}
