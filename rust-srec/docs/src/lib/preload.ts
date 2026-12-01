import type { ComponentType } from 'react';
import {
  detectLocaleFromPath,
  loadDictionary,
  stripBasePath,
} from '../i18n/context';
import { DEFAULT_LOCALE } from '../i18n/locales';
import {
  isKnownCanonicalSlug,
  loadDocComponent,
  loadLocaleMeta,
  pathnameToCanonicalSlug,
  resolveDocEntry,
} from './docs';
import { loadLabsForSlug } from '../components/labs/registry';

type ShellComponent = ComponentType<any>;

let homeLoader: (() => Promise<{ HomePage?: ShellComponent; default?: ShellComponent }>) | null = null;
let docsLayoutLoader: (() => Promise<{ DocsLayout?: ShellComponent; default?: ShellComponent }>) | null = null;

let cachedHome: ShellComponent | null = null;
let cachedDocsLayout: ShellComponent | null = null;

export function registerShellPreloaders(loaders: {
  home: () => Promise<{ HomePage?: ShellComponent; default?: ShellComponent }>;
  docsLayout: () => Promise<{ DocsLayout?: ShellComponent; default?: ShellComponent }>;
}): void {
  homeLoader = loaders.home;
  docsLayoutLoader = loaders.docsLayout;
}

export function getCachedHomePage(): ShellComponent | null {
  return cachedHome;
}

export function getCachedDocsLayout(): ShellComponent | null {
  return cachedDocsLayout;
}

export async function loadHomePage(): Promise<ShellComponent | null> {
  if (cachedHome) return cachedHome;
  if (!homeLoader) return null;
  const mod = await homeLoader();
  cachedHome = mod.HomePage ?? mod.default ?? null;
  return cachedHome;
}

export async function loadDocsLayout(): Promise<ShellComponent | null> {
  if (cachedDocsLayout) return cachedDocsLayout;
  if (!docsLayoutLoader) return null;
  const mod = await docsLayoutLoader();
  cachedDocsLayout = mod.DocsLayout ?? mod.default ?? null;
  return cachedDocsLayout;
}

const inflight = new Map<string, Promise<void>>();

export function preloadRoute(localizedPathname: string): Promise<void> {
  const clean = stripBasePath(localizedPathname.split('#')[0].split('?')[0] || '/');
  const existing = inflight.get(clean);
  if (existing) return existing;

  const task = (async () => {
    const locale = detectLocaleFromPath(clean);
    const slug = pathnameToCanonicalSlug(clean);

    await loadDictionary(locale);

    if (!slug) {
      await loadHomePage();
      return;
    }

    if (!isKnownCanonicalSlug(slug)) {
      await loadDocsLayout();
      return;
    }

    await loadLocaleMeta(locale);
    let resolved = resolveDocEntry(slug, locale);
    if (!resolved.entry && locale !== DEFAULT_LOCALE) {
      await loadLocaleMeta(DEFAULT_LOCALE);
      resolved = resolveDocEntry(slug, locale);
    }

    await Promise.all([
      loadDocsLayout(),
      resolved.entry
        ? loadDocComponent(resolved.resolvedLocale, resolved.entry.slug)
        : Promise.resolve(null),
      resolved.entry ? loadLabsForSlug(resolved.entry.slug) : Promise.resolve({}),
    ]);
  })().catch(() => {
    inflight.delete(clean);
  });

  inflight.set(clean, task);
  return task;
}
