import { useEffect, useRef, useState } from 'react';
import {
  Bell,
  CheckCircle2,
  GitBranch,
  Pause,
  Play,
  Radio,
  ShieldCheck,
} from 'lucide-react';
import { useI18n } from '../../i18n/context';

export function AnimatedFlowDemo() {
  const { t } = useI18n();
  const flow = t.labs.flow;
  const rootRef = useRef<HTMLDivElement>(null);
  const [activeIdx, setActiveIdx] = useState(0);
  const [playing, setPlaying] = useState(true);
  const [inView, setInView] = useState(true);
  const [hovered, setHovered] = useState(false);

  useEffect(() => {
    const el = rootRef.current;
    if (!el || typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries[0]) setInView(entries[0].isIntersecting);
      },
      { threshold: 0.2 },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const isRunning = playing && inView && !hovered;

  useEffect(() => {
    if (!isRunning) return;
    if (
      typeof window !== 'undefined' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    ) {
      return;
    }
    const timer = window.setInterval(() => {
      setActiveIdx((prev) => (prev + 1) % flow.stages.length);
    }, 4000);
    return () => window.clearInterval(timer);
  }, [isRunning, flow.stages.length]);

  const current = flow.stages[activeIdx] ?? flow.stages[0];

  return (
        <div
      ref={rootRef}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      className="not-prose my-6 overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] shadow-[0_6px_24px_-12px_rgba(24,24,27,0.1)]"
    >
      {/* Studio Rack Header */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--chrome)]/50 px-4 py-3 sm:px-5">
        <div>
          <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--brand)]">
            {flow.eyebrow}
          </span>
          <p className="text-[12.5px] text-[var(--muted)]">{flow.caption}</p>
        </div>

        <button
          type="button"
          onClick={() => setPlaying((p) => !p)}
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-1 font-mono text-[11.5px] font-medium text-[var(--fg)] transition-all hover:border-[var(--border-strong)] active:scale-[0.98]"
        >
          {playing ? (
            <>
              <Pause className="h-3 w-3 text-[var(--brand)]" aria-hidden="true" />
              <span>{flow.pause}</span>
            </>
          ) : (
            <>
              <Play className="h-3 w-3 text-[var(--brand)]" aria-hidden="true" />
              <span>{flow.play}</span>
            </>
          )}
        </button>
      </div>

      {/* Horizontal 4-Stage Signal Rack */}
      <div className="border-b border-[var(--border)] bg-[var(--bg)] p-4 sm:px-5">
        <div
          role="tablist"
          aria-label={flow.tabsAria}
          className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4"
        >
          {flow.stages.map((stage, idx) => {
            const isActive = idx === activeIdx;
            const isPassed = idx < activeIdx;
            return (
              <button
                key={stage.id}
                type="button"
                role="tab"
                aria-selected={isActive}
                onClick={() => {
                  setActiveIdx(idx);
                  setPlaying(false);
                }}
                className={`relative cursor-pointer overflow-hidden rounded-xl border p-3.5 text-left transition-all ${
                  isActive
                    ? 'border-[var(--brand-line)] bg-[var(--surface)] shadow-xs'
                    : 'border-[var(--border)] bg-[var(--surface)]/55 hover:border-[var(--border-strong)] hover:bg-[var(--surface)]'
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span
                    className={`inline-flex h-6 items-center rounded-md px-2 font-mono text-[11px] font-semibold ${
                      isActive
                        ? 'bg-[var(--brand-soft)] text-[var(--brand)]'
                        : isPassed
                          ? 'bg-[var(--ok-soft)] text-[var(--ok)]'
                          : 'bg-[var(--chrome)] text-[var(--subtle)]'
                    }`}
                  >
                    {stage.step}
                  </span>
                  <span className="font-mono text-[11px] text-[var(--subtle)]">
                    {stage.short}
                  </span>
                </div>
                <div className="mt-2.5 text-[14px] font-semibold text-[var(--fg)]">
                  {stage.title}
                </div>
                {isActive && isRunning ? (
                  <div
                    key={`progress-${activeIdx}`}
                    aria-hidden="true"
                    className="rs-flow-progress absolute inset-x-0 bottom-0 h-0.5 bg-[var(--brand)]"
                  />
                ) : null}
              </button>
            );
          })}
        </div>
      </div>

      {/* Inspection Console */}
      <div className="bg-[var(--surface)] p-5 sm:p-6">
        <div key={current.id} className="rs-panel-in grid gap-5 lg:grid-cols-12 lg:items-center">
          <div className="lg:col-span-7">
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="font-mono text-[11.5px] font-semibold text-[var(--brand)]">
              STAGE {current.step}
            </span>
            <span className="inline-flex items-center gap-1.5 rounded-md border border-[var(--ok)]/30 bg-[var(--ok-soft)] px-2 py-0.5 font-mono text-[11px] font-medium text-[var(--ok)]">
              <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
              <span>{current.status}</span>
            </span>
          </div>

          <h3 className="mt-2 text-[20px] font-semibold tracking-tight text-[var(--fg)]">
            {current.title}
          </h3>
          <p className="mt-1.5 text-[14px] leading-relaxed text-[var(--muted)]">
            {current.desc}
          </p>

          <div className="mt-4 flex flex-wrap gap-2">
            {current.highlights.map((chip) => (
              <span
                key={chip}
                className="rounded-md border border-[var(--border)] bg-[var(--bg)] px-2.5 py-1 font-mono text-[11.5px] text-[var(--fg)]"
              >
                {chip}
              </span>
            ))}
          </div>
        </div>

        {/* Adaptive Stage Telemetry Inset */}
        <div className="rounded-xl border border-[var(--border)] bg-[var(--bg)] p-4 lg:col-span-5">
          {current.id === 'detect' ? (
            <div className="space-y-2.5 font-mono text-[12px]">
              <div className="flex items-center justify-between text-[var(--fg)]">
                <span className="inline-flex items-center gap-2">
                  <Radio className="h-4 w-4 text-[var(--brand)]" aria-hidden="true" />
                  <span>bilibili / twitch / douyin</span>
                </span>
                <span className="text-[var(--ok)]">200 OK</span>
              </div>
              <div className="relative h-1.5 overflow-hidden rounded-full bg-[var(--chrome)]">
                <div className="rs-signal-beam h-full w-1/3 rounded-full bg-[var(--brand)]" />
              </div>
              <div className="text-[11px] text-[var(--subtle)]">
                1080p60 · Batch probe active
              </div>
            </div>
          ) : null}

          {current.id === 'record' ? (
            <div className="space-y-2.5 font-mono text-[12px]">
              <div className="flex items-center justify-between text-[var(--ok)]">
                <span className="inline-flex items-center gap-1.5">
                  <ShieldCheck className="h-4 w-4" aria-hidden="true" />
                  <span>{flow.danmuChipB}</span>
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="rs-rec-dot h-1.5 w-1.5 rounded-full bg-[var(--ok)]" aria-hidden="true" />
                  <span>0 dropped</span>
                </span>
              </div>
              <div className="relative h-1.5 overflow-hidden rounded-full bg-[var(--ok-soft)]">
                <div className="rs-signal-beam h-full w-2/5 rounded-full bg-[var(--ok)]" />
              </div>
              <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-[var(--muted)]">
                {flow.danmuChipA}
              </div>
            </div>
          ) : null}

          {current.id === 'postprocess' ? (
            <div className="space-y-2.5 font-mono text-[12px]">
              <div className="flex items-center justify-between text-[var(--fg)]">
                <span className="inline-flex items-center gap-2">
                  <GitBranch className="h-4 w-4 text-[var(--brand)]" aria-hidden="true" />
                  <span>{flow.dagLabel}</span>
                </span>
                <span className="text-[var(--ok)]">{flow.dagOk}</span>
              </div>
              <div className="grid grid-cols-3 gap-1.5 text-center text-[11px]">
                <span
                  className="rs-chip-pop rounded-md border border-[var(--ok)]/30 bg-[var(--ok-soft)] py-1 text-[var(--ok)]"
                  style={{ animationDelay: '0ms' }}
                >
                  Remux
                </span>
                <span
                  className="rs-chip-pop rounded-md border border-[var(--ok)]/30 bg-[var(--ok-soft)] py-1 text-[var(--ok)]"
                  style={{ animationDelay: '110ms' }}
                >
                  Upload
                </span>
                <span
                  className="rs-chip-pop rounded-md border border-[var(--ok)]/30 bg-[var(--ok-soft)] py-1 text-[var(--ok)]"
                  style={{ animationDelay: '220ms' }}
                >
                  Clean
                </span>
              </div>
            </div>
          ) : null}

          {current.id === 'notify' ? (
            <div className="flex items-start justify-between gap-3">
              <div className="flex items-start gap-2.5">
                <span className="relative mt-0.5 inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-[var(--brand-line)] bg-[var(--brand-soft)] text-[var(--brand)]">
                  <span
                    aria-hidden="true"
                    className="rs-ping-soft pointer-events-none absolute inset-0 rounded-lg border border-[var(--brand)]"
                  />
                  <Bell className="relative h-3.5 w-3.5" aria-hidden="true" />
                </span>
                <div>
                  <div className="text-[13px] font-semibold text-[var(--fg)]">
                    {flow.notifyTitle}
                  </div>
                  <div className="mt-0.5 font-mono text-[11.5px] text-[var(--muted)]">
                    {flow.notifySub}
                  </div>
                </div>
              </div>
              <span className="font-mono text-[11px] text-[var(--subtle)]">
                {flow.notifyTime}
              </span>
            </div>
          ) : null}
        </div>
        </div>
      </div>
    </div>
  );
}
