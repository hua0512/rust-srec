import { useState } from 'react';
import { Activity, AlertTriangle, CheckCircle2 } from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { SlidingIndicator, useSlidingIndicator } from '../Motion';

export function StreamRepairDemo() {
  const { t } = useI18n();
  const sr = t.labs.streamRepair;
  const [repaired, setRepaired] = useState(true);
  const { containerRef, indicator, ready, animated } =
    useSlidingIndicator<HTMLDivElement>(repaired ? 'repaired' : 'raw');

  const segments = repaired ? sr.repairedSegments : sr.rawSegments;
  const timelineLabel = repaired ? sr.repairedTimeline : sr.rawTimeline;
  const pillLabel = repaired ? sr.repairedPill : sr.rawPill;

  return (
    <div className="not-prose my-6 overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] shadow-xs">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--chrome)]/60 px-4 py-2.5">
        <div>
          <div className="flex items-center gap-1.5 font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--brand)]">
            <Activity className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{sr.eyebrow}</span>
          </div>
          <p className="text-[12.5px] text-[var(--muted)]">{sr.subtitle}</p>
        </div>

        <div
          ref={containerRef}
          role="tablist"
          aria-label={sr.modeAria}
          className="relative flex items-center gap-0.5 rounded-xl border border-[var(--border)] bg-[var(--chrome)]/75 p-0.5"
        >
          <SlidingIndicator indicator={indicator} animated={animated} className="rounded-lg" />
          <button
            type="button"
            role="tab"
            aria-selected={!repaired}
            data-tab-active={!repaired ? 'true' : undefined}
            onClick={() => setRepaired(false)}
            className={`relative z-10 inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-2.5 py-1 font-mono text-[11.5px] font-medium transition-colors ${
              !repaired
                ? ready
                  ? 'text-[var(--fg)]'
                  : 'bg-[var(--surface)] text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                : 'text-[var(--muted)] hover:text-[var(--fg)]'
            }`}
          >
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--err)]" aria-hidden="true" />
            <span>{sr.rawLabel}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={repaired}
            data-tab-active={repaired ? 'true' : undefined}
            onClick={() => setRepaired(true)}
            className={`relative z-10 inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-2.5 py-1 font-mono text-[11.5px] font-medium transition-colors ${
              repaired
                ? ready
                  ? 'text-[var(--fg)]'
                  : 'bg-[var(--surface)] text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                : 'text-[var(--muted)] hover:text-[var(--fg)]'
            }`}
          >
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--ok)]" aria-hidden="true" />
            <span>{sr.repairedLabel}</span>
          </button>
        </div>
      </div>

      <div className="space-y-4 p-4">
        {/* Simulated Player Scrubbing Bar */}
        <div className="rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3.5">
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
            <span className="font-mono text-[12px] font-medium text-[var(--fg)]">
              {timelineLabel}
            </span>
            <span
              className={`inline-flex items-center gap-1 rounded-md border px-2 py-0.5 font-mono text-[11px] font-medium ${
                repaired
                  ? 'border-[var(--ok)]/35 bg-[var(--ok-soft)] text-[var(--ok)]'
                  : 'border-[var(--err)]/35 bg-[var(--err-soft)] text-[var(--err)]'
              }`}
            >
              {repaired ? (
                <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
              ) : (
                <AlertTriangle className="h-3 w-3" aria-hidden="true" />
              )}
              <span>{pillLabel}</span>
            </span>
          </div>

          <div className="relative h-2.5 w-full rounded-full bg-[var(--chrome)]">
            <div className="h-full w-full overflow-hidden rounded-full">
              <div
                key={repaired ? 'fill-ok' : 'fill-err'}
                className={`h-full w-full origin-left rounded-full ${
                  repaired ? 'rs-seek-smooth bg-[var(--ok)]' : 'rs-seek-jitter bg-[var(--err)]'
                }`}
              />
            </div>
            <div
              key={repaired ? 'head-ok' : 'head-err'}
              aria-hidden="true"
              className={`pointer-events-none absolute inset-0 ${
                repaired ? 'rs-head-smooth' : 'rs-head-jitter'
              }`}
            >
              <span
                className={`absolute top-1/2 -left-[7px] h-3.5 w-3.5 -translate-y-1/2 rounded-full border-2 border-[var(--bg)] shadow-xs ${
                  repaired ? 'bg-[var(--ok)]' : 'bg-[var(--err)]'
                }`}
              />
            </div>
          </div>
        </div>

        {/* Segment blocks */}
        <div key={repaired ? 'seg-ok' : 'seg-err'} className="rs-panel-in grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
          {segments.map((seg) => {
            const cls =
              seg.status === 'ok'
                ? 'border-[var(--ok)]/30 bg-[var(--ok-soft)]/35 text-[var(--ok)]'
                : seg.status === 'warn'
                  ? 'border-[var(--warn)]/35 bg-[var(--warn-soft)]/45 text-[var(--warn)]'
                  : 'border-[var(--err)]/35 bg-[var(--err-soft)]/45 text-[var(--err)]';

            return (
              <div key={seg.id} className={`rounded-xl border p-3 ${cls}`}>
                <div className="font-mono text-[12px] font-semibold">{seg.ts}</div>
                <div className="mt-1 text-[12.5px] font-medium text-[var(--fg)]">
                  {seg.label}
                </div>
              </div>
            );
          })}
        </div>

        {/* Metrics comparison table */}
        <div className="grid grid-cols-1 gap-2 rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3 sm:grid-cols-3">
          {[
            {
              key: sr.metrics.timestampsKey,
              val: repaired ? sr.metrics.timestampsRepaired : sr.metrics.timestampsRaw,
            },
            {
              key: sr.metrics.codecKey,
              val: repaired ? sr.metrics.codecRepaired : sr.metrics.codecRaw,
            },
            {
              key: sr.metrics.playerKey,
              val: repaired ? sr.metrics.playerRepaired : sr.metrics.playerRaw,
            },
          ].map((row) => (
            <div key={row.key} className="rounded-lg bg-[var(--surface)] px-3 py-2">
              <div className="font-mono text-[10.5px] font-semibold uppercase tracking-wider text-[var(--subtle)]">
                {row.key}
              </div>
              <div className="mt-1 text-[12.5px] font-medium text-[var(--fg)]">{row.val}</div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
