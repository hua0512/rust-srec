import { useEffect, useState } from 'react';
import { Activity, MessageSquare, ShieldCheck } from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { SlidingIndicator, useSlidingIndicator } from '../Motion';

function formatClock(totalSeconds: number): string {
  const hrs = Math.floor(totalSeconds / 3600);
  const mins = Math.floor((totalSeconds % 3600) / 60);
  const secs = totalSeconds % 60;
  return [hrs, mins, secs].map((n) => String(n).padStart(2, '0')).join(':');
}

const EQ_BARS = [
  { h: 38, cls: 'rs-eq-a', dur: '0.88s', delay: '-0.22s' },
  { h: 72, cls: 'rs-eq-b', dur: '1.12s', delay: '-0.64s' },
  { h: 54, cls: 'rs-eq-c', dur: '0.79s', delay: '-0.11s' },
  { h: 92, cls: 'rs-eq-a', dur: '1.03s', delay: '-0.51s' },
  { h: 64, cls: 'rs-eq-c', dur: '0.94s', delay: '-0.83s' },
  { h: 86, cls: 'rs-eq-b', dur: '0.82s', delay: '-0.37s' },
  { h: 48, cls: 'rs-eq-a', dur: '1.16s', delay: '-0.19s' },
  { h: 78, cls: 'rs-eq-c', dur: '0.86s', delay: '-0.71s' },
  { h: 60, cls: 'rs-eq-b', dur: '1.04s', delay: '-0.44s' },
  { h: 84, cls: 'rs-eq-a', dur: '0.76s', delay: '-0.58s' },
] as const;

const SCENE_STYLES = {
  bilibili:
    'radial-gradient(62% 72% at 74% 34%, rgba(251, 114, 153, 0.34), transparent 72%), radial-gradient(56% 64% at 24% 78%, rgba(251, 146, 60, 0.18), transparent 70%), radial-gradient(48% 58% at 15% 18%, rgba(99, 102, 241, 0.18), transparent 70%)',
  twitch:
    'radial-gradient(62% 72% at 72% 32%, rgba(169, 112, 255, 0.36), transparent 72%), radial-gradient(56% 64% at 24% 78%, rgba(34, 211, 238, 0.22), transparent 70%), radial-gradient(48% 58% at 18% 20%, rgba(129, 140, 248, 0.14), transparent 70%)',
  douyin:
    'radial-gradient(60% 70% at 76% 32%, rgba(254, 44, 85, 0.34), transparent 72%), radial-gradient(58% 64% at 22% 76%, rgba(45, 212, 191, 0.24), transparent 70%), radial-gradient(48% 56% at 16% 18%, rgba(244, 114, 182, 0.14), transparent 70%)',
} as const;

const DANMU_LANE_CLASSES = [
  'rs-danmu-belt',
  'rs-danmu-belt rs-danmu-belt-1',
  'rs-danmu-belt rs-danmu-belt-2',
  'rs-danmu-belt rs-danmu-belt-3',
  'rs-danmu-belt rs-danmu-belt-4',
] as const;

function getDanmuColor(laneIdx: number, itemIdx: number): string {
  const slot = (laneIdx * 7 + itemIdx * 3) % 12;
  if (slot === 0) return '#fde047';
  if (slot === 4) return '#67e8f9';
  if (slot === 7) return '#f9a8d4';
  if (slot === 10) return '#ddd6fe';
  return '#ffffff';
}

export function HomeHeroVisual() {
  const { t } = useI18n();
  const hv = t.labs.heroVisual;
  const [presetIdx, setPresetIdx] = useState(0);
  const [elapsed, setElapsed] = useState(0);
  const { containerRef, indicator, ready, animated } =
    useSlidingIndicator<HTMLDivElement>(presetIdx);

  useEffect(() => {
    const timer = window.setInterval(() => {
      setElapsed((prev) => prev + 1);
    }, 1000);
    return () => window.clearInterval(timer);
  }, []);

  const current = hv.presets[presetIdx] ?? hv.presets[0];
  const currentTime = formatClock(current.baseSeconds + elapsed);
  const sceneBg = SCENE_STYLES[current.id] ?? SCENE_STYLES.bilibili;

  return (
    <div className="not-prose relative w-full overflow-hidden rounded-2xl border border-[var(--border-strong)]/75 bg-[var(--surface)] p-2 shadow-[0_24px_60px_-24px_rgba(24,24,27,0.2),0_4px_16px_-4px_rgba(212,67,21,0.08)]">
      {/* Full-Bleed Cinema Broadcast Viewport */}
      <div className="rs-danmu-viewport relative aspect-[16/10] w-full overflow-hidden rounded-xl border select-none">
        {/* Per-Platform Atmospheric Stage Lighting */}
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 transition-all duration-500"
          style={{ backgroundImage: sceneBg }}
        />
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 bg-gradient-to-t from-black/85 via-black/15 to-black/35"
        />

        {/* Floating Top HUD */}
        <div className="absolute inset-x-3 top-3 z-20 flex items-center justify-between gap-2">
          <span className="inline-flex items-center gap-2 rounded-full border border-white/15 bg-black/50 px-2.5 py-1 font-mono text-[11px] font-semibold text-white backdrop-blur-md">
            <span className="rs-rec-dot h-2 w-2 rounded-full bg-[#ef4444] shadow-[0_0_8px_#ef4444]" />
            <span className="text-[#fca5a5]">{hv.liveTag}</span>
            <span className="tabular-nums">{currentTime}</span>
          </span>

          <span className="inline-flex items-center gap-1.5 rounded-full border border-white/15 bg-black/45 px-2.5 py-1 font-mono text-[11px] text-white/90 backdrop-blur-md tabular-nums">
            <Activity className="h-3 w-3 text-[#ff8a65]" aria-hidden="true" />
            <span>{current.metric}</span>
          </span>
        </div>

        {/* Authentic 5-Lane Bare-Text Danmu Layer */}
        <div
          key={current.id}
          className="rs-danmu-mask rs-panel-in absolute inset-x-0 top-11 bottom-16 z-10 flex flex-col justify-between overflow-hidden"
        >
          {current.danmu.map((lane, laneIdx) => {
            const items = [...lane, ...lane];
            const beltClass = DANMU_LANE_CLASSES[laneIdx % DANMU_LANE_CLASSES.length];
            return (
              <div
                key={`${current.id}-${laneIdx}`}
                className="overflow-hidden whitespace-nowrap"
              >
                <div className={beltClass}>
                  {items.map((text, itemIdx) => {
                    const color = getDanmuColor(laneIdx, itemIdx);
                    const large = (laneIdx + itemIdx) % 3 === 0;
                    return (
                      <span
                        key={itemIdx}
                        className={`rs-danmu-text inline-block tracking-tight ${
                          large ? 'text-[13.5px] font-semibold' : 'text-[12.5px] font-medium'
                        }`}
                        style={{ color }}
                      >
                        {text}
                      </span>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </div>

        {/* Bottom Streamer Overlay & Organic EQ */}
        <div className="absolute inset-x-0 bottom-0 z-20 flex items-end justify-between gap-3 px-4 pt-6 pb-3.5">
          <div key={current.id} className="rs-panel-in flex min-w-0 items-center gap-3">
            <span
              className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full border border-white/25 font-mono text-[13px] font-bold text-white shadow-sm"
              style={{ backgroundColor: current.accent }}
              aria-hidden="true"
            >
              {current.avatar}
            </span>
            <div className="min-w-0">
              <h3 className="truncate text-[14.5px] font-semibold tracking-tight text-white sm:text-[15.5px]">
                {current.title}
              </h3>
              <p className="truncate font-mono text-[11px] text-white/65">{current.handle}</p>
            </div>
          </div>

          <div className="flex h-5 shrink-0 items-end gap-0.5 pb-0.5" aria-hidden="true">
            {EQ_BARS.map((bar, i) => (
              <span
                key={i}
                className={`rs-eq-bar ${bar.cls} w-0.5 rounded-full bg-white/85 sm:w-1`}
                style={{
                  height: `${Math.round((bar.h / 100) * 18)}px`,
                  animationDuration: bar.dur,
                  animationDelay: bar.delay,
                }}
              />
            ))}
          </div>
        </div>
      </div>

      {/* Compact Multi-Room Switcher & Status Dock */}
      <div className="mt-2 flex flex-wrap items-center justify-between gap-2 px-1.5 py-1">
        <div
          ref={containerRef}
          role="tablist"
          aria-label={hv.switchLabel}
          className="relative flex shrink-0 items-center gap-0.5 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-0.5"
        >
          <SlidingIndicator indicator={indicator} animated={animated} className="rounded-md" />
          {hv.presets.map((preset, idx) => {
            const active = idx === presetIdx;
            return (
              <button
                key={preset.id}
                type="button"
                role="tab"
                aria-selected={active}
                data-tab-active={active ? 'true' : undefined}
                onClick={() => {
                  setPresetIdx(idx);
                  setElapsed(0);
                }}
                className={`relative z-10 inline-flex cursor-pointer items-center gap-1.5 rounded-md px-2.5 py-1 font-mono text-[11.5px] font-medium transition-colors ${
                  active
                    ? ready
                      ? 'text-[var(--fg)]'
                      : 'bg-[var(--surface)] text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                    : 'text-[var(--muted)] hover:text-[var(--fg)]'
                }`}
              >
                <span
                  className="h-1.5 w-1.5 rounded-full"
                  style={{ backgroundColor: preset.accent }}
                />
                <span>{preset.label}</span>
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-3 font-mono text-[11.5px]">
          <span className="inline-flex items-center gap-1.5 text-[var(--ok)]">
            <ShieldCheck className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>{hv.repairBadge}</span>
          </span>
          <span className="hidden items-center gap-1.5 text-[var(--muted)] sm:inline-flex">
            <MessageSquare className="h-3.5 w-3.5 shrink-0 text-[var(--brand)]" aria-hidden="true" />
            <span>{hv.danmuBadge}</span>
          </span>
        </div>
      </div>
    </div>
  );
}
