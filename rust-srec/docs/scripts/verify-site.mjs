import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';
import {
  LOCALE_REDIRECT_SCRIPT_ID,
  LOCALE_SESSION_OVERRIDE_KEY,
  LOCALE_STORAGE_KEY,
} from './locale-redirect.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DOCS_ROOT = path.resolve(__dirname, '..');
const DIST_DIR = path.join(DOCS_ROOT, 'dist');

const MAX_ENTRY_GZIP_BYTES = 35 * 1024;
const MAX_CHUNK_RAW_BYTES = 500 * 1024;

function fail(msg) {
  console.error(`VERIFY FAILED: ${msg}`);
  process.exitCode = 1;
}

function assert(cond, msg) {
  if (!cond) fail(msg);
}

function walkFiles(dir, extRe) {
  if (!fs.existsSync(dir)) return [];
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) results.push(...walkFiles(full, extRe));
    else if (!extRe || extRe.test(entry.name)) results.push(full);
  }
  return results;
}

function resolveDistFileForUrl(urlPath) {
  const clean = urlPath.replace(/^\/+|\/+$/g, '');
  if (!clean) {
    const f = path.join(DIST_DIR, 'index.html');
    return fs.existsSync(f) ? f : null;
  }

  const candidates = [
    path.join(DIST_DIR, clean),
    path.join(DIST_DIR, `${clean}.html`),
    path.join(DIST_DIR, clean, 'index.html'),
  ];
  return candidates.find((c) => fs.existsSync(c) && fs.statSync(c).isFile()) ?? null;
}

function collectIds(html) {
  const ids = new Set();
  for (const m of html.matchAll(/\bid=["']([^"']+)["']/g)) {
    ids.add(m[1]);
  }
  return ids;
}

function countExpectedDocs() {
  const locales = JSON.parse(
    fs.readFileSync(path.join(DOCS_ROOT, 'locales.json'), 'utf8'),
  );
  let total = 0;
  let defaultLocaleCount = 0;
  for (const locale of locales) {
    const localeDir = path.join(DOCS_ROOT, locale.code);
    const files = walkFiles(localeDir, /\.mdx?$/i).filter((fullPath) => {
      const base = path.basename(fullPath);
      if (base === 'AGENTS.md') return false;
      const rel = path.relative(localeDir, fullPath).replace(/\\/g, '/');
      return rel !== 'index.md' && rel !== 'index.mdx';
    });
    total += files.length;
    if (locale.default) defaultLocaleCount = files.length;
  }
  return { total, defaultLocaleCount, localeCount: locales.length };
}

function main() {
  const expectedDocs = countExpectedDocs();
  assert(fs.existsSync(DIST_DIR), 'dist/ directory does not exist');
  assert(!fs.existsSync(path.join(DOCS_ROOT, 'dist-ssr')), 'dist-ssr/ must be removed after prerender');
  assert(!fs.existsSync(path.join(DIST_DIR, '.vite')), 'dist/.vite/ must be removed after prerender');

  // 1. Verify preserved public scripts, configs, and showcase images
  const requiredStatic = [
    '.nojekyll',
    'install.sh',
    'install.ps1',
    'docker-install.sh',
    'docker-install.ps1',
    'docker-install-zh.sh',
    'docker-install-zh.ps1',
    'docker-compose.example.yml',
    'docker-compose.gpu.yml',
    'docker-compose.dri.yml',
    'env.example',
    'env.zh.example',
    'robots.txt',
    'sitemap.xml',
    'llms.txt',
    'llms-full.txt',
    'search-index.json',
    'stream-rec.svg',
    'stream-rec-orange.svg',
    'images/showcase/en/dashboard-dark.webp',
    'images/showcase/zh-CN/dashboard-dark.webp',
    'images/donate_wx_qr.jpg',
    'images/donate_alipay_qr.png',
    'images/qq_group_zh.jpg',
    '404.html',
  ];
  for (const rel of requiredStatic) {
    assert(fs.existsSync(path.join(DIST_DIR, rel)), `Missing required static output: dist/${rel}`);
  }

  // 2. Verify bundle budgets (client entry <= 35 kB gzip, all JS chunks <= 500 kB raw)
  const rootHtml = fs.readFileSync(path.join(DIST_DIR, 'index.html'), 'utf8');
  const entryMatch = rootHtml.match(/<script\b[^>]*type=["']module["'][^>]*src=["']([^"']+)["']/i);
  assert(Boolean(entryMatch), 'Root index.html missing module script tag');
  if (entryMatch) {
    const entryFile = resolveDistFileForUrl(entryMatch[1]);
    assert(Boolean(entryFile), `Missing entry asset: ${entryMatch[1]}`);
    if (entryFile) {
      const gzipBytes = zlib.gzipSync(fs.readFileSync(entryFile)).length;
      console.log(`Client entry (${path.basename(entryFile)}): ${(gzipBytes / 1024).toFixed(2)} kB gzip`);
      assert(
        gzipBytes <= MAX_ENTRY_GZIP_BYTES,
        `Client entry exceeds 35 kB gzip limit (${(gzipBytes / 1024).toFixed(2)} kB)`,
      );
    }
  }

  const jsAssets = walkFiles(path.join(DIST_DIR, 'assets'), /\.js$/i);
  let maxChunkBytes = 0;
  let maxChunkName = '';
  for (const jsFile of jsAssets) {
    const size = fs.statSync(jsFile).size;
    if (size > maxChunkBytes) {
      maxChunkBytes = size;
      maxChunkName = path.basename(jsFile);
    }
    assert(
      size <= MAX_CHUNK_RAW_BYTES,
      `JS chunk ${path.basename(jsFile)} exceeds 500 kB raw limit (${(size / 1024).toFixed(1)} kB)`,
    );
  }
  console.log(`JS chunks (${jsAssets.length} files): max raw ${(maxChunkBytes / 1024).toFixed(1)} kB (${maxChunkName})`);

  // 3. Verify AGENTS exclusion, sitemap & search index
  const agentsFiles = walkFiles(DIST_DIR, /AGENTS/i);
  assert(
    agentsFiles.length === 0,
    `AGENTS file leaked into dist/: ${agentsFiles.map((f) => path.relative(DIST_DIR, f)).join(', ')}`,
  );

  const sitemapXml = fs.readFileSync(path.join(DIST_DIR, 'sitemap.xml'), 'utf8');
  assert(!/AGENTS/i.test(sitemapXml), 'AGENTS URL leaked into sitemap.xml');
  const locs = [...sitemapXml.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1]);
  const expectedSitemapUrls = expectedDocs.total + expectedDocs.localeCount;
  assert(
    locs.length >= expectedSitemapUrls,
    `Expected >= ${expectedSitemapUrls} sitemap URLs, got ${locs.length}`,
  );
  assert(new Set(locs).size === locs.length, 'Duplicate <loc> entries found in sitemap.xml');
  assert(!locs.some((u) => u.includes('/en/') || u.endsWith('/404')), 'Sitemap must exclude /en/* redirects and /404');

  const searchRows = JSON.parse(fs.readFileSync(path.join(DIST_DIR, 'search-index.json'), 'utf8'));
  assert(
    Array.isArray(searchRows) && searchRows.length === expectedDocs.total,
    `Expected ${expectedDocs.total} search records, got ${searchRows?.length}`,
  );

  // 4. Verify raw markdown files
  const rawMdFiles = walkFiles(path.join(DIST_DIR, 'raw'), /\.md$/i);
  assert(
    rawMdFiles.length === expectedDocs.total,
    `Expected ${expectedDocs.total} clean raw markdown files, got ${rawMdFiles.length}`,
  );
  for (const rf of rawMdFiles) {
    const text = fs.readFileSync(rf, 'utf8');
    assert(
      !/<(LegacySection|Callout|Details|DocCardGrid|Badge|DownloadLink|script|div|span)\b/i.test(text),
      `Unstripped JSX/HTML tag in raw markdown: ${path.relative(DIST_DIR, rf)}`,
    );
  }

  // 5. Verify /en/* legacy hash-preserving redirects and root locale auto-detection
  const enRedirectFiles = walkFiles(path.join(DIST_DIR, 'en'), /\.html$/i);
  const expectedEnRedirects = expectedDocs.defaultLocaleCount + 1;
  assert(
    enRedirectFiles.length >= expectedEnRedirects,
    `Expected >= ${expectedEnRedirects} /en/* redirect files, got ${enRedirectFiles.length}`,
  );
  for (const rf of enRedirectFiles) {
    const html = fs.readFileSync(rf, 'utf8');
    assert(html.includes('window.location.hash'), `Redirect missing hash preservation: ${path.relative(DIST_DIR, rf)}`);
  }

  const enRootHtml = fs.readFileSync(path.join(DIST_DIR, 'en', 'index.html'), 'utf8');
  assert(
    enRootHtml.includes(LOCALE_SESSION_OVERRIDE_KEY),
    'dist/en/index.html must record session locale override before redirecting to /',
  );

  const localeScriptMatch = rootHtml.match(
    new RegExp(
      `<script\\s+id=["']${LOCALE_REDIRECT_SCRIPT_ID}["'][^>]*>([\\s\\S]*?)<\\/script>`,
    ),
  );
  assert(Boolean(localeScriptMatch), 'Root index.html missing locale auto-detection script');
  if (localeScriptMatch) {
    const scriptCode = localeScriptMatch[1];
    const runRedirectCase = ({
      pathname = '/',
      search = '',
      hash = '',
      languages = ['en-US'],
      language = languages[0] ?? 'en-US',
      storedLocale = null,
      sessionOverride = null,
      throwOnStorage = false,
    }) => {
      let replacedWith = null;
      const win = {
        location: {
          pathname,
          search,
          hash,
          replace(url) {
            replacedWith = url;
          },
        },
        navigator: { languages, language },
      };
      const defineStorage = (prop, value, key) => {
        Object.defineProperty(win, prop, {
          get() {
            if (throwOnStorage) throw new Error('SecurityError');
            return {
              getItem(k) {
                return k === key ? value : null;
              },
            };
          },
        });
      };
      defineStorage('localStorage', storedLocale, LOCALE_STORAGE_KEY);
      defineStorage('sessionStorage', sessionOverride, LOCALE_SESSION_OVERRIDE_KEY);
      vm.runInNewContext(scriptCode, {
        window: win,
        navigator: win.navigator,
        Set,
        String,
      });
      return replacedWith;
    };

    const cases = [
      ['zh-CN redirects with query & hash', { languages: ['zh-CN', 'en-US'], search: '?tab=1', hash: '#hero' }, '/zh/?tab=1#hero'],
      ['zh-TW matches primary subtag zh', { languages: ['zh-TW', 'en-US'] }, '/zh/'],
      ['zh_CN underscore tag redirects', { languages: ['zh_CN'] }, '/zh/'],
      ['en-US before zh-CN respects priority', { languages: ['en-US', 'zh-CN'] }, null],
      ['fr-FR then zh-CN falls back to zh', { languages: ['fr-FR', 'zh-CN'] }, '/zh/'],
      ['unsupported language stays on /', { languages: ['ja-JP'] }, null],
      ['empty navigator.languages uses navigator.language', { languages: [], language: 'zh-CN' }, '/zh/'],
      ['saved en preference overrides zh browser', { languages: ['zh-CN'], storedLocale: 'en' }, null],
      ['saved zh preference overrides en browser', { languages: ['en-US'], storedLocale: 'zh' }, '/zh/'],
      ['corrupted stored locale falls back to browser', { languages: ['zh-CN'], storedLocale: 'xx' }, '/zh/'],
      ['session override from /en/ beats saved zh', { languages: ['zh-CN'], storedLocale: 'zh', sessionOverride: 'en' }, null],
      ['non-root path never redirects', { pathname: '/getting-started/', languages: ['zh-CN'] }, null],
      ['storage SecurityError still auto-detects', { languages: ['zh-CN'], throwOnStorage: true }, '/zh/'],
    ];
    for (const [label, opts, expected] of cases) {
      const actual = runRedirectCase(opts);
      assert(actual === expected, `Locale redirect check "${label}": expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    }
  }

  // 6. Verify all content HTML pages (SEO tags, SSR non-empty #root, internal links & #hash targets)
  const htmlFiles = walkFiles(DIST_DIR, /\.html$/i).filter(
    (f) => !path.relative(DIST_DIR, f).replace(/\\/g, '/').startsWith('en/'),
  );
  const idCache = new Map();
  const getIds = (filePath) => {
    if (!idCache.has(filePath)) {
      idCache.set(filePath, collectIds(fs.readFileSync(filePath, 'utf8')));
    }
    return idCache.get(filePath);
  };

  let checkedLinks = 0;
  for (const htmlFile of htmlFiles) {
    const rel = path.relative(DIST_DIR, htmlFile).replace(/\\/g, '/');
    const html = fs.readFileSync(htmlFile, 'utf8');
    const is404 = rel === '404.html';

    assert(!html.includes('<!--app-html-->'), `Unreplaced <!--app-html--> in ${rel}`);
    assert(!html.includes('<!--head-tags-->'), `Unreplaced <!--head-tags--> in ${rel}`);
    if (rel !== 'index.html') {
      assert(
        !html.includes(`id="${LOCALE_REDIRECT_SCRIPT_ID}"`),
        `Unexpected root locale redirect script in non-root page ${rel}`,
      );
    }
    assert(/<title>[^<]+<\/title>/.test(html), `Missing <title> in ${rel}`);
    assert(/<meta\s+name=["']description["']\s+content=["'][^"']+["']/.test(html), `Missing meta description in ${rel}`);

    const rootMatch = html.match(/<div\s+id=["']root["']>([\s\S]*?)<\/body>/i);
    assert(Boolean(rootMatch && rootMatch[1].length > 250), `SSR #root looks empty in ${rel}`);

    if (!is404) {
      assert(/<link\s+rel=["']canonical["']/.test(html), `Missing canonical link in ${rel}`);
      assert(/hreflang=["']en["']/.test(html), `Missing hreflang="en" in ${rel}`);
      assert(/hreflang=["']zh-CN["']/.test(html), `Missing hreflang="zh-CN" in ${rel}`);
      assert(/hreflang=["']x-default["']/.test(html), `Missing hreflang="x-default" in ${rel}`);
    }

    // Verify internal href/src assets & hash links
    const selfIds = getIds(htmlFile);
    for (const m of html.matchAll(/\b(?:href|src)=["']([^"']+)["']/g)) {
      const target = m[1];
      if (
        !target ||
        target.startsWith('http://') ||
        target.startsWith('https://') ||
        target.startsWith('mailto:') ||
        target.startsWith('data:')
      ) {
        continue;
      }

      if (target.startsWith('#')) {
        const hash = decodeURIComponent(target.slice(1));
        assert(selfIds.has(hash), `Broken same-page anchor ${target} in ${rel}`);
        checkedLinks += 1;
        continue;
      }

      const [pathname, hashPart] = target.split('#');
      if (!pathname) continue;
      const targetFile = resolveDistFileForUrl(pathname);
      assert(Boolean(targetFile), `Broken internal target ${target} referenced in ${rel}`);
      if (targetFile && hashPart) {
        const decodedHash = decodeURIComponent(hashPart);
        const targetIds = getIds(targetFile);
        assert(
          targetIds.has(hashPart) || targetIds.has(decodedHash),
          `Broken anchor ${target} referenced in ${rel}`,
        );
      }
      checkedLinks += 1;
    }
  }

  console.log(`Verified ${htmlFiles.length} HTML files and ${checkedLinks} internal href/src/hash references.`);
  if (process.exitCode === 1) {
    throw new Error('Verification checks failed.');
  }
}

main();
