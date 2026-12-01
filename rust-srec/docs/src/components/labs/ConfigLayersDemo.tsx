import { useState } from 'react';
import { Layers } from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { SlidingIndicator, useSlidingIndicator } from '../Motion';

const LAYERS = ['global', 'platform', 'template', 'streamer'] as const;

export function ConfigLayersDemo() {
  const { t } = useI18n();
  const cfg = t.labs.configLayers;
  const [scenarioIdx, setScenarioIdx] = useState(0);
  const { containerRef, indicator, ready, animated } =
    useSlidingIndicator<HTMLDivElement>(scenarioIdx);
  const initialScenario = cfg.scenarios[0];
  const [enabled, setEnabled] = useState<Record<'platform' | 'template' | 'streamer', boolean>>({
    ...initialScenario.defaultEnabled,
  });

  const current = cfg.scenarios[scenarioIdx] ?? cfg.scenarios[0];

  const handleSelectScenario = (idx: number) => {
    const next = cfg.scenarios[idx];
    setScenarioIdx(idx);
    if (next) {
      setEnabled({ ...next.defaultEnabled });
    }
  };

  let winner: (typeof LAYERS)[number] = 'global';
  if (enabled.platform) winner = 'platform';
  if (enabled.template) winner = 'template';
  if (enabled.streamer) winner = 'streamer';

  return (
    <div className="not-prose my-6 overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] shadow-xs">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--chrome)]/60 px-4 py-2.5">
        <div>
          <div className="flex items-center gap-1.5 font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--brand)]">
            <Layers className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{cfg.eyebrow}</span>
          </div>
          <p className="text-[12.5px] text-[var(--muted)]">{cfg.subtitle}</p>
        </div>

        <div
          ref={containerRef}
          role="tablist"
          aria-label={cfg.scenariosAria}
          className="relative flex flex-wrap items-center gap-0.5 rounded-xl border border-[var(--border)] bg-[var(--chrome)]/75 p-0.5"
        >
          <SlidingIndicator indicator={indicator} animated={animated} className="rounded-lg" />
          {cfg.scenarios.map((sc, idx) => {
            const active = idx === scenarioIdx;
            return (
              <button
                key={sc.id}
                type="button"
                role="tab"
                aria-selected={active}
                data-tab-active={active ? 'true' : undefined}
                onClick={() => handleSelectScenario(idx)}
                className={`relative z-10 cursor-pointer rounded-lg px-2.5 py-1 font-mono text-[11.5px] font-medium transition-colors ${
                  active
                    ? ready
                      ? 'text-[var(--fg)]'
                      : 'bg-[var(--surface)] text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                    : 'text-[var(--muted)] hover:text-[var(--fg)]'
                }`}
              >
                {sc.label}
              </button>
            );
          })}
        </div>
      </div>

      <div className="space-y-3 p-4">
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
          {LAYERS.map((layer) => {
            const isBase = layer === 'global';
            const isOn = isBase ? true : enabled[layer];
            const isWinner = layer === winner;

            let badgeText = cfg.inheritedBadge;
            let badgeCls = 'border-[var(--border)] bg-[var(--chrome)] text-[var(--subtle)]';
            if (isBase && isWinner) {
              badgeText = cfg.activeBadge;
              badgeCls = 'border-[var(--brand-line)] bg-[var(--brand-soft)] text-[var(--brand)]';
            } else if (isBase) {
              badgeText = cfg.baseBadge;
            } else if (isWinner) {
              badgeText = cfg.activeBadge;
              badgeCls = 'border-[var(--brand-line)] bg-[var(--brand-soft)] text-[var(--brand)]';
            } else if (isOn) {
              badgeText = cfg.overriddenBadge;
            }

            return (
              <div
                key={layer}
                className={`flex flex-col justify-between rounded-xl border p-3 transition-all ${
                  isWinner
                    ? 'border-[var(--brand-line)] bg-[var(--surface)] shadow-[0_6px_18px_-12px_rgba(212,67,21,0.28)] ring-1 ring-[var(--brand-soft)]'
                    : 'border-[var(--border)] bg-[var(--bg)]/65'
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-mono text-[12px] font-semibold text-[var(--fg)]">
                    {cfg.layerNames[layer]}
                  </span>
                  {isBase ? (
                    <span className={`rounded border px-1.5 py-0.5 font-mono text-[10px] ${badgeCls}`}>
                      {badgeText}
                    </span>
                  ) : (
                    <button
                      type="button"
                      role="switch"
                      aria-checked={isOn}
                      onClick={() =>
                        setEnabled((prev) => ({ ...prev, [layer]: !prev[layer] }))
                      }
                      className={`cursor-pointer rounded border px-2 py-0.5 font-mono text-[10.5px] font-medium transition-all active:scale-[0.97] ${
                        isOn
                          ? badgeCls
                          : 'border-[var(--border)] bg-[var(--surface)] text-[var(--subtle)]'
                      }`}
                    >
                      {isOn ? badgeText : 'OFF'}
                    </button>
                  )}
                </div>

                <div
                  className={`mt-2.5 font-mono text-[12px] leading-snug ${
                    isOn ? 'text-[var(--fg)]' : 'text-[var(--subtle)] italic'
                  }`}
                >
                  {isOn ? current.values[layer] : cfg.notSetValue}
                </div>
              </div>
            );
          })}
        </div>

        {/* Effective resolution readout */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--brand-line)] bg-[var(--brand-soft)]/50 px-4 py-3">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--brand)]">
              {cfg.effectiveLabel}:
            </span>
            <span className="font-mono text-[13px] font-semibold text-[var(--fg)]">
              {current.values[winner]}
            </span>
          </div>
          <span className="font-mono text-[11.5px] text-[var(--muted)]">
            {cfg.fromLabel} <strong className="text-[var(--fg)]">{cfg.layerNames[winner]}</strong>
          </span>
        </div>

        <p className="text-[12px] text-[var(--subtle)]">{cfg.note}</p>
      </div>
    </div>
  );
}
