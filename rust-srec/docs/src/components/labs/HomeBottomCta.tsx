import { Link } from 'react-router';
import { ArrowRight } from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { preloadRoute } from '../../lib/preload';

export function HomeBottomCta() {
  const { t, localize } = useI18n();
  const cta = t.labs.bottomCta;

  const startHref = localize('/getting-started/');
  const dockerHref = localize('/getting-started/docker');
  const notesHref = localize('/release-notes/');

  return (
    <div className="not-prose rounded-2xl rs-cta-studio px-6 py-12 text-center sm:px-10 sm:py-16">
      <span className="font-mono text-[11.5px] font-semibold uppercase tracking-widest text-[var(--brand)]">
        {cta.eyebrow}
      </span>
      <h2 className="mt-2.5 text-2xl font-bold tracking-tight text-[var(--fg)] sm:text-4xl">
        {cta.title}
      </h2>
      <p className="mx-auto mt-3 max-w-xl text-[14.5px] leading-relaxed text-[var(--muted)]">
        {cta.subtitle}
      </p>

      <div className="mt-7 flex flex-wrap items-center justify-center gap-3">
        <Link
          to={startHref}
          onMouseEnter={() => void preloadRoute(startHref)}
          onFocus={() => void preloadRoute(startHref)}
          className="inline-flex items-center gap-2 rounded-xl bg-[var(--brand-bg)] px-5 py-2.5 text-[14px] font-semibold text-white no-underline shadow-[0_4px_14px_-4px_rgba(212,67,21,0.4)] transition-all duration-150 hover:bg-[var(--brand-hover)] active:scale-[0.98]"
        >
          <span>{cta.primary}</span>
          <ArrowRight className="h-4 w-4" aria-hidden="true" />
        </Link>

        <Link
          to={dockerHref}
          onMouseEnter={() => void preloadRoute(dockerHref)}
          onFocus={() => void preloadRoute(dockerHref)}
          className="inline-flex items-center rounded-xl border border-[var(--border-strong)] bg-[var(--surface)] px-4.5 py-2.5 text-[14px] font-semibold text-[var(--fg)] no-underline transition-all duration-150 hover:border-[var(--brand-line)] hover:text-[var(--brand)] active:scale-[0.98]"
        >
          {cta.secondary}
        </Link>

        <Link
          to={notesHref}
          onMouseEnter={() => void preloadRoute(notesHref)}
          onFocus={() => void preloadRoute(notesHref)}
          className="inline-flex items-center rounded-xl px-3.5 py-2.5 text-[14px] font-medium text-[var(--muted)] no-underline transition-all duration-150 hover:text-[var(--fg)] active:scale-[0.98]"
        >
          {cta.tertiary}
        </Link>
      </div>
    </div>
  );
}
