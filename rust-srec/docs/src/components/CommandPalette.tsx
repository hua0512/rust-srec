import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router';
import { CornerDownLeft, FileText, Hash, Search, X } from 'lucide-react';
import { useI18n } from '../i18n/context';
import type { SearchRecord } from '../generated/docs-meta';
import { preloadRoute } from '../lib/preload';

let cachedIndex: SearchRecord[] | null = null;
let indexPromise: Promise<SearchRecord[]> | null = null;

function withBaseUrl(path: string): string {
  const base = import.meta.env.BASE_URL || '/';
  return base === '/' ? `/${path.replace(/^\//, '')}` : `${base.replace(/\/$/, '')}/${path.replace(/^\//, '')}`;
}

async function loadSearchIndex(): Promise<SearchRecord[]> {
  if (cachedIndex) return cachedIndex;
  if (!indexPromise) {
    indexPromise = fetch(withBaseUrl('search-index.json'))
      .then((res) => (res.ok ? (res.json() as Promise<SearchRecord[]>) : []))
      .then((rows) => {
        cachedIndex = rows;
        return rows;
      })
      .catch(() => []);
  }
  return indexPromise;
}

interface SearchHit {
  key: string;
  title: string;
  section: string;
  snippet: string;
  canonicalPath: string;
  isHeading?: boolean;
}

export default function CommandPalette({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { locale, t, localize } = useI18n();
  const navigate = useNavigate();
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [query, setQuery] = useState('');
  const [records, setRecords] = useState<SearchRecord[]>(() => cachedIndex ?? []);
  const [selectedIdx, setSelectedIdx] = useState(0);

  useEffect(() => {
    if (!open) return;
    setQuery('');
    setSelectedIdx(0);
    void loadSearchIndex().then((rows) => setRecords(rows));
    const timer = window.setTimeout(() => inputRef.current?.focus(), 20);
    return () => window.clearTimeout(timer);
  }, [open]);

  const hits = useMemo<SearchHit[]>(() => {
    const localeRows = records.filter((r) => r.locale === locale);
    const sourceRows = localeRows.length > 0 ? localeRows : records.filter((r) => r.locale === 'en');
    const q = query.trim().toLowerCase();

    if (!q) {
      const defaults: SearchHit[] = [
        {
          key: 'home',
          title: t.cmdk.homeItem,
          section: t.meta.siteName,
          snippet: t.meta.tagline,
          canonicalPath: '/',
        },
        ...sourceRows.slice(0, 9).map((r) => ({
          key: r.slug,
          title: r.title,
          section: r.section,
          snippet: r.description,
          canonicalPath: r.canonicalPath,
        })),
      ];
      return defaults;
    }

    const terms = q.split(/\s+/).filter(Boolean);
    const scored: Array<{ score: number; hit: SearchHit }> = [];

    for (const r of sourceRows) {
      const titleLower = r.title.toLowerCase();
      const descLower = r.description.toLowerCase();
      const bodyLower = r.body.toLowerCase();

      const allMatch = terms.every(
        (term) =>
          titleLower.includes(term) ||
          descLower.includes(term) ||
          bodyLower.includes(term) ||
          r.headings.some((h) => h.text.toLowerCase().includes(term)),
      );
      if (!allMatch) continue;

      let score = 0;
      for (const term of terms) {
        if (titleLower === term) score += 80;
        else if (titleLower.includes(term)) score += 36;
        if (descLower.includes(term)) score += 16;
        if (bodyLower.includes(term)) score += 6;
      }

      let bestHeading: { text: string; slug: string } | null = null;
      for (const h of r.headings) {
        if (terms.every((term) => h.text.toLowerCase().includes(term))) {
          bestHeading = h;
          score += 20;
          break;
        }
      }

      if (bestHeading) {
        scored.push({
          score: score + 2,
          hit: {
            key: `${r.slug}#${bestHeading.slug}`,
            title: bestHeading.text,
            section: `${r.section} · ${r.title}`,
            snippet: r.description,
            canonicalPath: `${r.canonicalPath}#${bestHeading.slug}`,
            isHeading: true,
          },
        });
      }

      let snippet = r.description;
      if (!snippet || !terms.some((term) => descLower.includes(term))) {
        const firstIdx = bodyLower.indexOf(terms[0]);
        if (firstIdx >= 0) {
          const start = Math.max(0, firstIdx - 40);
          snippet = `${start > 0 ? '…' : ''}${r.body.slice(start, start + 140)}…`;
        }
      }

      scored.push({
        score,
        hit: {
          key: r.slug,
          title: r.title,
          section: r.section,
          snippet,
          canonicalPath: r.canonicalPath,
        },
      });
    }

    scored.sort((a, b) => b.score - a.score);
    return scored.slice(0, 14).map((x) => x.hit);
  }, [records, locale, query, t]);

  useEffect(() => {
    setSelectedIdx(0);
  }, [hits.length, query]);

  const selectHit = (hit: SearchHit | undefined) => {
    if (!hit) return;
    const dest = localize(hit.canonicalPath);
    void preloadRoute(dest);
    onClose();
    void navigate(dest);
  };

  if (!open) return null;

  return (
    <div
      className="rs-backdrop-in fixed inset-0 z-50 flex items-start justify-center bg-black/55 px-4 pt-[12vh] backdrop-blur-xs"
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-label={t.nav.searchButton}
    >
      <div
        className="rs-modal-in w-full max-w-xl overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--surface)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            e.preventDefault();
            onClose();
          } else if (e.key === 'ArrowDown') {
            e.preventDefault();
            setSelectedIdx((i) => (hits.length ? (i + 1) % hits.length : 0));
          } else if (e.key === 'ArrowUp') {
            e.preventDefault();
            setSelectedIdx((i) => (hits.length ? (i - 1 + hits.length) % hits.length : 0));
          } else if (e.key === 'Enter' && hits[selectedIdx]) {
            e.preventDefault();
            selectHit(hits[selectedIdx]);
          }
        }}
      >
        <div className="flex items-center gap-2.5 border-b border-[var(--border)] px-4 py-3">
          <Search className="h-4 w-4 shrink-0 text-[var(--brand)]" aria-hidden="true" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t.cmdk.placeholder}
            className="w-full bg-transparent text-[14.5px] text-[var(--fg)] placeholder:text-[var(--subtle)] focus:outline-none"
          />
          <button
            type="button"
            onClick={onClose}
            aria-label={t.cmdk.closeHint}
            className="inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-md text-[var(--subtle)] hover:bg-[var(--chrome)] hover:text-[var(--fg)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="max-h-[360px] overflow-y-auto p-2">
          {hits.length === 0 ? (
            <div className="px-4 py-8 text-center text-sm text-[var(--subtle)]">
              {t.cmdk.empty}
            </div>
          ) : (
            hits.map((hit, idx) => {
              const active = idx === selectedIdx;
              const target = localize(hit.canonicalPath);
              return (
                <button
                  key={hit.key}
                  type="button"
                  onMouseEnter={() => {
                    setSelectedIdx(idx);
                    void preloadRoute(target);
                  }}
                  onClick={() => selectHit(hit)}
                  className={`flex w-full cursor-pointer items-start gap-3 rounded-xl px-3 py-2.5 text-left transition-colors ${
                    active ? 'bg-[var(--brand-soft)] text-[var(--fg)]' : 'hover:bg-[var(--surface)]'
                  }`}
                >
                  <span
                    className={`mt-0.5 inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md border ${
                      active
                        ? 'border-[var(--brand-line)] bg-[var(--bg)] text-[var(--brand)]'
                        : 'border-[var(--border)] bg-[var(--chrome)] text-[var(--subtle)]'
                    }`}
                  >
                    {hit.isHeading ? <Hash className="h-3.5 w-3.5" /> : <FileText className="h-3.5 w-3.5" />}
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-[13.5px] font-semibold text-[var(--fg)]">
                        {hit.title}
                      </span>
                      <span className="shrink-0 font-mono text-[11px] text-[var(--subtle)]">
                        {hit.section}
                      </span>
                    </div>
                    {hit.snippet ? (
                      <p className="mt-0.5 truncate text-[12px] text-[var(--muted)]">
                        {hit.snippet}
                      </p>
                    ) : null}
                  </div>
                </button>
              );
            })
          )}
        </div>

        <div className="flex items-center justify-between border-t border-[var(--border)] bg-[var(--chrome)]/55 px-4 py-2 text-[11px] text-[var(--subtle)]">
          <div className="flex items-center gap-3">
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-[var(--border)] bg-[var(--bg)] px-1 font-mono text-[10px]">
                ↑↓
              </kbd>
              {t.cmdk.navigateHint}
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-[var(--border)] bg-[var(--bg)] px-1 font-mono text-[10px]">
                <CornerDownLeft className="inline h-2.5 w-2.5" />
              </kbd>
              {t.cmdk.selectHint}
            </span>
          </div>
          <span className="inline-flex items-center gap-1">
            <kbd className="rounded border border-[var(--border)] bg-[var(--bg)] px-1 font-mono text-[10px]">
              Esc
            </kbd>
            {t.cmdk.closeHint}
          </span>
        </div>
      </div>
    </div>
  );
}
