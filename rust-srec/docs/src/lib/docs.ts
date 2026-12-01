import type { ComponentType } from 'react';
import routesJson from '../../routes.json';
import {
  ALL_CANONICAL_PATHS,
  ALL_CANONICAL_SLUGS,
  DOC_VERSION,
  loadLocaleMeta,
  resolveDocEntry,
  type DocEntry,
  type DocHeading,
} from '../generated/docs-meta';
import { DEFAULT_LOCALE, LOCALES } from '../i18n/locales';
import { localizePath, stripLocale } from '../i18n/context';

export {
  ALL_CANONICAL_PATHS,
  ALL_CANONICAL_SLUGS,
  DOC_VERSION,
  loadLocaleMeta,
  resolveDocEntry,
};
export type { DocEntry, DocHeading };

export interface NavTabConfig {
  id: string;
  link: string;
  activePattern: string;
  labels: Record<string, string>;
}

export interface NavItemConfig {
  id?: string;
  link?: string;
  collapsed?: boolean;
  labels: Record<string, string>;
  items?: NavItemConfig[];
}

export interface NavSectionConfig {
  id: string;
  link?: string;
  collapsed?: boolean;
  labels: Record<string, string>;
  items: NavItemConfig[];
}

export interface RoutesConfig {
  navTabs: NavTabConfig[];
  navSections: NavSectionConfig[];
  extraSlugs: string[];
  dirSlugs: string[];
  legacyRedirects: Record<string, string>;
  slugLabs: Record<string, string[]>;
}

export const ROUTES_CONFIG = routesJson as RoutesConfig;
const DIR_SLUG_SET = new Set(ROUTES_CONFIG.dirSlugs ?? []);

export interface MdxModule {
  default: ComponentType<{ components?: Record<string, ComponentType<any>> }>;
  frontmatter?: Record<string, unknown>;
}

const mdxModules = import.meta.glob<MdxModule>([
  '../../en/**/*.md',
  '../../zh/**/*.md',
  '!../../**/AGENTS.md',
]);
const resolvedComponentCache = new Map<string, MdxModule['default']>();

export function pathnameToCanonicalSlug(rawPathname: string): string {
  const withoutLocale = stripLocale(rawPathname).split('#')[0].split('?')[0];
  let clean = withoutLocale.replace(/^\/+|\/+$/g, '');
  if (!clean) return '';
  if (clean.endsWith('/index')) return clean;
  if (DIR_SLUG_SET.has(clean)) {
    return `${clean}/index`;
  }
  return clean;
}

export function canonicalSlugToPath(slug: string): string {
  if (!slug) return '/';
  if (slug.endsWith('/index')) {
    return `/${slug.slice(0, -'/index'.length)}/`;
  }
  return `/${slug}`;
}

export function getLabNamesForSlug(canonicalSlug: string): string[] {
  return ROUTES_CONFIG.slugLabs[canonicalSlug] ?? [];
}

function getModuleKey(locale: string, canonicalSlug: string): string {
  return `../../${locale}/${canonicalSlug}.md`;
}

export function getCachedDocComponent(
  resolvedLocale: string,
  canonicalSlug: string,
): MdxModule['default'] | null {
  return resolvedComponentCache.get(`${resolvedLocale}:${canonicalSlug}`) ?? null;
}

export async function loadDocComponent(
  resolvedLocale: string,
  canonicalSlug: string,
): Promise<MdxModule['default'] | null> {
  const cacheKey = `${resolvedLocale}:${canonicalSlug}`;
  const cached = resolvedComponentCache.get(cacheKey);
  if (cached) return cached;

  const key = getModuleKey(resolvedLocale, canonicalSlug);
  const loader = mdxModules[key];
  if (!loader) return null;

  const mod = await loader();
  resolvedComponentCache.set(cacheKey, mod.default);
  return mod.default;
}

const KNOWN_SLUG_SET = new Set(ALL_CANONICAL_SLUGS);

export function isKnownCanonicalSlug(slug: string): boolean {
  return slug === '' || KNOWN_SLUG_SET.has(slug);
}

export function getAllCanonicalPaths(): string[] {
  return ALL_CANONICAL_PATHS;
}

export function getAllLocalizedUrls(): string[] {
  const urls: string[] = [];
  const canonicals = getAllCanonicalPaths();
  for (const { code: locale } of LOCALES) {
    for (const cPath of canonicals) {
      urls.push(localizePath(cPath, locale));
    }
  }
  return urls;
}

export function findSectionForCanonicalPath(
  canonicalPath: string,
): NavSectionConfig | null {
  const clean = canonicalPath === '/' ? '/' : canonicalPath;
  for (const section of ROUTES_CONFIG.navSections) {
    if (section.link === clean) return section;
    const visit = (items: NavItemConfig[]): boolean => {
      for (const item of items) {
        if (item.link === clean) return true;
        if (item.items && visit(item.items)) return true;
      }
      return false;
    };
    if (visit(section.items)) return section;
  }
  return null;
}

export function getPrevNextLinks(
  canonicalPath: string,
  locale: string,
): { prev: { title: string; link: string } | null; next: { title: string; link: string } | null } {
  const section = findSectionForCanonicalPath(canonicalPath);
  if (!section) return { prev: null, next: null };

  const flat: Array<{ title: string; link: string }> = [];
  if (section.link) {
    flat.push({
      title: section.labels[locale] ?? section.labels[DEFAULT_LOCALE] ?? section.id,
      link: section.link,
    });
  }
  const collect = (items: NavItemConfig[]) => {
    for (const item of items) {
      if (item.link) {
        const label = item.labels[locale] ?? item.labels[DEFAULT_LOCALE] ?? item.link;
        if (!flat.some((x) => x.link === item.link)) {
          flat.push({ title: label, link: item.link });
        }
      }
      if (item.items) collect(item.items);
    }
  };
  collect(section.items);

  const idx = flat.findIndex((item) => item.link === canonicalPath);
  if (idx === -1) return { prev: null, next: null };
  return {
    prev: idx > 0 ? flat[idx - 1] : null,
    next: idx < flat.length - 1 ? flat[idx + 1] : null,
  };
}
