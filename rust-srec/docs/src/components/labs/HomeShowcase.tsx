import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
import {
  BarChart3,
  ChevronLeft,
  ChevronRight,
  Film,
  GitBranch,
  LayoutDashboard,
  ListChecks,
  Maximize2,
  Moon,
  PlayCircle,
  Smartphone,
  Sun,
  Users,
  X,
  type LucideIcon,
} from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { getCurrentTheme, THEME_CHANGE_EVENT } from '../../lib/theme';
import { SlidingIndicator, useSlidingIndicator } from '../Motion';

const useIsomorphicLayoutEffect =
  typeof window !== 'undefined' ? useLayoutEffect : useEffect;

const prefetchedImages = new Set<string>();

const SLUG_ICONS: Record<string, LucideIcon> = {
  dashboard: LayoutDashboard,
  player: PlayCircle,
  streamers: Users,
  session: Film,
  'danmu-stats': BarChart3,
  workflow: GitBranch,
  jobs: ListChecks,
  mobile: Smartphone,
};

function withBaseUrl(path: string): string {
  const base = import.meta.env.BASE_URL || '/';
  return base === '/'
    ? `/${path.replace(/^\//, '')}`
    : `${base.replace(/\/$/, '')}/${path.replace(/^\//, '')}`;
}

function prefetchScreenshot(
  slug: string,
  localeDir: string,
  mode: 'auto' | 'light' | 'dark',
) {
  if (typeof window === 'undefined') return;
  const themeName =
    mode === 'auto'
      ? document.documentElement.dataset.theme === 'dark'
        ? 'dark'
        : 'light'
      : mode;
  const url = withBaseUrl(`images/showcase/${localeDir}/${slug}-${themeName}.webp`);
  if (prefetchedImages.has(url)) return;
  prefetchedImages.add(url);
  const img = new Image();
  img.src = url;
}

export function HomeShowcase({ showHeader = false }: { showHeader?: boolean }) {
  const { t } = useI18n();
  const sc = t.labs.showcase;
  const headerCopy = t.home.sections.showcase;
  const items = sc.items;

  const [activeIdx, setActiveIdx] = useState(0);
  const [mode, setMode] = useState<'auto' | 'light' | 'dark'>('auto');
  const [siteTheme, setSiteTheme] = useState<'light' | 'dark'>('light');
  const [zoomed, setZoomed] = useState(false);
  const [prevView, setPrevView] = useState<{
    idx: number;
    mode: 'auto' | 'light' | 'dark';
  } | null>(null);
  const [transitionSeq, setTransitionSeq] = useState(0);
  const clearTimerRef = useRef<number | null>(null);

  useIsomorphicLayoutEffect(() => {
    setSiteTheme(getCurrentTheme());
  }, []);

  useEffect(() => {
    const onTheme = (e: Event) => {
      const next = (e as CustomEvent<'light' | 'dark'>).detail ?? getCurrentTheme();
      setSiteTheme(next);
    };
    window.addEventListener(THEME_CHANGE_EVENT, onTheme);
    return () => window.removeEventListener(THEME_CHANGE_EVENT, onTheme);
  }, []);

  useEffect(() => {
    return () => {
      if (clearTimerRef.current !== null) {
        window.clearTimeout(clearTimerRef.current);
      }
    };
  }, []);

  const current = items[activeIdx] ?? items[0];
  const CurrentIcon = SLUG_ICONS[current.slug] ?? LayoutDashboard;
  const resolvedMode = mode === 'auto' ? siteTheme : mode;

  const modeToggle = useSlidingIndicator<HTMLDivElement>(resolvedMode);
  const desktopRail = useSlidingIndicator<HTMLDivElement>(activeIdx);
  const mobileTabs = useSlidingIndicator<HTMLDivElement>(activeIdx);

  const imgSrc = (slug: string, themeName: 'light' | 'dark') =>
    withBaseUrl(`images/showcase/${sc.localeDir}/${slug}-${themeName}.webp`);

  const switchView = useCallback(
    (nextIdx: number, nextMode: 'auto' | 'light' | 'dark' = mode) => {
      if (nextIdx === activeIdx) {
        if (nextMode === mode) return;
        if (mode === 'auto' && nextMode === siteTheme) {
          setMode(nextMode);
          return;
        }
      }
      setPrevView({ idx: activeIdx, mode });
      setActiveIdx(nextIdx);
      setMode(nextMode);
      setTransitionSeq((n) => n + 1);
      if (clearTimerRef.current !== null) {
        window.clearTimeout(clearTimerRef.current);
      }
      clearTimerRef.current = window.setTimeout(() => {
        setPrevView(null);
        clearTimerRef.current = null;
      }, 340);
    },
    [activeIdx, mode, siteTheme],
  );

  const goPrev = useCallback(
    () => switchView(activeIdx <= 0 ? items.length - 1 : activeIdx - 1),
    [activeIdx, items.length, switchView],
  );
  const goNext = useCallback(
    () => switchView((activeIdx + 1) % items.length),
    [activeIdx, items.length, switchView],
  );

  useEffect(() => {
    const nextItem = items[(activeIdx + 1) % items.length];
    const prevItem = items[activeIdx <= 0 ? items.length - 1 : activeIdx - 1];
    if (nextItem) prefetchScreenshot(nextItem.slug, sc.localeDir, mode);
    if (prevItem) prefetchScreenshot(prevItem.slug, sc.localeDir, mode);
  }, [activeIdx, mode, sc.localeDir, items]);

  useEffect(() => {
    if (!zoomed) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setZoomed(false);
      else if (e.key === 'ArrowLeft') goPrev();
      else if (e.key === 'ArrowRight') goNext();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [zoomed, goPrev, goNext]);

  const handleHorizontalTabKey = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'ArrowRight') {
      e.preventDefault();
      goNext();
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      goPrev();
    }
  };

  const handleVerticalTabKey = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      goNext();
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      goPrev();
    }
  };

  const getModeBtnClass = (target: 'light' | 'dark') => {
    const isTarget = resolvedMode === target;
    if (modeToggle.ready) {
      return isTarget ? 'text-[var(--fg)]' : 'text-[var(--muted)] hover:text-[var(--fg)]';
    }
    if (mode === target) {
      return 'bg-[var(--surface)] text-[var(--fg)] ring-1 ring-[var(--border)]';
    }
    if (mode === 'auto') {
      return `${target === 'light' ? 'rs-auto-light-active' : 'rs-auto-dark-active'} text-[var(--muted)] hover:text-[var(--fg)]`;
    }
    return 'text-[var(--muted)] hover:text-[var(--fg)]';
  };

  const renderLayerImage = (
    item: (typeof items)[number],
    layerMode: 'auto' | 'light' | 'dark',
  ) =>
    layerMode === 'auto' ? (
      <>
        <img
          src={imgSrc(item.slug, 'light')}
          alt={item.alt}
          decoding="async"
          draggable={false}
          className="rs-only-light max-h-full max-w-full rounded-xl object-contain shadow-[0_14px_36px_-18px_rgba(24,24,27,0.22)]"
        />
        <img
          src={imgSrc(item.slug, 'dark')}
          alt={item.alt}
          decoding="async"
          draggable={false}
          className="rs-only-dark max-h-full max-w-full rounded-xl object-contain shadow-[0_14px_36px_-18px_rgba(0,0,0,0.45)]"
        />
      </>
    ) : (
      <img
        src={imgSrc(item.slug, layerMode)}
        alt={item.alt}
        decoding="async"
        draggable={false}
        className="max-h-full max-w-full rounded-xl object-contain shadow-[0_14px_36px_-18px_rgba(24,24,27,0.22)]"
      />
    );

  const counterText = `${String(activeIdx + 1).padStart(2, '0')} / ${String(items.length).padStart(2, '0')}`;

  return (
    <div className="not-prose">
      {showHeader ? (
        <div className="mb-7 max-w-2xl">
          <span className="font-mono text-[11.5px] font-semibold uppercase tracking-widest text-[var(--brand)]">
            {headerCopy.eyebrow}
          </span>
          <h2 className="mt-2 text-2xl font-semibold tracking-tight text-[var(--fg)] sm:text-3xl">
            {headerCopy.title}
          </h2>
          <p className="mt-2 text-[14.5px] leading-relaxed text-[var(--muted)]">
            {headerCopy.subtitle}
          </p>
        </div>
      ) : null}

      {/* Unified Showcase Frame */}
      <div className="overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] shadow-[0_14px_40px_-24px_rgba(24,24,27,0.16)]">
        {/* Integrated Top Chrome Bar */}
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border)] bg-[var(--chrome)]/50 px-4 py-2.5 sm:px-5">
          <div key={current.slug} className="rs-panel-in flex min-w-0 items-center gap-2.5">
            <CurrentIcon className="h-4 w-4 shrink-0 text-[var(--brand)]" aria-hidden="true" />
            <span className="truncate text-[13.5px] font-semibold text-[var(--fg)]">
              {current.tab}
            </span>
            <span className="hidden rounded-md border border-[var(--border)] bg-[var(--surface)]/80 px-2 py-0.5 font-mono text-[11px] text-[var(--subtle)] sm:inline-flex">
              {sc.urlPrefix}
              {current.urlPath}
            </span>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            {/* Theme Mode Toggle */}
            <div
              ref={modeToggle.containerRef}
              className="relative flex items-center gap-0.5 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-0.5 font-mono text-[11.5px]"
            >
              <SlidingIndicator
                indicator={modeToggle.indicator}
                animated={modeToggle.animated}
                className="rounded-md"
              />
              <button
                type="button"
                onClick={() => switchView(activeIdx, 'light')}
                onMouseEnter={() => prefetchScreenshot(current.slug, sc.localeDir, 'light')}
                onFocus={() => prefetchScreenshot(current.slug, sc.localeDir, 'light')}
                aria-label={sc.switchToLight}
                data-tab-active={resolvedMode === 'light' ? 'true' : undefined}
                className={`relative z-10 inline-flex cursor-pointer items-center gap-1 rounded-md px-2.5 py-1 transition-colors ${getModeBtnClass('light')}`}
              >
                <Sun className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{sc.lightLabel}</span>
              </button>
              <button
                type="button"
                onClick={() => switchView(activeIdx, 'dark')}
                onMouseEnter={() => prefetchScreenshot(current.slug, sc.localeDir, 'dark')}
                onFocus={() => prefetchScreenshot(current.slug, sc.localeDir, 'dark')}
                aria-label={sc.switchToDark}
                data-tab-active={resolvedMode === 'dark' ? 'true' : undefined}
                className={`relative z-10 inline-flex cursor-pointer items-center gap-1 rounded-md px-2.5 py-1 transition-colors ${getModeBtnClass('dark')}`}
              >
                <Moon className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{sc.darkLabel}</span>
              </button>
            </div>

            <span className="hidden h-4 w-px bg-[var(--border)] sm:block" aria-hidden="true" />

            {/* Prev / Next / Zoom */}
            <div className="flex items-center gap-0.5">
              <button
                type="button"
                onClick={goPrev}
                aria-label={sc.prevLabel}
                className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-lg text-[var(--muted)] transition-all duration-150 hover:bg-[var(--surface)] hover:text-[var(--fg)] active:scale-[0.95]"
              >
                <ChevronLeft className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={goNext}
                aria-label={sc.nextLabel}
                className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-lg text-[var(--muted)] transition-all duration-150 hover:bg-[var(--surface)] hover:text-[var(--fg)] active:scale-[0.95]"
              >
                <ChevronRight className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => setZoomed(true)}
                aria-label={sc.zoomLabel}
                className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-lg text-[var(--muted)] transition-all duration-150 hover:bg-[var(--surface)] hover:text-[var(--brand)] active:scale-[0.95]"
              >
                <Maximize2 className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        </div>

        {/* Mobile Horizontal Tab Rail */}
        <div className="border-b border-[var(--border)] bg-[var(--bg)]/55 px-3 py-2 lg:hidden">
          <div
            ref={mobileTabs.containerRef}
            role="tablist"
            aria-label={sc.tabsAria}
            onKeyDown={handleHorizontalTabKey}
            className="no-scrollbar relative flex items-center gap-1 overflow-x-auto"
          >
            <SlidingIndicator
              indicator={mobileTabs.indicator}
              animated={mobileTabs.animated}
              className="rounded-lg"
            />
            {items.map((item, idx) => {
              const active = activeIdx === idx;
              const Icon = SLUG_ICONS[item.slug] ?? LayoutDashboard;
              return (
                <button
                  key={item.slug}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  data-tab-active={active ? 'true' : undefined}
                  onMouseEnter={() => prefetchScreenshot(item.slug, sc.localeDir, mode)}
                  onFocus={() => prefetchScreenshot(item.slug, sc.localeDir, mode)}
                  onClick={() => switchView(idx)}
                  className={`relative z-10 inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-[12.5px] whitespace-nowrap transition-colors ${
                    active
                      ? mobileTabs.ready
                        ? 'font-semibold text-[var(--fg)]'
                        : 'bg-[var(--surface)] font-semibold text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                      : 'font-medium text-[var(--muted)] hover:text-[var(--fg)]'
                  }`}
                >
                  <Icon
                    className={`h-3.5 w-3.5 shrink-0 ${active ? 'text-[var(--brand)]' : 'text-[var(--subtle)]'}`}
                    aria-hidden="true"
                  />
                  <span>{item.tab}</span>
                </button>
              );
            })}
          </div>
        </div>

        {/* Desktop Split Layout */}
        <div className="grid grid-cols-1 lg:grid-cols-[264px_minmax(0,1fr)]">
          {/* Left Uniform Navigation Rail */}
          <div className="hidden border-r border-[var(--border)] bg-[var(--bg)]/55 p-3 lg:flex lg:flex-col">
            <div
              ref={desktopRail.containerRef}
              role="tablist"
              aria-label={sc.tabsAria}
              aria-orientation="vertical"
              onKeyDown={handleVerticalTabKey}
              className="relative flex flex-col gap-0.5"
            >
              <SlidingIndicator
                indicator={desktopRail.indicator}
                animated={desktopRail.animated}
                className="rounded-xl"
              />
              {items.map((item, idx) => {
                const active = activeIdx === idx;
                const Icon = SLUG_ICONS[item.slug] ?? LayoutDashboard;
                return (
                  <button
                    key={item.slug}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    data-tab-active={active ? 'true' : undefined}
                    onMouseEnter={() => prefetchScreenshot(item.slug, sc.localeDir, mode)}
                    onFocus={() => prefetchScreenshot(item.slug, sc.localeDir, mode)}
                    onClick={() => switchView(idx)}
                    className={`group relative z-10 flex w-full cursor-pointer items-center justify-between gap-2.5 rounded-xl px-3 py-2.5 text-left transition-colors ${
                      active && !desktopRail.ready
                        ? 'bg-[var(--surface)] shadow-2xs ring-1 ring-[var(--border)]'
                        : ''
                    }`}
                  >
                    <span className="flex min-w-0 items-center gap-2.5">
                      <Icon
                        className={`h-4 w-4 shrink-0 transition-colors ${
                          active
                            ? 'text-[var(--brand)]'
                            : 'text-[var(--subtle)] group-hover:text-[var(--fg)]'
                        }`}
                        aria-hidden="true"
                      />
                      <span
                        className={`truncate text-[13.5px] transition-colors ${
                          active
                            ? 'font-semibold text-[var(--fg)]'
                            : 'font-medium text-[var(--muted)] group-hover:text-[var(--fg)]'
                        }`}
                      >
                        {item.tab}
                      </span>
                    </span>
                    <ChevronRight
                      className={`h-3.5 w-3.5 shrink-0 text-[var(--brand)] transition-all duration-200 ${
                        active ? 'translate-x-0 opacity-100' : '-translate-x-1 opacity-0'
                      }`}
                      aria-hidden="true"
                    />
                  </button>
                );
              })}
            </div>

            {/* Pinned Bottom Caption & Step Indicator */}
            <div className="mt-auto border-t border-[var(--border)] px-1.5 pt-3.5">
              <div className="flex items-center justify-between gap-2">
                <span className="font-mono text-[11px] font-medium text-[var(--subtle)] tabular-nums">
                  {counterText}
                </span>
                <div className="flex items-center gap-1" aria-label={sc.paginationAria}>
                  {items.map((item, idx) => {
                    const active = idx === activeIdx;
                    return (
                      <button
                        key={item.slug}
                        type="button"
                        aria-label={item.tab}
                        onClick={() => switchView(idx)}
                        className={`h-1.5 cursor-pointer rounded-full transition-all duration-300 ${
                          active
                            ? 'w-4 bg-[var(--brand)]'
                            : 'w-1.5 bg-[var(--border-strong)] hover:bg-[var(--subtle)]'
                        }`}
                      />
                    );
                  })}
                </div>
              </div>
              <p
                key={current.slug}
                className="rs-panel-in mt-2.5 min-h-[3.75rem] text-[12.5px] leading-relaxed text-[var(--muted)]"
              >
                {current.caption}
              </p>
            </div>
          </div>

          {/* Right Fixed-Aspect Cross-Fade Stage */}
          <div className="rs-stage-canvas relative flex items-center justify-center p-3 sm:p-4 lg:p-5">
            <div
              className="group relative aspect-[145/100] w-full cursor-zoom-in overflow-hidden rounded-xl"
              onClick={() => setZoomed(true)}
            >
              {prevView !== null ? (
                <div
                  key={`out-${prevView.idx}-${prevView.mode}-${transitionSeq}`}
                  aria-hidden="true"
                  className="rs-stage-out pointer-events-none absolute inset-0 flex items-center justify-center"
                >
                  {renderLayerImage(items[prevView.idx] ?? current, prevView.mode)}
                </div>
              ) : null}

              <div
                key={`in-${activeIdx}-${mode}-${transitionSeq}`}
                className={`${prevView !== null ? 'rs-stage-in' : ''} absolute inset-0 flex items-center justify-center`}
              >
                {renderLayerImage(current, mode)}
              </div>

              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  setZoomed(true);
                }}
                aria-label={sc.zoomLabel}
                className="absolute right-3 bottom-3 z-10 inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)]/92 px-2.5 py-1.5 font-mono text-[11px] font-medium text-[var(--fg)] opacity-0 shadow-sm backdrop-blur-xs transition-all duration-150 group-hover:opacity-100 hover:border-[var(--brand-line)] hover:text-[var(--brand)] focus-visible:opacity-100 active:scale-[0.96]"
              >
                <Maximize2 className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{sc.zoomLabel}</span>
              </button>
            </div>
          </div>
        </div>

        {/* Mobile Bottom Caption Strip */}
        <div className="flex items-start justify-between gap-3 border-t border-[var(--border)] bg-[var(--bg)]/55 px-4 py-3 lg:hidden">
          <p key={current.slug} className="rs-panel-in text-[12.5px] leading-relaxed text-[var(--muted)]">
            {current.caption}
          </p>
          <span className="shrink-0 font-mono text-[11px] font-medium text-[var(--subtle)] tabular-nums">
            {counterText}
          </span>
        </div>
      </div>

      {/* Lightbox Modal */}
      {zoomed ? (
        <div
          className="rs-backdrop-in fixed inset-0 z-50 flex items-center justify-center bg-black/82 p-4 backdrop-blur-xs"
          onClick={() => setZoomed(false)}
          role="dialog"
          aria-modal="true"
        >
          <div
            className="rs-modal-in relative max-h-[92vh] w-full max-w-6xl overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-center justify-between gap-3 border-b border-[var(--border)] px-4 py-2.5">
              <span className="truncate text-sm font-semibold text-[var(--fg)]">
                {current.tab} — {current.caption}
              </span>
              <div className="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  onClick={goPrev}
                  aria-label={sc.prevLabel}
                  className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md border border-[var(--border)] bg-[var(--surface)] text-[var(--muted)] transition-all hover:text-[var(--fg)] active:scale-[0.96]"
                >
                  <ChevronLeft className="h-4 w-4" />
                </button>
                <button
                  type="button"
                  onClick={goNext}
                  aria-label={sc.nextLabel}
                  className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md border border-[var(--border)] bg-[var(--surface)] text-[var(--muted)] transition-all hover:text-[var(--fg)] active:scale-[0.96]"
                >
                  <ChevronRight className="h-4 w-4" />
                </button>
                <button
                  type="button"
                  onClick={() => setZoomed(false)}
                  aria-label={sc.closeLabel}
                  className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md border border-[var(--border)] bg-[var(--surface)] text-[var(--fg)] transition-all hover:text-[var(--brand)] active:scale-[0.96]"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>
            </div>
            <div className="max-h-[82vh] overflow-auto bg-[var(--bg)]">
              <div key={`${current.slug}-${mode}`} className="rs-panel-in">
                {mode === 'auto' ? (
                  <>
                    <img
                      src={imgSrc(current.slug, 'light')}
                      alt={current.alt}
                      decoding="async"
                      className="rs-only-light w-full"
                    />
                    <img
                      src={imgSrc(current.slug, 'dark')}
                      alt={current.alt}
                      decoding="async"
                      className="rs-only-dark w-full"
                    />
                  </>
                ) : (
                  <img
                    src={imgSrc(current.slug, mode)}
                    alt={current.alt}
                    decoding="async"
                    className="w-full"
                  />
                )}
              </div>
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
