import { Link } from 'react-router';
import {
  ArrowRight,
  ArrowUpRight,
  Bell,
  ChevronRight,
  Download,
  GitBranch,
  MessageSquare,
  PlayCircle,
  Radio,
  Server,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { GitHubIcon } from '../components/Icons';
import { useI18n } from '../i18n/context';
import { DOC_VERSION } from '../lib/docs';
import { preloadRoute } from '../lib/preload';
import { HomeHeroVisual } from '../components/labs/HomeHeroVisual';
import { HomeShowcase } from '../components/labs/HomeShowcase';
import { AnimatedFlowDemo } from '../components/labs/AnimatedFlowDemo';
import { PlatformMarquee } from '../components/labs/PlatformMarquee';
import { TierComparison } from '../components/labs/TierComparison';
import { HomeBottomCta } from '../components/labs/HomeBottomCta';
import { Reveal } from '../components/Motion';

function withBaseUrl(path: string): string {
  const base = import.meta.env.BASE_URL || '/';
  return base === '/'
    ? `/${path.replace(/^\//, '')}`
    : `${base.replace(/\/$/, '')}/${path.replace(/^\//, '')}`;
}

const HERO_HIGHLIGHT_META = {
  capture: {
    Icon: Radio,
    tone: 'border-[var(--brand-line)]/60 bg-[var(--brand-soft)] text-[var(--brand)]',
  },
  danmu: {
    Icon: PlayCircle,
    tone: 'border-[var(--warn)]/25 bg-[var(--warn-soft)] text-[var(--warn)]',
  },
  organize: {
    Icon: Sparkles,
    tone: 'border-[var(--accent-cool-line)] bg-[var(--accent-cool-soft)] text-[var(--accent-cool)]',
  },
  free: {
    Icon: ShieldCheck,
    tone: 'border-[var(--ok)]/25 bg-[var(--ok-soft)] text-[var(--ok)]',
  },
} as const;

export function HomePage() {
  const { t, localize } = useI18n();

  const startHref = localize('/getting-started/');
  const downloadHref = localize('/getting-started/installation');
  const latestNotesHref = localize(`/release-notes/v${DOC_VERSION}`);

  const capById = new Map(t.home.capabilities.map((c) => [c.id, c]));
  const repairCap = capById.get('repair');
  const detectCap = capById.get('detect');
  const danmuCap = capById.get('danmu');
  const dagCap = capById.get('dag');
  const notifyCap = capById.get('notify');
  const deployCap = capById.get('deploy');

  const renderCapCard = (
    cap: (typeof t.home.capabilities)[number] | undefined,
    colSpanClass: string,
    Icon: typeof Radio,
    iconToneClass: string,
    visual: React.ReactNode,
  ) => {
    if (!cap) return null;
    const dest = localize(cap.link);
    return (
      <Link
        key={cap.id}
        to={dest}
        onMouseEnter={() => void preloadRoute(dest)}
        onFocus={() => void preloadRoute(dest)}
        className={`group relative flex flex-col justify-between rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.04)] transition-all duration-150 hover:-translate-y-0.5 hover:border-[var(--border-strong)] hover:shadow-[0_10px_28px_-16px_rgba(24,24,27,0.16)] sm:p-6 ${colSpanClass}`}
      >
        <div>
          <div className="flex items-center justify-between gap-3">
            <span
              className={`inline-flex h-9 w-9 items-center justify-center rounded-xl border shadow-2xs ${iconToneClass}`}
            >
              <Icon className="h-4 w-4" aria-hidden="true" />
            </span>
            <span className="inline-flex items-center gap-1 font-mono text-[11.5px] font-medium text-[var(--subtle)] transition-colors group-hover:text-[var(--brand)]">
              <span>{cap.linkText}</span>
              <ArrowRight
                className="h-3.5 w-3.5 transition-transform group-hover:translate-x-0.5"
                aria-hidden="true"
              />
            </span>
          </div>

          <h3 className="mt-4 text-[17px] font-semibold tracking-tight text-[var(--fg)] group-hover:text-[var(--brand)]">
            {cap.title}
          </h3>
          <p className="mt-1.5 text-[13.5px] leading-relaxed text-[var(--muted)]">
            {cap.details}
          </p>
        </div>

        <div className="mt-5">{visual}</div>
      </Link>
    );
  };

  return (
    <div className="flex flex-col">
      {/* Above-the-Fold 2-Column Hero */}
      <section className="flex flex-col justify-center border-b border-[var(--border)] rs-hero-studio lg:min-h-[min(calc(100svh-3.5rem),1080px)]">
        <div className="mx-auto w-full max-w-[1240px] px-4 py-10 sm:px-6 lg:py-12">
          <div className="grid grid-cols-1 items-center gap-12 lg:grid-cols-12 lg:gap-14">
              {/* Left Copy & Actions */}
              <div className="lg:col-span-6">
                <Link
                  to={latestNotesHref}
                  onMouseEnter={() => void preloadRoute(latestNotesHref)}
                  onFocus={() => void preloadRoute(latestNotesHref)}
                  className="group inline-flex items-center gap-2.5 rounded-full border border-[var(--border)] bg-[var(--surface)] px-3.5 py-1.5 font-mono text-[11.5px] font-medium text-[var(--muted)] no-underline shadow-2xs transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg)]"
                >
                  <span className="rs-rec-dot h-2 w-2 rounded-full bg-[var(--brand)]" />
                  <span className="font-semibold text-[var(--brand)]">v{DOC_VERSION}</span>
                  <span aria-hidden="true" className="text-[var(--border-strong)]">
                    ·
                  </span>
                  <span>{t.home.heroBadgeLabel}</span>
                  <ArrowUpRight
                    className="h-3.5 w-3.5 text-[var(--subtle)] transition-transform group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-[var(--brand)]"
                    aria-hidden="true"
                  />
                </Link>

                <h1 className="mt-6 text-[40px] font-bold tracking-[-0.04em] leading-[1.16] text-[var(--fg)] sm:text-[50px] lg:text-[56px]">
                  <span className="block">{t.home.heroTitleLead}</span>
                  <span className="block text-[var(--brand)]">{t.home.heroTitleAccent}</span>
                </h1>

                <p className="mt-5 max-w-[32rem] text-[16px] leading-[1.75] text-[var(--muted)] sm:text-[16.5px]">
                  {t.home.heroSubtitle}
                </p>

                <div className="mt-9 flex flex-wrap items-center gap-3">
                  <Link
                    to={startHref}
                    onMouseEnter={() => void preloadRoute(startHref)}
                    onFocus={() => void preloadRoute(startHref)}
                    className="inline-flex items-center gap-2 rounded-xl bg-[var(--brand-bg)] px-6 py-3 text-[15px] font-semibold text-white no-underline shadow-[0_2px_6px_rgba(201,61,18,0.25),0_10px_24px_-10px_rgba(201,61,18,0.45)] transition-all duration-150 hover:bg-[var(--brand-hover)] active:scale-[0.98]"
                  >
                    <span>{t.home.primaryCta}</span>
                    <ArrowRight className="h-4 w-4" aria-hidden="true" />
                  </Link>

                  <Link
                    to={downloadHref}
                    onMouseEnter={() => void preloadRoute(downloadHref)}
                    onFocus={() => void preloadRoute(downloadHref)}
                    className="inline-flex items-center gap-2 rounded-xl border border-[var(--border-strong)] bg-[var(--surface)] px-5 py-3 text-[15px] font-semibold text-[var(--fg)] no-underline shadow-2xs transition-all duration-150 hover:border-[var(--brand-line)] hover:text-[var(--brand)] active:scale-[0.98]"
                  >
                    <Download className="h-4 w-4 text-[var(--subtle)]" aria-hidden="true" />
                    <span>{t.home.secondaryCta}</span>
                  </Link>

                  <a
                    href="https://github.com/hua0512/rust-srec"
                    target="_blank"
                    rel="noopener noreferrer"
                    className="inline-flex items-center gap-2 rounded-xl border border-[var(--border)] bg-[var(--surface)]/80 px-4.5 py-3 text-[15px] font-medium text-[var(--muted)] no-underline shadow-2xs transition-all duration-150 hover:border-[var(--border-strong)] hover:text-[var(--fg)] active:scale-[0.98]"
                  >
                    <GitHubIcon className="h-4 w-4" />
                    <span>{t.home.githubCta}</span>
                  </a>
                </div>
              </div>

            {/* Right Interactive Live Broadcast Monitor */}
            <div className="lg:col-span-6">
              <HomeHeroVisual />
            </div>
          </div>

          {/* Interactive Value Highlight Cards */}
          <div className="mt-12 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:mt-16 lg:grid-cols-4">
            {t.home.heroHighlights.map((item) => {
              const meta = HERO_HIGHLIGHT_META[item.id];
              const Icon = meta.Icon;
              return (
                <a
                  key={item.id}
                  href={item.href}
                  className="group flex items-start gap-3.5 rounded-2xl border border-[var(--border)] bg-[var(--surface)]/78 p-4 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.03)] backdrop-blur-xs transition-all duration-200 hover:-translate-y-0.5 hover:border-[var(--border-strong)] hover:bg-[var(--surface)] hover:shadow-[0_10px_26px_-18px_rgba(24,24,27,0.18)] active:scale-[0.99]"
                >
                  <span
                    className={`inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border ${meta.tone}`}
                  >
                    <Icon className="h-4 w-4" aria-hidden="true" />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[14px] font-semibold tracking-tight text-[var(--fg)] transition-colors group-hover:text-[var(--brand)]">
                        {item.title}
                      </span>
                      <ChevronRight
                        className="h-3.5 w-3.5 shrink-0 -translate-x-1 text-[var(--brand)] opacity-0 transition-all duration-200 group-hover:translate-x-0 group-hover:opacity-100"
                        aria-hidden="true"
                      />
                    </div>
                    <p className="mt-1 text-[12.5px] leading-relaxed text-[var(--muted)]">
                      {item.detail}
                    </p>
                  </div>
                </a>
              );
            })}
          </div>
        </div>
      </section>

      {/* Studio Interface Gallery */}
      <section id="showcase" className="scroll-mt-20 border-b border-[var(--border)] bg-[var(--chrome)]/45">
        <div className="mx-auto max-w-[1240px] px-4 py-12 sm:px-6 lg:py-16">
          <Reveal>
            <HomeShowcase showHeader />
          </Reveal>
        </div>
      </section>

      {/* Asymmetric Capabilities Bento Grid */}
      <section className="bg-[var(--bg)]">
        <div className="mx-auto w-full max-w-[1240px] px-4 py-16 sm:px-6 lg:py-20">
          <Reveal>
            <div className="mb-10 max-w-2xl">
              <span className="font-mono text-[11.5px] font-semibold uppercase tracking-widest text-[var(--brand)]">
                {t.home.bento.eyebrow}
              </span>
              <h2 className="mt-2 text-2xl font-semibold tracking-tight text-[var(--fg)] sm:text-3xl">
                {t.home.bento.title}
              </h2>
              <p className="mt-2 text-[14.5px] leading-relaxed text-[var(--muted)]">
                {t.home.bento.subtitle}
              </p>
            </div>
          </Reveal>

          <Reveal delay={60}>
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
            {/* Row 1 Left (7 cols): Mesio Stream Repair */}
            {renderCapCard(
              repairCap,
              'lg:col-span-7',
              ShieldCheck,
              'border-[var(--ok)]/20 bg-[var(--ok-soft)] text-[var(--ok)]',
              <div className="space-y-2.5 rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3.5 font-mono text-[11px]">
                <div className="flex items-center justify-between gap-3">
                  <span className="flex items-center gap-2 text-[var(--err)]">
                    <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--err)]" aria-hidden="true" />
                    <span>{t.home.bento.repairRaw}</span>
                  </span>
                  <span
                    className="flex w-28 items-center gap-1 rounded-full bg-[var(--err-soft)] px-1 py-0.5 transition-opacity duration-200 group-hover:opacity-55"
                    aria-hidden="true"
                  >
                    <span className="h-1.5 w-6 rounded-full bg-[var(--err)]/75" />
                    <span className="h-1.5 w-3 rounded-full bg-[var(--err)]/75" />
                    <span className="h-1.5 w-8 rounded-full bg-[var(--err)]/75" />
                  </span>
                </div>
                <div className="flex items-center justify-between gap-3">
                  <span className="flex items-center gap-2 text-[var(--ok)]">
                    <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--ok)]" aria-hidden="true" />
                    <span>{t.home.bento.repairFixed}</span>
                  </span>
                  <div className="flex items-center gap-2">
                    <span className="h-1.5 w-16 origin-left rounded-full bg-[var(--ok)] transition-transform duration-300 group-hover:scale-x-115" aria-hidden="true" />
                    <span className="rounded-md border border-[var(--ok)]/25 bg-[var(--ok-soft)] px-1.5 py-0.5 text-[10.5px] text-[var(--ok)]">
                      {t.home.bento.repairChip}
                    </span>
                  </div>
                </div>
              </div>,
            )}

            {/* Row 1 Right (5 cols): Auto Detection */}
            {renderCapCard(
              detectCap,
              'lg:col-span-5',
              Radio,
              'border-[var(--brand-line)] bg-[var(--brand-soft)] text-[var(--brand)]',
              <div className="space-y-1.5 rounded-xl border border-[var(--border)] bg-[var(--bg)] p-2.5 font-mono text-[11px]">
                <div className="flex items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5 transition-colors duration-200 group-hover:border-[var(--brand-line)]">
                  <span className="flex items-center gap-2 text-[var(--fg)]">
                    <span className="rs-rec-dot h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--brand)]" aria-hidden="true" />
                    <span>Bilibili · 1080p60</span>
                  </span>
                  <span className="rounded border border-[var(--brand-line)] bg-[var(--brand-soft)] px-1.5 py-0.5 text-[10px] text-[var(--brand)]">
                    {t.home.bento.detectLive}
                  </span>
                </div>
                <div className="flex items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5 text-[var(--subtle)]">
                  <span className="flex items-center gap-2">
                    <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--border-strong)]" aria-hidden="true" />
                    <span>Twitch · {t.home.bento.detectSchedule}</span>
                  </span>
                  <span className="rounded bg-[var(--chrome)] px-1.5 py-0.5 text-[10px] text-[var(--subtle)]">
                    {t.home.bento.detectStandby}
                  </span>
                </div>
              </div>,
            )}

            {/* Row 2 Left (5 cols): Danmu Archive */}
            {renderCapCard(
              danmuCap,
              'lg:col-span-5',
              MessageSquare,
              'border-[var(--warn)]/25 bg-[var(--warn-soft)] text-[var(--warn)]',
              <div className="space-y-2.5 rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3.5">
                <div className="flex h-9 items-end gap-1 border-b border-[var(--border)] pb-1.5" aria-hidden="true">
                  {[28, 42, 65, 50, 88, 100, 74, 46, 58, 92, 68, 44, 78, 52].map((h, i) => (
                    <span
                      key={i}
                      className={`flex-1 rounded-t-sm ${
                        h >= 85
                          ? 'origin-bottom bg-[var(--brand)] transition-transform duration-300 group-hover:scale-y-110'
                          : h >= 60
                            ? 'origin-bottom bg-[var(--brand)]/55 transition-transform duration-300 group-hover:scale-y-110'
                            : 'bg-[var(--brand)]/25'
                      }`}
                      style={{
                        height: `${h}%`,
                        transitionDelay: h >= 60 ? `${i * 18}ms` : undefined,
                      }}
                    />
                  ))}
                </div>
                <div className="flex items-center justify-between gap-2">
                  <span className="font-mono text-[11px] font-medium text-[var(--fg)]">
                    {t.home.bento.danmuPulseLabel}
                  </span>
                  <div className="flex items-center gap-1 font-mono text-[10px] text-[var(--subtle)]">
                    <span className="rounded border border-[var(--border)] bg-[var(--surface)] px-1.5 py-0.5">
                      .xml
                    </span>
                    <span className="rounded border border-[var(--border)] bg-[var(--surface)] px-1.5 py-0.5">
                      .ass
                    </span>
                  </div>
                </div>
              </div>,
            )}

            {/* Row 2 Right (7 cols): DAG Post-Processing */}
            {renderCapCard(
              dagCap,
              'lg:col-span-7',
              GitBranch,
              'border-[var(--info)]/25 bg-[var(--info-soft)] text-[var(--info)]',
              <div className="flex flex-wrap items-center gap-1.5 rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3.5 font-mono text-[11px] sm:gap-2">
                {t.home.bento.dagNodes.map((node, idx) => {
                  const dotCls =
                    idx === 0 || idx === 3
                      ? 'bg-[var(--ok)]'
                      : idx === 1
                        ? 'bg-[var(--brand)]'
                        : 'bg-[var(--accent-cool)]';
                  return (
                    <div key={node} className="flex items-center gap-1.5 sm:gap-2">
                      <span className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5 text-[var(--fg)] shadow-2xs transition-colors duration-200 group-hover:border-[var(--border-strong)]">
                        <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${dotCls}`} aria-hidden="true" />
                        <span>{node}</span>
                      </span>
                      {idx < t.home.bento.dagNodes.length - 1 ? (
                        <span className="inline-flex items-center gap-1 text-[var(--brand)] transition-transform duration-200 group-hover:translate-x-0.5" aria-hidden="true">
                          <span className="h-px w-3 bg-[var(--border-strong)]" />
                          <span>→</span>
                        </span>
                      ) : null}
                    </div>
                  );
                })}
              </div>,
            )}

            {/* Row 3 Left (6 cols): Notifications */}
            {renderCapCard(
              notifyCap,
              'lg:col-span-6',
              Bell,
              'border-[var(--brand-line)] bg-[var(--brand-soft)] text-[var(--brand)]',
              <div className="space-y-2.5 rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3.5 font-mono text-[11px]">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[10.5px] font-medium tracking-wide text-[var(--subtle)]">
                    LIVE_START
                  </span>
                  <span className="rounded-md border border-[var(--ok)]/25 bg-[var(--ok-soft)] px-2 py-0.5 text-[10.5px] text-[var(--ok)]">
                    {t.home.bento.notifyLive}
                  </span>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {['Telegram', 'Discord', 'Gotify', 'Webhook'].map((ch, idx) => (
                    <span
                      key={ch}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2 py-1 text-[var(--fg)] transition-all duration-200 group-hover:-translate-y-0.5 group-hover:border-[var(--border-strong)]"
                      style={{ transitionDelay: `${idx * 35}ms` }}
                    >
                      <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--ok)]" aria-hidden="true" />
                      <span>{ch}</span>
                    </span>
                  ))}
                </div>
              </div>,
            )}

            {/* Row 3 Right (6 cols): Anywhere Deployment */}
            {renderCapCard(
              deployCap,
              'lg:col-span-6',
              Server,
              'border-[var(--border-strong)] bg-[var(--chrome)] text-[var(--fg)]',
              <div className="grid grid-cols-2 gap-1.5 rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3 font-mono text-[11px]">
                {t.home.bento.deployTags.map((tag, idx) => {
                  const dotClasses = [
                    'bg-[var(--brand)]',
                    'bg-[var(--info)]',
                    'bg-[var(--ok)]',
                    'bg-[var(--accent-cool)]',
                  ];
                  return (
                    <span
                      key={tag}
                      className="flex items-center gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5 text-[var(--fg)] transition-colors duration-200 group-hover:border-[var(--border-strong)]"
                    >
                      <span
                        className={`h-1.5 w-1.5 shrink-0 rounded-full ${dotClasses[idx % dotClasses.length]}`}
                        aria-hidden="true"
                      />
                      <span className="truncate">{tag}</span>
                    </span>
                  );
                })}
              </div>,
            )}
          </div>
          </Reveal>
        </div>
      </section>

      {/* Broadcast Signal Flow */}
      <section id="flow" className="scroll-mt-20 border-t border-[var(--border)] bg-[var(--chrome)]/45">
        <div className="mx-auto max-w-[1240px] px-4 py-16 sm:px-6 lg:py-20">
          <Reveal>
            <div className="mb-8 max-w-2xl">
              <span className="font-mono text-[11.5px] font-semibold uppercase tracking-widest text-[var(--brand)]">
                {t.home.sections.flow.eyebrow}
              </span>
              <h2 className="mt-2 text-2xl font-semibold tracking-tight text-[var(--fg)] sm:text-3xl">
                {t.home.sections.flow.title}
              </h2>
              <p className="mt-2 text-[14.5px] leading-relaxed text-[var(--muted)]">
                {t.home.sections.flow.subtitle}
              </p>
            </div>
            <AnimatedFlowDemo />
          </Reveal>
        </div>
      </section>

      {/* Supported Platforms */}
      <section id="platforms" className="scroll-mt-20 border-t border-[var(--border)] bg-[var(--bg)]">
        <div className="mx-auto max-w-[1240px] px-4 py-16 sm:px-6 lg:py-20">
          <Reveal>
            <div className="mb-8 max-w-2xl">
              <span className="font-mono text-[11.5px] font-semibold uppercase tracking-widest text-[var(--brand)]">
                {t.home.sections.platforms.eyebrow}
              </span>
              <h2 className="mt-2 text-2xl font-semibold tracking-tight text-[var(--fg)] sm:text-3xl">
                {t.home.sections.platforms.title}
              </h2>
              <p className="mt-2 text-[14.5px] leading-relaxed text-[var(--muted)]">
                {t.home.sections.platforms.subtitle}
              </p>
            </div>
            <PlatformMarquee />
          </Reveal>
        </div>
      </section>

      {/* Editions */}
      <section id="tiers" className="scroll-mt-20 border-t border-[var(--border)] bg-[var(--chrome)]/45">
        <div className="mx-auto max-w-[1240px] px-4 py-16 sm:px-6 lg:py-20">
          <Reveal>
            <div className="mx-auto mb-10 max-w-2xl text-center">
              <span className="font-mono text-[11.5px] font-semibold uppercase tracking-widest text-[var(--brand)]">
                {t.home.sections.tiers.eyebrow}
              </span>
              <h2 className="mt-2 text-2xl font-semibold tracking-tight text-[var(--fg)] sm:text-3xl">
                {t.home.sections.tiers.title}
              </h2>
              <p className="mt-2 text-[14.5px] leading-relaxed text-[var(--muted)]">
                {t.home.sections.tiers.subtitle}
              </p>
            </div>
            <TierComparison />
          </Reveal>
        </div>
      </section>

      {/* Bottom CTA */}
      <section className="border-t border-[var(--border)] bg-[var(--bg)]">
        <div className="mx-auto max-w-[1240px] px-4 py-16 sm:px-6">
          <Reveal>
            <HomeBottomCta />
          </Reveal>
        </div>
      </section>

      {/* Studio Footer */}
      <footer className="border-t border-[var(--border)] bg-[var(--bg)] pt-12 pb-8">
        <div className="mx-auto max-w-[1240px] px-4 sm:px-6">
          <div className="grid grid-cols-2 gap-8 md:grid-cols-12">
            {/* Column 1: Brand & License */}
            <div className="col-span-2 md:col-span-5">
              <Link
                to={localize('/')}
                onMouseEnter={() => void preloadRoute(localize('/'))}
                onFocus={() => void preloadRoute(localize('/'))}
                className="inline-flex items-center gap-2.5 text-[15px] font-semibold tracking-tight text-[var(--fg)] no-underline"
              >
                <img
                  src={withBaseUrl('/stream-rec-orange.svg')}
                  alt=""
                  width={22}
                  height={22}
                  className="h-5.5 w-5.5 rounded-md shadow-xs"
                />
                <span>{t.meta.siteName}</span>
              </Link>
              <p className="mt-2.5 max-w-xs text-[13px] leading-relaxed text-[var(--muted)]">
                {t.meta.tagline}
              </p>
              <span className="mt-4 inline-flex items-center rounded-md border border-[var(--border)] bg-[var(--surface)] px-2 py-0.5 font-mono text-[11px] text-[var(--subtle)]">
                {t.footer.license}
              </span>
            </div>

            {/* Column 2: Docs */}
            <div className="md:col-span-2">
              <h3 className="text-[12.5px] font-semibold text-[var(--fg)]">{t.footer.colDocs}</h3>
              <ul className="mt-3 space-y-2 text-[13px]">
                {[
                  { to: '/getting-started/', label: t.footer.quickStart },
                  { to: '/guides/', label: t.footer.guides },
                  { to: '/reference/', label: t.footer.reference },
                  { to: '/operations/', label: t.footer.operations },
                ].map((item) => {
                  const dest = localize(item.to);
                  return (
                    <li key={item.to}>
                      <Link
                        to={dest}
                        onMouseEnter={() => void preloadRoute(dest)}
                        onFocus={() => void preloadRoute(dest)}
                        className="text-[var(--muted)] no-underline transition-colors hover:text-[var(--fg)]"
                      >
                        {item.label}
                      </Link>
                    </li>
                  );
                })}
              </ul>
            </div>

            {/* Column 3: Resources */}
            <div className="md:col-span-2">
              <h3 className="text-[12.5px] font-semibold text-[var(--fg)]">{t.footer.colResources}</h3>
              <ul className="mt-3 space-y-2 text-[13px]">
                {[
                  { to: '/getting-started/installation', label: t.footer.installation },
                  { to: '/release-notes/', label: t.footer.releaseNotes },
                  { to: '/operations/data-governance', label: t.footer.privacy },
                ].map((item) => {
                  const dest = localize(item.to);
                  return (
                    <li key={item.to}>
                      <Link
                        to={dest}
                        onMouseEnter={() => void preloadRoute(dest)}
                        onFocus={() => void preloadRoute(dest)}
                        className="text-[var(--muted)] no-underline transition-colors hover:text-[var(--fg)]"
                      >
                        {item.label}
                      </Link>
                    </li>
                  );
                })}
                <li>
                  <a
                    href={withBaseUrl('/llms.txt')}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="font-mono text-[12px] text-[var(--subtle)] no-underline transition-colors hover:text-[var(--brand)]"
                  >
                    {t.footer.llms}
                  </a>
                </li>
              </ul>
            </div>

            {/* Column 4: Community */}
            <div className="col-span-2 md:col-span-3">
              <h3 className="text-[12.5px] font-semibold text-[var(--fg)]">{t.footer.colCommunity}</h3>
              <ul className="mt-3 space-y-2 text-[13px]">
                <li>
                  <a
                    href="https://github.com/hua0512/rust-srec"
                    target="_blank"
                    rel="noopener noreferrer"
                    className="text-[var(--muted)] no-underline transition-colors hover:text-[var(--fg)]"
                  >
                    {t.footer.github}
                  </a>
                </li>
                <li>
                  <a
                    href="https://github.com/hua0512/rust-srec/releases"
                    target="_blank"
                    rel="noopener noreferrer"
                    className="text-[var(--muted)] no-underline transition-colors hover:text-[var(--fg)]"
                  >
                    {t.footer.releases}
                  </a>
                </li>
                <li>
                  <a
                    href="https://github.com/hua0512/rust-srec/issues"
                    target="_blank"
                    rel="noopener noreferrer"
                    className="text-[var(--muted)] no-underline transition-colors hover:text-[var(--fg)]"
                  >
                    {t.footer.issues}
                  </a>
                </li>
                <li>
                  <Link
                    to={localize('/premium')}
                    onMouseEnter={() => void preloadRoute(localize('/premium'))}
                    onFocus={() => void preloadRoute(localize('/premium'))}
                    className="text-[var(--muted)] no-underline transition-colors hover:text-[var(--fg)]"
                  >
                    {t.footer.premium}
                  </Link>
                </li>
                <li>
                  <Link
                    to={localize('/donate')}
                    onMouseEnter={() => void preloadRoute(localize('/donate'))}
                    onFocus={() => void preloadRoute(localize('/donate'))}
                    className="text-[var(--muted)] no-underline transition-colors hover:text-[var(--fg)]"
                  >
                    {t.footer.donate}
                  </Link>
                </li>
              </ul>
            </div>
          </div>

          <div className="mt-10 flex flex-wrap items-center justify-between gap-3 border-t border-[var(--border)] pt-5 text-[12.5px] text-[var(--subtle)]">
            <span>{t.footer.copyright}</span>
            <span>{t.footer.license}</span>
          </div>
        </div>
      </footer>
    </div>
  );
}

export default HomePage;
