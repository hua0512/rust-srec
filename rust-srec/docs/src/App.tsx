import {
  lazy,
  Suspense,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { Route, Routes, useLocation } from 'react-router';
import {
  I18nContext,
  detectLocaleFromPath,
  getLoadedDictionary,
  localizePath,
  stripBasePath,
} from './i18n/context';
import { getLocaleConfig } from './i18n/locales';
import type { SiteDictionary } from './i18n/types';
import { Navbar } from './components/Navbar';
import { pathnameToCanonicalSlug, resolveDocEntry } from './lib/docs';
import {
  getCachedDocsLayout,
  getCachedHomePage,
  preloadRoute,
  registerShellPreloaders,
} from './lib/preload';
import { ErrorBoundary } from './components/ErrorBoundary';

const homeImport = () => import('./pages/HomePage');
const docsLayoutImport = () => import('./layouts/DocsLayout');

registerShellPreloaders({
  home: homeImport,
  docsLayout: docsLayoutImport,
});

const LazyHomePage = lazy(homeImport);
const LazyDocsLayout = lazy(docsLayoutImport);
const LazyCommandPalette = lazy(() => import('./components/CommandPalette'));

function joinSiteTitle(pageTitle: string, separator: string, siteName: string): string {
  const cleanSep = /[，。！？、：；]$/.test(pageTitle)
    ? separator.trimStart()
    : separator;
  return `${pageTitle}${cleanSep}${siteName}`;
}

export interface PageMeta {
  title: string;
  description: string;
  locale: string;
  langAttr: string;
  canonicalPath: string;
  isHome: boolean;
  is404: boolean;
}

export function resolvePageMeta(
  rawPathname: string,
  fallbackDict?: SiteDictionary,
): PageMeta {
  const clean = stripBasePath(rawPathname);
  const locale = detectLocaleFromPath(clean);
  const localeConfig = getLocaleConfig(locale);
  const t = getLoadedDictionary(locale) ?? fallbackDict;
  const slug = pathnameToCanonicalSlug(clean);

  const siteName = t?.meta.siteName ?? 'Rust-Srec';
  const tagline =
    t?.meta.tagline ?? 'Automatic Livestream Recorder & Post-Processing Suite';
  const titleSep = t?.meta.titleSeparator ?? ' · ';

  if (!slug) {
    return {
      title: joinSiteTitle(siteName, titleSep, tagline),
      description: t?.home.heroSubtitle ?? tagline,
      locale,
      langAttr: localeConfig.langAttr,
      canonicalPath: '/',
      isHome: true,
      is404: false,
    };
  }

  const { entry } = resolveDocEntry(slug, locale);
  if (!entry) {
    return {
      title: joinSiteTitle(
        t?.docs.notFoundTitle ?? 'Page not found',
        titleSep,
        siteName,
      ),
      description: t?.docs.notFoundDesc ?? tagline,
      locale,
      langAttr: localeConfig.langAttr,
      canonicalPath: '/',
      isHome: false,
      is404: true,
    };
  }

  return {
    title: joinSiteTitle(entry.title, titleSep, siteName),
    description: entry.description || tagline,
    locale,
    langAttr: localeConfig.langAttr,
    canonicalPath: entry.canonicalPath,
    isHome: false,
    is404: false,
  };
}

function RouteView() {
  const location = useLocation();
  const slug = pathnameToCanonicalSlug(location.pathname);

  if (!slug) {
    const CachedHome = getCachedHomePage();
    if (CachedHome) return <CachedHome />;
    return (
      <Suspense fallback={<div className="min-h-screen bg-[var(--bg)]" />}>
        <LazyHomePage />
      </Suspense>
    );
  }

  const CachedDocs = getCachedDocsLayout();
  if (CachedDocs) return <CachedDocs />;
  return (
    <Suspense fallback={<div className="min-h-screen bg-[var(--bg)]" />}>
      <LazyDocsLayout />
    </Suspense>
  );
}

export function App() {
  const location = useLocation();
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchMounted, setSearchMounted] = useState(false);
  const [, setHydrationEpoch] = useState(0);
  const lastDictRef = useRef<SiteDictionary | null>(null);

  const locale = detectLocaleFromPath(location.pathname);
  const localeConfig = getLocaleConfig(locale);
  const activeDict = getLoadedDictionary(locale) ?? lastDictRef.current;
  if (activeDict) {
    lastDictRef.current = activeDict;
  }

  useEffect(() => {
    void preloadRoute(location.pathname).then(() => {
      setHydrationEpoch((n) => n + 1);
    });
  }, [location.pathname, locale]);

  const i18nValue = useMemo(() => {
    if (!activeDict) return null;
    return {
      locale,
      localeConfig,
      t: activeDict,
      localize: (canonicalPath: string) => localizePath(canonicalPath, locale),
    };
  }, [locale, localeConfig, activeDict]);

  const pageMeta = resolvePageMeta(location.pathname, activeDict ?? undefined);

  useEffect(() => {
    document.documentElement.lang = pageMeta.langAttr;
    document.title = pageMeta.title;
  }, [pageMeta.langAttr, pageMeta.title]);

  useEffect(() => {
    if (!location.hash && typeof window !== 'undefined') {
      window.scrollTo(0, 0);
    }
  }, [location.pathname, location.hash]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setSearchMounted(true);
        setSearchOpen((prev) => !prev);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  if (!i18nValue) {
    return <div className="min-h-screen bg-[var(--bg)]" />;
  }

  const handleOpenSearch = () => {
    setSearchMounted(true);
    setSearchOpen(true);
  };

  return (
    <I18nContext.Provider value={i18nValue}>
      <div className="min-h-screen bg-[var(--bg)] text-[var(--fg)]">
        <Navbar onOpenSearch={handleOpenSearch} />
        <ErrorBoundary>
          <Routes>
            <Route path="*" element={<RouteView />} />
          </Routes>
        </ErrorBoundary>
        {searchMounted ? (
          <Suspense fallback={null}>
            <LazyCommandPalette
              open={searchOpen}
              onClose={() => setSearchOpen(false)}
            />
          </Suspense>
        ) : null}
      </div>
    </I18nContext.Provider>
  );
}
