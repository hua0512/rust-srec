import { StrictMode } from 'react';
import { renderToString } from 'react-dom/server';
import { StaticRouter } from 'react-router';
import { App, resolvePageMeta } from './App';
import { getAllLocalizedUrls, pathnameToCanonicalSlug, resolveDocEntry } from './lib/docs';
import { preloadRoute } from './lib/preload';
import { detectLocaleFromPath } from './i18n/context';

const rawBase = import.meta.env.BASE_URL || '/';
const basename = rawBase === '/' ? undefined : rawBase.replace(/\/$/, '');

export function getPrerenderRoutes(): string[] {
  return getAllLocalizedUrls();
}

export async function render(url: string) {
  await preloadRoute(url);

  const html = renderToString(
    <StrictMode>
      <StaticRouter basename={basename} location={url}>
        <App />
      </StaticRouter>
    </StrictMode>,
  );

  const meta = resolvePageMeta(url);
  const locale = detectLocaleFromPath(url);
  const slug = pathnameToCanonicalSlug(url);
  const docSource = slug ? resolveDocEntry(slug, locale) : null;

  return {
    html,
    meta,
    moduleSourcePath: docSource?.entry
      ? `${docSource.resolvedLocale}/${docSource.entry.slug}.md`
      : null,
  };
}
