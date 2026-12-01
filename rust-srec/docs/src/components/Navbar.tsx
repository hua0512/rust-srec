import { useState } from 'react';
import { Link, useLocation } from 'react-router';
import { Globe, Menu, Moon, Search, Sun, X } from 'lucide-react';
import { GitHubIcon } from './Icons';
import {
  useI18n,
  localizePath,
  saveLocalePreference,
  stripLocale,
} from '../i18n/context';
import { LOCALES } from '../i18n/locales';
import {
  ROUTES_CONFIG,
  isKnownCanonicalSlug,
  pathnameToCanonicalSlug,
} from '../lib/docs';
import { preloadRoute } from '../lib/preload';
import { toggleThemeWithReveal } from '../lib/theme';

function withBaseUrl(href: string): string {
  const base = import.meta.env.BASE_URL || '/';
  if (base === '/' || !href.startsWith('/')) return href;
  return `${base.replace(/\/$/, '')}${href}`;
}

export function Navbar({ onOpenSearch }: { onOpenSearch: () => void }) {
  const { locale, t, localize } = useI18n();
  const location = useLocation();
  const [mobileOpen, setMobileOpen] = useState(false);

  const canonicalPath = stripLocale(location.pathname).split('#')[0] || '/';
  const isHome = canonicalPath === '/';
  const slug = pathnameToCanonicalSlug(location.pathname);
  const switchBasePath = isKnownCanonicalSlug(slug) ? canonicalPath : '/';
  const otherLocale = LOCALES.find((item) => item.code !== locale) ?? LOCALES[0];
  const switchLocaleHref = `${localizePath(switchBasePath, otherLocale.code)}${location.hash || ''}`;

  return (
    <header className="sticky top-0 z-40 h-14 w-full border-b border-[var(--border)] bg-[var(--bg)]/80 backdrop-blur-xl">
      <div
        className={`mx-auto flex h-full ${isHome ? 'max-w-[1240px]' : 'max-w-[1380px]'} items-center justify-between gap-4 px-4 sm:px-6`}
      >
        <Link
          to={localize('/')}
          onMouseEnter={() => void preloadRoute(localize('/'))}
          onFocus={() => void preloadRoute(localize('/'))}
          className="flex shrink-0 items-center gap-2.5 text-[15px] font-semibold tracking-tight text-[var(--fg)] no-underline"
        >
          <img
            src={withBaseUrl('/stream-rec-orange.svg')}
            alt=""
            width={24}
            height={24}
            className="h-6 w-6 rounded-md shadow-xs"
          />
          <span>{t.meta.siteName}</span>
        </Link>

        <nav aria-label="Primary navigation" className="hidden items-center gap-1 lg:flex">
          {ROUTES_CONFIG.navTabs.map((tab) => {
            const isActive = new RegExp(tab.activePattern).test(canonicalPath);
            const target = localize(tab.link);
            const label = tab.labels[locale] ?? tab.labels.en ?? tab.id;
            return (
              <Link
                key={tab.id}
                to={target}
                onMouseEnter={() => void preloadRoute(target)}
                onFocus={() => void preloadRoute(target)}
                className={`rounded-lg px-2.5 py-1.5 text-[13.5px] font-medium whitespace-nowrap no-underline transition-colors ${
                  isActive
                    ? 'bg-[var(--brand-soft)] text-[var(--brand)]'
                    : 'text-[var(--muted)] hover:bg-[var(--chrome)]/75 hover:text-[var(--fg)]'
                }`}
              >
                {label}
              </Link>
            );
          })}
        </nav>

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            onClick={onOpenSearch}
            aria-label={t.nav.searchButton}
            className="inline-flex h-8 cursor-pointer items-center gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)]/85 px-2.5 text-[13px] text-[var(--muted)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg)] sm:w-44 md:w-52"
          >
            <Search className="h-3.5 w-3.5 shrink-0 text-[var(--subtle)]" aria-hidden="true" />
            <span className="hidden flex-1 text-left sm:inline">{t.nav.searchPlaceholder}</span>
            <kbd className="hidden rounded border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 font-mono text-[10px] font-medium text-[var(--subtle)] sm:inline">
              Ctrl K
            </kbd>
          </button>

          <span
            aria-hidden="true"
            className="mx-1.5 hidden h-4 w-px bg-[var(--border)] sm:block"
          />

          <Link
            to={switchLocaleHref}
            onClick={(e) => {
              if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && e.button === 0) {
                saveLocalePreference(otherLocale.code);
              }
            }}
            onMouseEnter={() => void preloadRoute(switchLocaleHref)}
            onFocus={() => void preloadRoute(switchLocaleHref)}
            aria-label={t.nav.languageLabel}
            className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg px-2 font-mono text-[12px] font-medium text-[var(--muted)] no-underline transition-colors hover:bg-[var(--chrome)]/75 hover:text-[var(--fg)]"
          >
            <Globe className="h-3.5 w-3.5 text-[var(--subtle)]" aria-hidden="true" />
            <span>{otherLocale.shortLabel}</span>
          </Link>

          <button
            type="button"
            onClick={(e) => toggleThemeWithReveal(e.currentTarget)}
            aria-label={t.nav.toggleTheme}
            className="inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg text-[var(--muted)] transition-colors hover:bg-[var(--chrome)]/75 hover:text-[var(--fg)]"
          >
            <span className="theme-icon-sun" aria-hidden="true">
              <Sun className="h-4 w-4" />
            </span>
            <span className="theme-icon-moon" aria-hidden="true">
              <Moon className="h-4 w-4" />
            </span>
          </button>

          <a
            href="https://github.com/hua0512/rust-srec"
            target="_blank"
            rel="noopener noreferrer"
            aria-label={t.nav.githubLabel}
            className="hidden h-8 w-8 items-center justify-center rounded-lg text-[var(--muted)] transition-colors hover:bg-[var(--chrome)]/75 hover:text-[var(--fg)] sm:inline-flex"
          >
            <GitHubIcon className="h-4 w-4" />
          </a>

          <button
            type="button"
            onClick={() => setMobileOpen((prev) => !prev)}
            aria-label={mobileOpen ? t.nav.closeMenuLabel : t.nav.menuLabel}
            aria-expanded={mobileOpen}
            className="inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg text-[var(--fg)] transition-colors hover:bg-[var(--chrome)]/75 lg:hidden"
          >
            {mobileOpen ? <X className="h-4 w-4" /> : <Menu className="h-4 w-4" />}
          </button>
        </div>
      </div>

      {mobileOpen ? (
        <div className="border-b border-[var(--border)] bg-[var(--bg)]/95 px-4 py-3 shadow-lg backdrop-blur-xl lg:hidden">
          <nav aria-label="Mobile primary navigation" className="grid grid-cols-2 gap-1.5">
            {ROUTES_CONFIG.navTabs.map((tab) => {
              const isActive = new RegExp(tab.activePattern).test(canonicalPath);
              const target = localize(tab.link);
              const label = tab.labels[locale] ?? tab.labels.en ?? tab.id;
              return (
                <Link
                  key={tab.id}
                  to={target}
                  onClick={() => setMobileOpen(false)}
                  onMouseEnter={() => void preloadRoute(target)}
                  className={`rounded-lg px-3 py-2 text-[13.5px] font-medium no-underline ${
                    isActive
                      ? 'bg-[var(--brand-soft)] text-[var(--brand)]'
                      : 'bg-[var(--surface)] text-[var(--fg)]'
                  }`}
                >
                  {label}
                </Link>
              );
            })}
          </nav>
        </div>
      ) : null}
    </header>
  );
}
