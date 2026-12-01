import { useEffect, useRef, useState, type ComponentType } from 'react';
import { Link, useLocation } from 'react-router';
import {
  AlertCircle,
  ArrowLeft,
  ArrowRight,
  BookOpen,
  Check,
  ChevronRight,
  Code2,
  Compass,
  Copy,
  Edit3,
  FileText,
  History,
  List,
  Rocket,
  Server,
  X,
} from 'lucide-react';
import { useI18n } from '../i18n/context';
import { DEFAULT_LOCALE } from '../i18n/locales';
import {
  ROUTES_CONFIG,
  findSectionForCanonicalPath,
  getCachedDocComponent,
  getPrevNextLinks,
  loadDocComponent,
  pathnameToCanonicalSlug,
  resolveDocEntry,
  type NavItemConfig,
  type NavSectionConfig,
} from '../lib/docs';
import { preloadRoute } from '../lib/preload';
import { ErrorBoundary } from '../components/ErrorBoundary';
import { baseMdxComponents } from '../components/mdx/MdxPrimitives';
import { getCachedLabsForSlug, loadLabsForSlug } from '../components/labs/registry';

function withBaseUrl(path: string): string {
  const base = import.meta.env.BASE_URL || '/';
  return base === '/'
    ? `/${path.replace(/^\//, '')}`
    : `${base.replace(/\/$/, '')}/${path.replace(/^\//, '')}`;
}

function sectionContainsPath(
  section: NavSectionConfig,
  canonicalPath: string,
): boolean {
  if (section.link === canonicalPath) return true;
  const visit = (items: NavItemConfig[]): boolean => {
    for (const item of items) {
      if (item.link === canonicalPath) return true;
      if (item.items && visit(item.items)) return true;
    }
    return false;
  };
  return visit(section.items);
}

function itemContainsPath(item: NavItemConfig, canonicalPath: string): boolean {
  if (item.link === canonicalPath) return true;
  if (!item.items) return false;
  return item.items.some((child) => itemContainsPath(child, canonicalPath));
}

const SECTION_ICONS: Record<
  string,
  ComponentType<{ className?: string; 'aria-hidden'?: boolean }>
> = {
  'getting-started': Rocket,
  guides: Compass,
  reference: BookOpen,
  operations: Server,
  development: Code2,
  'release-notes': History,
};

export function DocsLayout() {
  const { locale, t, localize } = useI18n();
  const location = useLocation();
  const canonicalSlug = pathnameToCanonicalSlug(location.pathname);
  const { entry, resolvedLocale, isFallback } = resolveDocEntry(
    canonicalSlug,
    locale,
  );
  const canonicalPath = entry?.canonicalPath ?? `/${canonicalSlug}`;

  const [sidebarDrawerOpen, setSidebarDrawerOpen] = useState(false);
  const [tocOpenMobile, setTocOpenMobile] = useState(false);
  const [activeHeading, setActiveHeading] = useState('');
  const [copiedMd, setCopiedMd] = useState(false);

  const [MdxContent, setMdxContent] = useState<ComponentType<any> | null>(() =>
    entry ? getCachedDocComponent(resolvedLocale, entry.slug) : null,
  );
  const [labs, setLabs] = useState<Record<string, ComponentType<any>>>(() =>
    entry ? getCachedLabsForSlug(entry.slug) : {},
  );

  // Collapsible sections / nested groups state (focused on active section by default)
  const [openGroups, setOpenGroups] = useState<Record<string, boolean>>(() => {
    const initial: Record<string, boolean> = {};
    for (const sec of ROUTES_CONFIG.navSections) {
      initial[`sec:${sec.id}`] = sectionContainsPath(sec, canonicalPath);
      for (const item of sec.items) {
        if (item.id && item.items) {
          initial[`grp:${item.id}`] = itemContainsPath(item, canonicalPath);
        }
      }
    }
    return initial;
  });
  const prevSectionIdRef = useRef<string | null>(
    findSectionForCanonicalPath(canonicalPath)?.id ?? null,
  );

  // Auto-expand section/group containing the active route & load MDX module
  useEffect(() => {
    setSidebarDrawerOpen(false);
    setTocOpenMobile(false);

    const currentSectionId = findSectionForCanonicalPath(canonicalPath)?.id ?? null;
    if (currentSectionId !== prevSectionIdRef.current) {
      prevSectionIdRef.current = currentSectionId;
      const focused: Record<string, boolean> = {};
      for (const sec of ROUTES_CONFIG.navSections) {
        focused[`sec:${sec.id}`] = sectionContainsPath(sec, canonicalPath);
        for (const item of sec.items) {
          if (item.id && item.items) {
            focused[`grp:${item.id}`] = itemContainsPath(item, canonicalPath);
          }
        }
      }
      setOpenGroups(focused);
    } else {
      setOpenGroups((prev) => {
        const next = { ...prev };
        for (const sec of ROUTES_CONFIG.navSections) {
          if (sectionContainsPath(sec, canonicalPath)) {
            next[`sec:${sec.id}`] = true;
            for (const item of sec.items) {
              if (item.id && item.items && itemContainsPath(item, canonicalPath)) {
                next[`grp:${item.id}`] = true;
              }
            }
          }
        }
        return next;
      });
    }

    if (!entry) {
      setMdxContent(null);
      setLabs({});
      return;
    }

    let cancelled = false;
    const cached = getCachedDocComponent(resolvedLocale, entry.slug);
    const cachedLabs = getCachedLabsForSlug(entry.slug);
    if (cached) {
      setMdxContent(() => cached);
      setLabs(cachedLabs);
    }

    void Promise.all([
      loadDocComponent(resolvedLocale, entry.slug),
      loadLabsForSlug(entry.slug),
    ]).then(([comp, loadedLabs]) => {
      if (cancelled) return;
      setMdxContent(() => comp);
      setLabs(loadedLabs);
    });

    return () => {
      cancelled = true;
    };
  }, [entry?.slug, resolvedLocale, canonicalPath]);

  // Scroll to hash if present when MDX renders
  useEffect(() => {
    if (!MdxContent || typeof window === 'undefined') return;
    const rawHash = location.hash?.slice(1);
    if (!rawHash) return;
    const decoded = decodeURIComponent(rawHash);
    const target =
      document.getElementById(decoded) ?? document.getElementById(rawHash);
    if (target) {
      target.scrollIntoView();
    }
  }, [MdxContent, location.hash, canonicalPath]);

  // TOC IntersectionObserver scroll-spy
  useEffect(() => {
    if (!entry || entry.headings.length === 0 || typeof IntersectionObserver === 'undefined') {
      setActiveHeading('');
      return;
    }

    const elements = entry.headings
      .map((h) => document.getElementById(h.slug))
      .filter((el): el is HTMLElement => Boolean(el));

    if (elements.length === 0) return;

    const observer = new IntersectionObserver(
      (entries) => {
        const visible = entries
          .filter((e) => e.isIntersecting)
          .sort((a, b) => a.boundingClientRect.top - b.boundingClientRect.top);
        if (visible[0]?.target.id) {
          setActiveHeading(visible[0].target.id);
        }
      },
      { rootMargin: '-80px 0px -65% 0px', threshold: 0 },
    );

    for (const el of elements) observer.observe(el);
    return () => observer.disconnect();
  }, [entry, MdxContent]);

  const handleCopyMarkdown = async () => {
    if (!entry) return;
    try {
      const rawUrl = withBaseUrl(`raw/${resolvedLocale}/${entry.slug}.md`);
      const res = await fetch(rawUrl);
      if (!res.ok) return;
      const md = await res.text();
      await navigator.clipboard.writeText(md);
      setCopiedMd(true);
      window.setTimeout(() => setCopiedMd(false), 1800);
    } catch {
      // ignore clipboard failures
    }
  };

  const toggleGroup = (key: string) => {
    setOpenGroups((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const renderNavItem = (item: NavItemConfig) => {
    const label = item.labels[locale] ?? item.labels[DEFAULT_LOCALE] ?? item.link ?? '';
    if (item.items && item.id) {
      const grpKey = `grp:${item.id}`;
      const isOpen = Boolean(openGroups[grpKey]);
      const groupIsActive = itemContainsPath(item, canonicalPath);
      return (
        <div key={item.id} className="mt-1">
          <button
            type="button"
            onClick={() => toggleGroup(grpKey)}
            aria-expanded={isOpen}
            className={`-ml-px flex w-full cursor-pointer items-center justify-between gap-2 rounded-r-lg border-l-2 border-transparent py-1.5 pl-3.5 pr-2 text-left text-[12.5px] transition-colors ${
              groupIsActive
                ? 'font-semibold text-[var(--fg)]'
                : 'font-medium text-[var(--subtle)] hover:border-[var(--border-strong)] hover:bg-[var(--chrome)]/45 hover:text-[var(--fg)]'
            }`}
          >
            <span className="inline-flex min-w-0 items-center gap-1.5">
              {groupIsActive ? (
                <span
                  aria-hidden="true"
                  className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--brand)]"
                />
              ) : null}
              <span className="truncate">{label}</span>
            </span>
            <span className="inline-flex shrink-0 items-center gap-1.5">
              {item.items.length > 0 ? (
                <span className="rounded-full bg-[var(--chrome)]/75 px-1.5 py-0.5 font-mono text-[10px] font-medium text-[var(--subtle)] tabular-nums">
                  {item.items.length}
                </span>
              ) : null}
              <ChevronRight
                className={`h-3 w-3 text-[var(--subtle)] transition-transform duration-200 ${
                  isOpen ? 'rotate-90' : ''
                }`}
                aria-hidden="true"
              />
            </span>
          </button>
          <div
            className={`rs-sidebar-collapse grid ${
              isOpen ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0'
            }`}
          >
            <div className="overflow-hidden" inert={!isOpen || undefined}>
              <div className="mt-0.5 ml-3.5 space-y-0.5 border-l border-[var(--border)] py-0.5">
                {item.items.map(renderNavItem)}
              </div>
            </div>
          </div>
        </div>
      );
    }

    if (!item.link) return null;
    const isActive = item.link === canonicalPath;
    const dest = localize(item.link);
    return (
      <Link
        key={item.link}
        to={dest}
        aria-current={isActive ? 'page' : undefined}
        onMouseEnter={() => void preloadRoute(dest)}
        onFocus={() => void preloadRoute(dest)}
        className={`-ml-px block rounded-r-lg border-l-2 py-1.5 pl-3.5 pr-2.5 text-[13px] leading-snug no-underline transition-colors duration-150 ${
          isActive
            ? 'border-[var(--brand)] bg-linear-to-r from-[var(--brand-soft)] to-transparent font-semibold text-[var(--brand)]'
            : 'border-transparent text-[var(--muted)] hover:border-[var(--border-strong)] hover:bg-[var(--chrome)]/45 hover:text-[var(--fg)]'
        }`}
      >
        {label}
      </Link>
    );
  };

  const renderSidebarTree = () => (
    <nav aria-label="Documentation sidebar" className="space-y-1 pb-8">
      {ROUTES_CONFIG.navSections.map((sec, secIdx) => {
        const secKey = `sec:${sec.id}`;
        const isOpen = Boolean(openGroups[secKey]);
        const isActiveSection = sectionContainsPath(sec, canonicalPath);
        const secLabel = sec.labels[locale] ?? sec.labels[DEFAULT_LOCALE] ?? sec.id;
        const SectionIcon = SECTION_ICONS[sec.id] ?? FileText;
        const iconBadge = (
          <span
            className={`inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-lg transition-colors ${
              isActiveSection
                ? 'bg-[var(--brand-soft)] text-[var(--brand)] ring-1 ring-[var(--brand-line)]/50'
                : 'bg-[var(--chrome)]/75 text-[var(--subtle)] group-hover/sec:bg-[var(--chrome)] group-hover/sec:text-[var(--fg)]'
            }`}
          >
            <SectionIcon className="h-3.5 w-3.5" aria-hidden={true} />
          </span>
        );
        const countPill =
          !isOpen && sec.items.length > 0 ? (
            <span className="rounded-full bg-[var(--chrome)]/80 px-1.5 py-0.5 font-mono text-[10px] font-medium text-[var(--subtle)] tabular-nums">
              {sec.items.length}
            </span>
          ) : null;
        const chevron = (
          <ChevronRight
            className={`h-3.5 w-3.5 transition-transform duration-200 ${
              isOpen ? 'rotate-90' : ''
            }`}
            aria-hidden="true"
          />
        );

        return (
          <div
            key={sec.id}
            className={secIdx > 0 ? 'border-t border-[var(--border)]/65 pt-1.5' : ''}
          >
            {sec.link ? (
              <div className="group/sec flex items-center gap-1 rounded-xl p-1 transition-colors hover:bg-[var(--chrome)]/45">
                <Link
                  to={localize(sec.link)}
                  onMouseEnter={() => void preloadRoute(localize(sec.link!))}
                  onFocus={() => void preloadRoute(localize(sec.link!))}
                  className={`flex min-w-0 flex-1 items-center gap-2.5 rounded-lg px-1 py-0.5 text-[13px] tracking-tight no-underline transition-colors ${
                    sec.link === canonicalPath
                      ? 'font-semibold text-[var(--brand)]'
                      : isActiveSection
                        ? 'font-semibold text-[var(--fg)]'
                        : 'font-medium text-[var(--muted)] group-hover/sec:text-[var(--fg)]'
                  }`}
                >
                  {iconBadge}
                  <span className="truncate">{secLabel}</span>
                </Link>
                <button
                  type="button"
                  onClick={() => toggleGroup(secKey)}
                  aria-label={secLabel}
                  aria-expanded={isOpen}
                  className="inline-flex h-6 shrink-0 cursor-pointer items-center justify-center gap-1.5 rounded-lg px-1.5 text-[var(--subtle)] transition-colors hover:bg-[var(--chrome)] hover:text-[var(--fg)]"
                >
                  {countPill}
                  {chevron}
                </button>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => toggleGroup(secKey)}
                aria-expanded={isOpen}
                className="group/sec flex w-full cursor-pointer items-center justify-between gap-2 rounded-xl px-2 py-1.5 text-left transition-colors hover:bg-[var(--chrome)]/45"
              >
                <span className="inline-flex min-w-0 items-center gap-2.5">
                  {iconBadge}
                  <span
                    className={`truncate text-[13px] tracking-tight ${
                      isActiveSection
                        ? 'font-semibold text-[var(--fg)]'
                        : 'font-medium text-[var(--muted)] group-hover/sec:text-[var(--fg)]'
                    }`}
                  >
                    {secLabel}
                  </span>
                </span>
                <span className="inline-flex shrink-0 items-center gap-1.5 text-[var(--subtle)]">
                  {countPill}
                  {chevron}
                </span>
              </button>
            )}

            <div
              className={`rs-sidebar-collapse grid ${
                isOpen ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0'
              }`}
            >
              <div className="overflow-hidden" inert={!isOpen || undefined}>
                <div className="mt-1 mb-1.5 ml-[19px] space-y-0.5 border-l border-[var(--border)] py-0.5">
                  {sec.items.map(renderNavItem)}
                </div>
              </div>
            </div>
          </div>
        );
      })}
    </nav>
  );

  // 404 fallback when slug doesn't match any doc
  if (!entry) {
    return (
      <div className="mx-auto flex max-w-2xl flex-col items-center px-4 py-24 text-center">
        <span className="font-mono text-xs font-semibold uppercase tracking-widest text-[var(--brand)]">
          404
        </span>
        <h1 className="mt-2 text-3xl font-semibold tracking-tight text-[var(--fg)]">
          {t.docs.notFoundTitle}
        </h1>
        <p className="mt-3 text-[15px] text-[var(--muted)]">{t.docs.notFoundDesc}</p>
        <Link
          to={localize('/')}
          className="mt-6 inline-flex items-center gap-2 rounded-xl bg-[var(--brand-bg)] px-4 py-2 text-sm font-semibold text-white no-underline hover:bg-[var(--brand-hover)]"
        >
          <ArrowLeft className="h-4 w-4" aria-hidden="true" />
          <span>{t.docs.notFoundCta}</span>
        </Link>
      </div>
    );
  }

  const activeSection = findSectionForCanonicalPath(canonicalPath);
  const { prev, next } = getPrevNextLinks(canonicalPath, locale);
  const editUrl = `https://github.com/hua0512/rust-srec/edit/main/rust-srec/docs/${entry.sourceRelPath}`;

  return (
    <div className="mx-auto max-w-[1380px] px-4 sm:px-6">
      {/* Mobile Sidebar + TOC Bar */}
      <div className="flex items-center justify-between gap-2 border-b border-[var(--border)] py-2.5 lg:hidden">
        <button
          type="button"
          onClick={() => setSidebarDrawerOpen(true)}
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-[12.5px] font-medium text-[var(--fg)]"
        >
          <List className="h-3.5 w-3.5 text-[var(--brand)]" aria-hidden="true" />
          <span>
            {activeSection
              ? activeSection.labels[locale] ?? activeSection.labels.en
              : entry.section}
          </span>
        </button>

        {entry.headings.length > 0 ? (
          <button
            type="button"
            onClick={() => setTocOpenMobile((v) => !v)}
            className="inline-flex cursor-pointer items-center gap-1 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-[12.5px] font-medium text-[var(--muted)]"
          >
            <span>{t.docs.onThisPage}</span>
            <ChevronRight
              className={`h-3.5 w-3.5 transition-transform ${
                tocOpenMobile ? 'rotate-90' : ''
              }`}
            />
          </button>
        ) : null}
      </div>

      {/* Mobile Collapsible TOC */}
      {tocOpenMobile && entry.headings.length > 0 ? (
        <div className="rs-panel-in border-b border-[var(--border)] bg-[var(--surface)] px-3 py-3 lg:hidden">
          <ul className="space-y-1.5 text-[13px]">
            {entry.headings.map((h) => (
              <li key={h.slug} className={h.depth === 3 ? 'pl-3' : ''}>
                <a
                  href={`#${h.slug}`}
                  onClick={() => setTocOpenMobile(false)}
                  className="text-[var(--muted)] no-underline hover:text-[var(--brand)]"
                >
                  {h.text}
                </a>
              </li>
            ))}
          </ul>
        </div>
      ) : null}

      {/* Mobile Sidebar Drawer */}
      {sidebarDrawerOpen ? (
        <div
          className="rs-backdrop-in fixed inset-0 z-50 flex bg-black/55 backdrop-blur-xs lg:hidden"
          onClick={() => setSidebarDrawerOpen(false)}
        >
          <div
            className="rs-drawer-in h-full w-72 overflow-y-auto border-r border-[var(--border)] bg-[var(--bg)] p-4 shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="mb-4 flex items-center justify-between border-b border-[var(--border)] pb-3">
              <span className="font-semibold text-[var(--fg)]">{t.meta.siteName}</span>
              <button
                type="button"
                onClick={() => setSidebarDrawerOpen(false)}
                aria-label={t.nav.closeMenuLabel}
                className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-[var(--muted)] hover:bg-[var(--chrome)]"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            {renderSidebarTree()}
          </div>
        </div>
      ) : null}

      {/* 3-Column Desktop Shell */}
      <div className="flex gap-8 xl:gap-10">
        {/* Left Sidebar */}
        <aside className="hidden w-[258px] shrink-0 border-r border-[var(--border)] pr-4 lg:block">
          <div className="sticky top-14 max-h-[calc(100vh-3.5rem)] overflow-y-auto py-7 pr-2">
            {renderSidebarTree()}
          </div>
        </aside>

        {/* Main Content */}
        <main className="min-w-0 flex-1 py-7 lg:py-9">
          <div className="mx-auto max-w-[780px]">
            {/* Section pill + Copy .md */}
            <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
              <span className="font-mono text-[11.5px] font-semibold tracking-wide text-[var(--brand)]">
                {entry.section}
              </span>

              <button
                type="button"
                onClick={() => void handleCopyMarkdown()}
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 font-mono text-[11.5px] font-medium text-[var(--muted)] shadow-[0_1px_2px_rgba(24,24,27,0.03)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg)] active:scale-[0.97]"
              >
                {copiedMd ? (
                  <>
                    <Check className="h-3 w-3 text-[var(--ok)]" aria-hidden="true" />
                    <span className="text-[var(--ok)]">{t.docs.copiedMarkdown}</span>
                  </>
                ) : (
                  <>
                    <Copy className="h-3 w-3" aria-hidden="true" />
                    <span>{t.docs.copyMarkdown}</span>
                  </>
                )}
              </button>
            </div>

            {/* Fallback notice if viewing default locale fallback */}
            {isFallback ? (
              <div className="mb-5 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--warn)]/35 bg-[var(--warn-soft)]/50 px-4 py-3 text-[13.5px] text-[var(--fg)]">
                <span className="inline-flex items-center gap-2">
                  <AlertCircle className="h-4 w-4 shrink-0 text-[var(--warn)]" />
                  <span>{t.docs.fallbackBanner}</span>
                </span>
                <Link
                  to={canonicalPath}
                  className="font-semibold text-[var(--brand)] no-underline hover:underline"
                >
                  {t.docs.fallbackLinkText}
                </Link>
              </div>
            ) : null}

            {/* Compiled MDX Article */}
            <article className="mdx-prose">
              <ErrorBoundary>
                {MdxContent ? (
                  <MdxContent components={{ ...baseMdxComponents, ...labs }} />
                ) : (
                  <div className="space-y-3 py-6">
                    <div className="h-8 w-2/3 animate-pulse rounded-lg bg-[var(--chrome)]" />
                    <div className="h-4 w-full animate-pulse rounded bg-[var(--chrome)]" />
                    <div className="h-4 w-5/6 animate-pulse rounded bg-[var(--chrome)]" />
                    <div className="h-4 w-4/6 animate-pulse rounded bg-[var(--chrome)]/80" />
                  </div>
                )}
              </ErrorBoundary>
            </article>

            {/* Footer actions & Prev/Next */}
            <div className="mt-12 border-t border-[var(--border)] pt-6">
              <div className="mb-6 flex flex-wrap items-center justify-between gap-3 text-[13px] text-[var(--muted)]">
                <a
                  href={editUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="inline-flex items-center gap-1.5 text-[var(--muted)] no-underline transition-colors hover:text-[var(--brand)]"
                >
                  <Edit3 className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>{t.docs.editOnGithub}</span>
                </a>

                <a
                  href={withBaseUrl('/llms.txt')}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="font-mono text-[12px] text-[var(--subtle)] no-underline hover:text-[var(--brand)]"
                >
                  {t.docs.llmsLink}
                </a>
              </div>

              {prev || next ? (
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  {prev ? (
                    <Link
                      to={localize(prev.link)}
                      onMouseEnter={() => void preloadRoute(localize(prev.link))}
                      onFocus={() => void preloadRoute(localize(prev.link))}
                      className="group flex items-center justify-between gap-3 rounded-2xl border border-[var(--border)] bg-[var(--surface)] px-4 py-3.5 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.035)] transition-all duration-200 ease-[var(--ease-out-expo)] hover:-translate-y-0.5 hover:border-[var(--brand-line)] hover:shadow-[0_12px_24px_-16px_rgba(212,67,21,0.2)] active:scale-[0.99]"
                    >
                      <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-[var(--chrome)]/70 text-[var(--subtle)] transition-all duration-200 group-hover:bg-[var(--brand-soft)] group-hover:text-[var(--brand)]">
                        <ArrowLeft
                          className="h-3.5 w-3.5 transition-transform duration-200 group-hover:-translate-x-0.5"
                          aria-hidden="true"
                        />
                      </span>
                      <span className="min-w-0 flex-1">
                        <span className="block font-mono text-[11px] text-[var(--subtle)]">
                          {t.docs.previousPage}
                        </span>
                        <span className="mt-0.5 block truncate text-[14.5px] font-semibold text-[var(--fg)] transition-colors group-hover:text-[var(--brand)]">
                          {prev.title}
                        </span>
                      </span>
                    </Link>
                  ) : (
                    <div />
                  )}

                  {next ? (
                    <Link
                      to={localize(next.link)}
                      onMouseEnter={() => void preloadRoute(localize(next.link))}
                      onFocus={() => void preloadRoute(localize(next.link))}
                      className="group flex items-center justify-between gap-3 rounded-2xl border border-[var(--border)] bg-[var(--surface)] px-4 py-3.5 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.035)] transition-all duration-200 ease-[var(--ease-out-expo)] hover:-translate-y-0.5 hover:border-[var(--brand-line)] hover:shadow-[0_12px_24px_-16px_rgba(212,67,21,0.2)] active:scale-[0.99]"
                    >
                      <span className="min-w-0 flex-1 text-right">
                        <span className="block font-mono text-[11px] text-[var(--subtle)]">
                          {t.docs.nextPage}
                        </span>
                        <span className="mt-0.5 block truncate text-[14.5px] font-semibold text-[var(--fg)] transition-colors group-hover:text-[var(--brand)]">
                          {next.title}
                        </span>
                      </span>
                      <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-[var(--chrome)]/70 text-[var(--subtle)] transition-all duration-200 group-hover:bg-[var(--brand-soft)] group-hover:text-[var(--brand)]">
                        <ArrowRight
                          className="h-3.5 w-3.5 transition-transform duration-200 group-hover:translate-x-0.5"
                          aria-hidden="true"
                        />
                      </span>
                    </Link>
                  ) : null}
                </div>
              ) : null}
            </div>
          </div>
        </main>

        {/* Right TOC */}
        <aside className="hidden w-[220px] shrink-0 xl:block">
          {entry.headings.length > 0 ? (
            <div className="sticky top-14 max-h-[calc(100vh-3.5rem)] overflow-y-auto py-7">
              <div className="font-mono text-[11px] font-semibold tracking-wide text-[var(--fg)]">
                {t.docs.onThisPage}
              </div>
              <nav aria-label={t.docs.onThisPage} className="mt-3 space-y-1.5 border-l border-[var(--border)]">
                {entry.headings.map((h) => {
                  const isActive = activeHeading === h.slug;
                  return (
                    <a
                      key={h.slug}
                      href={`#${h.slug}`}
                      className={`-ml-px block border-l-2 py-0.5 text-[12.5px] leading-snug no-underline transition-colors ${
                        h.depth === 3 ? 'pl-5' : 'pl-3'
                      } ${
                        isActive
                          ? 'border-[var(--brand)] font-medium text-[var(--brand)]'
                          : 'border-transparent text-[var(--muted)] hover:border-[var(--border-strong)] hover:text-[var(--fg)]'
                      }`}
                    >
                      {h.text}
                    </a>
                  );
                })}
              </nav>
            </div>
          ) : null}
        </aside>
      </div>
    </div>
  );
}

export default DocsLayout;
