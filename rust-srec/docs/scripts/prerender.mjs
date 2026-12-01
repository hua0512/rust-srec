import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import {
  buildLegacyDefaultLocaleOverrideScript,
  buildRootLocaleRedirectTag,
} from './locale-redirect.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DOCS_ROOT = path.resolve(__dirname, '..');
const DIST_DIR = path.join(DOCS_ROOT, 'dist');
const SSR_DIR = path.join(DOCS_ROOT, 'dist-ssr');
const SITE_ORIGIN = 'https://docs.srec.rs';
const OG_IMAGE = `${SITE_ORIGIN}/images/showcase/social-preview.png`;

const rawBase = process.env.DOCS_BASE || '/';
const BASE_PATH = rawBase.endsWith('/') ? rawBase : `${rawBase}/`;

const localesConfig = JSON.parse(
  fs.readFileSync(path.join(DOCS_ROOT, 'locales.json'), 'utf8'),
);
const defaultLocale = localesConfig.find((l) => l.default)?.code ?? 'en';
const nonDefaultLocales = localesConfig
  .filter((l) => !l.default)
  .map((l) => l.code);

function escapeHtml(val) {
  return String(val)
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

function escapeXml(val) {
  return escapeHtml(val).replace(/'/g, '&apos;');
}

function toBaseUrl(routePath) {
  if (BASE_PATH === '/') return routePath;
  const trimmedBase = BASE_PATH.replace(/\/$/, '');
  return routePath === '/' ? BASE_PATH : `${trimmedBase}${routePath}`;
}

function toAbsoluteUrl(canonicalPath, localeCode) {
  let localized = canonicalPath;
  if (localeCode !== defaultLocale) {
    localized = canonicalPath === '/' ? `/${localeCode}/` : `/${localeCode}${canonicalPath}`;
  }
  return `${SITE_ORIGIN}${toBaseUrl(localized)}`;
}

function writeRouteHtml(route, html) {
  const clean = route.replace(/^\/+|\/+$/g, '');
  if (!clean) {
    fs.writeFileSync(path.join(DIST_DIR, 'index.html'), html, 'utf8');
    return;
  }

  if (route === '/404') {
    fs.writeFileSync(path.join(DIST_DIR, '404.html'), html, 'utf8');
    return;
  }

  // Write both clean directory index and flat .html so any host resolution works seamlessly
  const dirDest = path.join(DIST_DIR, clean, 'index.html');
  fs.mkdirSync(path.dirname(dirDest), { recursive: true });
  fs.writeFileSync(dirDest, html, 'utf8');

  const flatDest = path.join(DIST_DIR, `${clean}.html`);
  fs.mkdirSync(path.dirname(flatDest), { recursive: true });
  fs.writeFileSync(flatDest, html, 'utf8');
}

function buildModulePreloads(manifest, moduleSourcePath) {
  if (!manifest || !moduleSourcePath) return '';
  const suffix = `/${moduleSourcePath}`;
  const entry = Object.entries(manifest).find(
    ([key]) => key === moduleSourcePath || key.endsWith(suffix),
  )?.[1];
  if (!entry) return '';

  const tags = [];
  if (entry.file) {
    tags.push(
      `<link rel="modulepreload" crossorigin href="${escapeHtml(toBaseUrl(`/${entry.file}`))}" />`,
    );
  }
  for (const imp of entry.imports ?? []) {
    const impEntry = manifest[imp];
    if (impEntry?.file) {
      tags.push(
        `<link rel="modulepreload" crossorigin href="${escapeHtml(toBaseUrl(`/${impEntry.file}`))}" />`,
      );
    }
  }
  for (const css of entry.css ?? []) {
    tags.push(
      `<link rel="stylesheet" crossorigin href="${escapeHtml(toBaseUrl(`/${css}`))}" />`,
    );
  }
  return Array.from(new Set(tags)).join('\n    ');
}

function emitLegacyEnRedirect(canonicalPath) {
  const targetRel = toBaseUrl(canonicalPath);
  const absCanonical = `${SITE_ORIGIN}${targetRel}`;
  const overrideLine =
    canonicalPath === '/'
      ? `\n      ${buildLegacyDefaultLocaleOverrideScript(defaultLocale)}`
      : '';
  const html = `<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <meta name="robots" content="noindex" />
    <link rel="canonical" href="${escapeHtml(absCanonical)}" />
    <title>Redirecting…</title>
    <script>${overrideLine}
      window.location.replace(${JSON.stringify(targetRel)} + window.location.search + window.location.hash);
    </script>
    <meta http-equiv="refresh" content="0; url=${escapeHtml(targetRel)}" />
  </head>
  <body>
    <p>Redirecting to <a href="${escapeHtml(targetRel)}">${escapeHtml(targetRel)}</a>…</p>
  </body>
</html>
`;

  if (canonicalPath === '/') {
    const enIndex = path.join(DIST_DIR, 'en', 'index.html');
    fs.mkdirSync(path.dirname(enIndex), { recursive: true });
    fs.writeFileSync(enIndex, html, 'utf8');
    return;
  }

  const trimmed = canonicalPath.replace(/^\/+|\/+$/g, '');
  const enDir = path.join(DIST_DIR, 'en', trimmed, 'index.html');
  fs.mkdirSync(path.dirname(enDir), { recursive: true });
  fs.writeFileSync(enDir, html, 'utf8');

  const enFlat = path.join(DIST_DIR, 'en', `${trimmed}.html`);
  fs.mkdirSync(path.dirname(enFlat), { recursive: true });
  fs.writeFileSync(enFlat, html, 'utf8');
}

async function main() {
  let template = fs.readFileSync(path.join(DIST_DIR, 'index.html'), 'utf8');
  if (BASE_PATH !== '/') {
    template = template.replace(
      /href="\/stream-rec\.svg"/g,
      `href="${escapeHtml(toBaseUrl('/stream-rec.svg'))}"`,
    );
  }

  const manifestPath = path.join(DIST_DIR, '.vite', 'manifest.json');
  const manifest = fs.existsSync(manifestPath)
    ? JSON.parse(fs.readFileSync(manifestPath, 'utf8'))
    : null;

  const entryServerUrl = pathToFileURL(path.join(SSR_DIR, 'entry-server.js')).href;
  const { render, getPrerenderRoutes } = await import(entryServerUrl);

  const routes = Array.from(new Set(getPrerenderRoutes()));
  const canonicalPaths = new Set(['/']);

  for (const route of [...routes, '/404']) {
    const routerInput = BASE_PATH === '/' ? route : toBaseUrl(route);
    const { html: appHtml, meta, moduleSourcePath } = await render(routerInput);

    if (!meta.is404) {
      canonicalPaths.add(meta.canonicalPath);
    }

    const canonicalUrl = toAbsoluteUrl(meta.canonicalPath, meta.locale);
    const enUrl = toAbsoluteUrl(meta.canonicalPath, defaultLocale);
    const altLinks = !meta.is404
      ? [
          `<link rel="canonical" href="${escapeHtml(canonicalUrl)}" />`,
          `<link rel="alternate" hreflang="en" href="${escapeHtml(enUrl)}" />`,
          ...nonDefaultLocales.map((code) => {
            const cfg = localesConfig.find((l) => l.code === code);
            const hreflang = cfg?.langAttr ?? code;
            return `<link rel="alternate" hreflang="${escapeHtml(hreflang)}" href="${escapeHtml(toAbsoluteUrl(meta.canonicalPath, code))}" />`;
          }),
          `<link rel="alternate" hreflang="x-default" href="${escapeHtml(enUrl)}" />`,
        ]
      : [`<meta name="robots" content="noindex" />`];

    const rootLocaleRedirect =
      route === '/'
        ? buildRootLocaleRedirectTag(localesConfig, BASE_PATH)
        : '';
    const preloads = buildModulePreloads(manifest, moduleSourcePath);
    const headTags = [
      ...(rootLocaleRedirect ? [rootLocaleRedirect] : []),
      `<title>${escapeHtml(meta.title)}</title>`,
      `<meta name="description" content="${escapeHtml(meta.description)}" />`,
      `<meta property="og:type" content="website" />`,
      `<meta property="og:site_name" content="Rust-Srec" />`,
      `<meta property="og:title" content="${escapeHtml(meta.title)}" />`,
      `<meta property="og:description" content="${escapeHtml(meta.description)}" />`,
      `<meta property="og:url" content="${escapeHtml(canonicalUrl)}" />`,
      `<meta property="og:image" content="${escapeHtml(OG_IMAGE)}" />`,
      `<meta name="twitter:card" content="summary_large_image" />`,
      `<meta name="twitter:title" content="${escapeHtml(meta.title)}" />`,
      `<meta name="twitter:description" content="${escapeHtml(meta.description)}" />`,
      ...altLinks,
      ...(preloads ? [preloads] : []),
    ].join('\n    ');

    const finalHtml = template
      .replace(/<html\s+lang="[^"]*">/, `<html lang="${escapeHtml(meta.langAttr)}">`)
      .replace('<!--head-tags-->', headTags)
      .replace('<!--app-html-->', appHtml);

    writeRouteHtml(route, finalHtml);
  }

  // Emit /en/* legacy redirects preserving URL query & hash
  for (const cPath of canonicalPaths) {
    emitLegacyEnRedirect(cPath);
  }

  // Generate deduplicated sitemap.xml
  const urlEntries = [];
  for (const cPath of Array.from(canonicalPaths).sort()) {
    const enHref = toAbsoluteUrl(cPath, defaultLocale);
    const altXml = [
      `<xhtml:link rel="alternate" hreflang="en" href="${escapeXml(enHref)}" />`,
      ...nonDefaultLocales.map((code) => {
        const cfg = localesConfig.find((l) => l.code === code);
        const hreflang = cfg?.langAttr ?? code;
        return `<xhtml:link rel="alternate" hreflang="${escapeXml(hreflang)}" href="${escapeXml(toAbsoluteUrl(cPath, code))}" />`;
      }),
      `<xhtml:link rel="alternate" hreflang="x-default" href="${escapeXml(enHref)}" />`,
    ].join('\n    ');

    for (const locObj of localesConfig) {
      const locUrl = toAbsoluteUrl(cPath, locObj.code);
      urlEntries.push(
        `  <url>\n    <loc>${escapeXml(locUrl)}</loc>\n    ${altXml}\n  </url>`,
      );
    }
  }

  const sitemapXml = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"
        xmlns:xhtml="http://www.w3.org/1999/xhtml">
${urlEntries.join('\n')}
</urlset>
`;
  fs.writeFileSync(path.join(DIST_DIR, 'sitemap.xml'), sitemapXml, 'utf8');

  const robotsTxt = `User-agent: *
Allow: /

Sitemap: ${SITE_ORIGIN}${toBaseUrl('/sitemap.xml')}
`;
  fs.writeFileSync(path.join(DIST_DIR, 'robots.txt'), robotsTxt, 'utf8');

  // Clean build scaffolding not meant for public deployment
  fs.rmSync(SSR_DIR, { recursive: true, force: true });
  fs.rmSync(path.join(DIST_DIR, '.vite'), { recursive: true, force: true });

  console.log(
    `Prerendered ${routes.length} routes (+404), ${canonicalPaths.size} /en/* redirects, sitemap (${urlEntries.length} URLs).`,
  );
}

await main();
