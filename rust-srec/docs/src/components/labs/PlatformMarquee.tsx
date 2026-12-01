import { useMemo, useState } from 'react';
import { Link } from 'react-router';
import { ArrowRight, MessageSquare } from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { preloadRoute } from '../../lib/preload';
import { SlidingIndicator, useSlidingIndicator } from '../Motion';

interface PlatformMeta {
  id: string;
  proto: string;
  danmu: boolean;
  color: string;
  link: string;
}

const PLATFORMS: PlatformMeta[] = [
  { id: 'bilibili', proto: 'FLV / HLS', danmu: true, color: '#fb7299', link: '/platforms/bilibili' },
  { id: 'douyin', proto: 'FLV / HLS', danmu: true, color: '#fe2c55', link: '/platforms/douyin' },
  { id: 'douyu', proto: 'FLV', danmu: true, color: '#ff5d23', link: '/platforms/douyu' },
  { id: 'huya', proto: 'FLV / HLS', danmu: true, color: '#ffa900', link: '/platforms/huya' },
  { id: 'twitch', proto: 'HLS / HEVC', danmu: true, color: '#9146ff', link: '/platforms/twitch' },
  { id: 'soop', proto: 'HLS', danmu: true, color: '#4c8bf5', link: '/platforms/soop' },
  { id: 'bigo', proto: 'FLV / HLS', danmu: true, color: '#00d4c4', link: '/platforms/bigo' },
  { id: 'tiktok', proto: 'FLV / HLS / DASH', danmu: true, color: '#00c2ba', link: '/platforms/tiktok' },
  { id: 'twitcasting', proto: 'HLS', danmu: true, color: '#0284c7', link: '/platforms/others#twitcasting' },
  { id: 'pandatv', proto: 'HLS', danmu: false, color: '#6366f1', link: '/platforms/others#pandatv' },
  { id: 'picarto', proto: 'HLS / MP4', danmu: false, color: '#1da1f2', link: '/platforms/others#picarto' },
  { id: 'redbook', proto: 'FLV / HLS', danmu: false, color: '#ff2442', link: '/platforms/others#redbook' },
  { id: 'weibo', proto: 'FLV / HLS', danmu: false, color: '#e6162d', link: '/platforms/others#weibo' },
  { id: 'acfun', proto: 'FLV', danmu: false, color: '#fd4c5d', link: '/platforms/others#acfun' },
];

export function PlatformMarquee() {
  const { t, localize } = useI18n();
  const mq = t.labs.marquee;
  const [mode, setMode] = useState<'showcase' | 'all' | 'danmu'>('showcase');
  const { containerRef, indicator, ready, animated } =
    useSlidingIndicator<HTMLDivElement>(mode);

  const rowA = PLATFORMS.slice(0, 7);
  const rowB = PLATFORMS.slice(7);

  const filtered = useMemo(
    () => (mode === 'danmu' ? PLATFORMS.filter((p) => p.danmu) : PLATFORMS),
    [mode],
  );

  const renderCard = (item: PlatformMeta) => {
    const dest = localize(item.link);
    const label = mq.platformNames[item.id] ?? item.id;
    return (
      <Link
        key={item.id}
        to={dest}
        onMouseEnter={() => void preloadRoute(dest)}
        onFocus={() => void preloadRoute(dest)}
        className="group relative flex min-w-[196px] shrink-0 items-center justify-between gap-3 overflow-hidden rounded-xl border border-[var(--border)] bg-[var(--surface)] px-3.5 py-3 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.04)] transition-colors duration-150 hover:border-[var(--border-strong)]"
      >
        <div className="relative flex min-w-0 items-center gap-2.5">
          <span
            className="h-2.5 w-2.5 shrink-0 rounded-full shadow-2xs"
            style={{ backgroundColor: item.color }}
            aria-hidden="true"
          />
          <div className="min-w-0">
            <div className="truncate text-[13.5px] font-semibold text-[var(--fg)] group-hover:text-[var(--brand)]">
              {label}
            </div>
            <div className="truncate font-mono text-[10.5px] text-[var(--subtle)]">
              {item.proto}
            </div>
          </div>
        </div>
        {item.danmu ? (
          <span className="relative inline-flex shrink-0 items-center gap-1 rounded border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 font-mono text-[10px] font-medium text-[var(--muted)]">
            <MessageSquare className="h-2.5 w-2.5 text-[var(--brand)]" aria-hidden="true" />
            <span>{mq.danmuBadge}</span>
          </span>
        ) : null}
      </Link>
    );
  };

  const overviewDest = localize('/platforms/');

  return (
    <div className="not-prose">
      <div className="mb-5 flex flex-wrap items-center justify-between gap-3">
        <div
          ref={containerRef}
          role="tablist"
          aria-label={mq.filterAria}
          className="relative inline-flex items-center gap-1 rounded-xl border border-[var(--border)] bg-[var(--chrome)]/75 p-1"
        >
          <SlidingIndicator indicator={indicator} animated={animated} className="rounded-lg" />
          {(
            [
              { id: 'showcase', label: mq.modeShowcase },
              { id: 'all', label: mq.modeAll },
              { id: 'danmu', label: mq.modeDanmu },
            ] as const
          ).map((tab) => {
            const active = mode === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={active}
                data-tab-active={active ? 'true' : undefined}
                onClick={() => setMode(tab.id)}
                className={`relative z-10 cursor-pointer rounded-lg px-3 py-1 font-mono text-[12px] font-medium transition-colors ${
                  active
                    ? ready
                      ? 'text-[var(--fg)]'
                      : 'bg-[var(--surface)] text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                    : 'text-[var(--muted)] hover:text-[var(--fg)]'
                }`}
              >
                {tab.label}
              </button>
            );
          })}
        </div>

        <Link
          to={overviewDest}
          onMouseEnter={() => void preloadRoute(overviewDest)}
          onFocus={() => void preloadRoute(overviewDest)}
          className="inline-flex items-center gap-1.5 text-[13px] font-semibold text-[var(--brand)] no-underline hover:text-[var(--brand-hover)]"
        >
          <span>{mq.overviewLink}</span>
          <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
        </Link>
      </div>

      <div key={mode} className="rs-panel-in">
      {mode === 'showcase' ? (
        <div
          className="rs-marquee-stack flex flex-col gap-3 overflow-hidden"
          style={{
            WebkitMaskImage:
              'linear-gradient(to right, transparent, black 6%, black 94%, transparent)',
            maskImage:
              'linear-gradient(to right, transparent, black 6%, black 94%, transparent)',
          }}
        >
          {[
            { items: rowA, trackClass: 'rs-marquee-track-left' },
            { items: rowB, trackClass: 'rs-marquee-track-right' },
          ].map((row, rowIdx) => (
            <div key={rowIdx} className="rs-marquee-row overflow-hidden">
              <div className={row.trackClass}>
                <div className="rs-marquee-group flex gap-3 pr-3">
                  {row.items.map(renderCard)}
                </div>
                <div className="rs-marquee-group rs-marquee-dup flex gap-3 pr-3" aria-hidden="true">
                  {row.items.map(renderCard)}
                </div>
              </div>
            </div>
          ))}
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
          {filtered.map(renderCard)}
        </div>
      )}
      </div>
    </div>
  );
}
