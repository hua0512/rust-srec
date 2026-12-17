import { Link } from 'react-router';
import {
  ArrowRight,
  Check,
  Cloud,
  Heart,
  ShieldCheck,
  Sparkles,
  Zap,
} from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { preloadRoute } from '../../lib/preload';

export function TierComparison() {
  const { t, localize } = useI18n();
  const tiers = t.labs.tiers;
  const communityHref = localize('/getting-started/');
  const premiumHref = localize('/premium');

  return (
    <div className="not-prose mx-auto grid max-w-[1040px] grid-cols-1 gap-6 md:grid-cols-2">
      {/* Community */}
      <article className="flex flex-col justify-between rounded-2xl rs-tier-community p-7 sm:p-8">
        <div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="inline-flex items-center rounded-full bg-[var(--brand-soft)] px-3 py-1 text-[12px] font-semibold text-[var(--brand)]">
              {tiers.communityBadge}
            </span>
            <span className="font-mono text-[12px] text-[var(--subtle)]">
              {tiers.communityLicense}
            </span>
          </div>

          <h3 className="mt-5 text-[24px] font-bold tracking-[-0.025em] text-[var(--fg)]">
            {tiers.communityName}
          </h3>
          <p className="mt-2 text-[14.5px] leading-relaxed text-[var(--muted)]">
            {tiers.communityDesc}
          </p>

          <ul className="mt-6 space-y-3">
            {tiers.communityFeatures.map((feat) => (
              <li
                key={feat}
                className="flex items-start gap-3 text-[14px] leading-[1.55] text-[var(--fg)]"
              >
                <span
                  className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-[var(--brand-soft)] text-[var(--brand)]"
                  aria-hidden="true"
                >
                  <Check className="h-3 w-3 stroke-[2.5]" />
                </span>
                <span>{feat}</span>
              </li>
            ))}
          </ul>
        </div>

        <div className="mt-8">
          <Link
            to={communityHref}
            onMouseEnter={() => void preloadRoute(communityHref)}
            onFocus={() => void preloadRoute(communityHref)}
            className="group inline-flex w-full items-center justify-center gap-2 rounded-xl bg-[var(--brand-bg)] px-5 py-3 text-[14.5px] font-semibold text-white no-underline shadow-[0_2px_6px_rgba(212,67,21,0.22)] transition-all duration-150 hover:bg-[var(--brand-hover)] active:scale-[0.98]"
          >
            <span>{tiers.communityCta}</span>
            <ArrowRight
              className="h-4 w-4 transition-transform group-hover:translate-x-0.5"
              aria-hidden="true"
            />
          </Link>
        </div>
      </article>

      {/* Premium */}
      <article className="flex flex-col justify-between rounded-2xl rs-tier-premium p-7 sm:p-8">
        <div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="inline-flex items-center gap-2 rounded-full border border-[var(--accent-cool-line)] bg-[var(--surface)]/85 px-3 py-1 text-[12px] font-semibold text-[var(--accent-cool)]">
              <span
                className="h-1.5 w-1.5 rounded-full bg-[var(--accent-cool)]"
                aria-hidden="true"
              />
              <span>{tiers.premiumBadge}</span>
            </span>
            <span className="font-mono text-[12px] text-[var(--subtle)]">
              {tiers.premiumStatus}
            </span>
          </div>

          <h3 className="mt-5 text-[24px] font-bold tracking-[-0.025em] text-[var(--fg)]">
            {tiers.premiumName}
          </h3>
          <p className="mt-2 text-[14.5px] leading-relaxed text-[var(--muted)]">
            {tiers.premiumDesc}
          </p>

          <p className="mt-6 text-[13.5px] font-semibold text-[var(--fg)]">
            {tiers.premiumSublabel}
          </p>

          <ul className="mt-3.5 space-y-3">
            {tiers.premiumFeatures.map((feat, idx) => (
              <li key={feat} className="flex items-start gap-3">
                <span
                  className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-[var(--accent-cool-soft)] text-[var(--accent-cool)]"
                  aria-hidden="true"
                >
                  {idx === 0 ? (
                    <Zap className="h-3 w-3" />
                  ) : idx === 1 ? (
                    <Cloud className="h-3 w-3" />
                  ) : (
                    <Sparkles className="h-3 w-3" />
                  )}
                </span>
                <span className="text-[14px] leading-[1.55] text-[var(--fg)]">{feat}</span>
              </li>
            ))}
          </ul>

          <div className="mt-6 rounded-xl border border-[var(--accent-cool-line)] bg-[var(--surface)]/80 p-4">
            <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--fg)]">
              <Heart className="h-3.5 w-3.5 shrink-0 text-[var(--accent-cool)]" aria-hidden="true" />
              <span>{tiers.premiumAccessTitle}</span>
            </div>
            <p className="mt-1.5 text-[13px] leading-relaxed text-[var(--muted)]">
              {tiers.premiumAccessDesc}
            </p>
          </div>
        </div>

        <div className="mt-6 space-y-4">
          <div className="rounded-xl border border-[var(--border)] bg-[var(--surface)]/85 px-4 py-3.5">
            <div className="flex items-start gap-2.5">
              <ShieldCheck
                className="mt-0.5 h-4 w-4 shrink-0 text-[var(--brand)]"
                aria-hidden="true"
              />
              <p className="text-[13px] leading-relaxed text-[var(--muted)]">
                <strong className="font-semibold text-[var(--fg)]">{tiers.guaranteeTitle}</strong>
                <span>{tiers.premiumGuarantee}</span>
              </p>
            </div>
          </div>

          <Link
            to={premiumHref}
            onMouseEnter={() => void preloadRoute(premiumHref)}
            onFocus={() => void preloadRoute(premiumHref)}
            className="group inline-flex w-full items-center justify-center gap-2 rounded-xl border border-[var(--accent-cool-line)] bg-[var(--surface)] px-5 py-3 text-[14px] font-semibold text-[var(--fg)] no-underline transition-all duration-150 hover:border-[var(--accent-cool)] hover:text-[var(--accent-cool)] active:scale-[0.98]"
          >
            <Sparkles className="h-4 w-4 text-[var(--accent-cool)]" aria-hidden="true" />
            <span>{tiers.premiumCta}</span>
            <ArrowRight
              className="h-4 w-4 text-[var(--subtle)] transition-transform group-hover:translate-x-0.5 group-hover:text-[var(--accent-cool)]"
              aria-hidden="true"
            />
          </Link>
        </div>
      </article>
    </div>
  );
}
