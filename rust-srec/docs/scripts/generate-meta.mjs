import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import GithubSlugger from 'github-slugger';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DOCS_ROOT = path.resolve(__dirname, '..');
const REPO_ROOT = path.resolve(DOCS_ROOT, '..', '..');

const localesConfig = JSON.parse(
  fs.readFileSync(path.join(DOCS_ROOT, 'locales.json'), 'utf8'),
);
const routesConfig = JSON.parse(
  fs.readFileSync(path.join(DOCS_ROOT, 'routes.json'), 'utf8'),
);
const dirSlugSet = new Set(routesConfig.dirSlugs ?? []);

function readCargoVersion() {
  const cargoTomlPath = path.join(REPO_ROOT, 'Cargo.toml');
  const content = fs.readFileSync(cargoTomlPath, 'utf8');
  const m = content.match(/^version\s*=\s*"([^"]+)"/m);
  return m ? m[1] : '0.8.0';
}

function normalizeCanonicalPath(raw) {
  let clean = raw.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
  if (!clean || clean === 'index') return '/';
  if (clean.endsWith('/index')) {
    clean = clean.slice(0, -'/index'.length);
  }
  clean = clean.replace(/\.mdx?$/i, '');
  if (!clean) return '/';
  if (dirSlugSet.has(clean)) return `/${clean}/`;
  return `/${clean}`;
}

function filePathToCanonicalSlug(relFromLocale) {
  let norm = relFromLocale.replace(/\\/g, '/').replace(/\.mdx?$/i, '');
  if (norm === 'index') return '';
  if (norm.endsWith('/index')) {
    return `${norm.slice(0, -'/index'.length)}/index`;
  }
  return norm;
}

function canonicalSlugToPath(slug) {
  if (!slug || slug === 'index') return '/';
  if (slug.endsWith('/index')) {
    const dir = slug.slice(0, -'/index'.length);
    return `/${dir}/`;
  }
  return `/${slug}`;
}

function walkMarkdownFiles(dir, prefix = '') {
  if (!fs.existsSync(dir)) return [];
  const entries = fs.readdirSync(dir, { withFileTypes: true });
  const results = [];
  for (const entry of entries) {
    const full = path.join(dir, entry.name);
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      results.push(...walkMarkdownFiles(full, rel));
    } else if (/\.mdx?$/i.test(entry.name) && entry.name !== 'AGENTS.md') {
      results.push({ fullPath: full, relPath: rel });
    }
  }
  results.sort((a, b) => a.relPath.localeCompare(b.relPath));
  return results;
}

function parseFrontmatter(raw) {
  const m = raw.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n?/);
  if (!m) return { meta: {}, body: raw };
  const meta = {};
  for (const line of m[1].split(/\r?\n/)) {
    const kv = line.match(/^([a-zA-Z0-9_-]+)\s*:\s*(.+)$/);
    if (kv) {
      meta[kv[1].trim()] = kv[2].trim().replace(/^['"]|['"]$/g, '');
    }
  }
  return { meta, body: raw.slice(m[0].length) };
}

function stripInlineMarkdown(text) {
  return text
    .replace(/!\[([^\]]*)\]\([^)]+\)/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\*\*([^*]+)\*\*/g, '$1')
    .replace(/\*([^*]+)\*/g, '$1')
    .replace(/__([^_]+)__/g, '$1')
    .replace(/_([^_]+)_/g, '$1')
    .replace(/<[^>]+>/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

function extractHeadingsAndTitle(body) {
  const lines = body.split(/\r?\n/);
  const slugger = new GithubSlugger();
  let inFence = false;
  let fenceChar = '';
  let fenceLen = 0;
  let title = '';
  const headings = [];
  const descriptionLines = [];
  let collectingDesc = false;
  let foundDesc = false;

  for (const line of lines) {
    const fenceMatch = line.match(/^\s*(`{3,}|~{3,})/);
    if (fenceMatch) {
      const marker = fenceMatch[1];
      if (!inFence) {
        inFence = true;
        fenceChar = marker[0];
        fenceLen = marker.length;
      } else if (marker[0] === fenceChar && marker.length >= fenceLen && line.trim() === marker) {
        inFence = false;
      }
      if (collectingDesc) {
        foundDesc = true;
        collectingDesc = false;
      }
      continue;
    }
    if (inFence) continue;

    const hMatch = line.match(/^(#{1,6})\s+(.+?)\s*$/);
    if (hMatch) {
      if (collectingDesc) {
        foundDesc = true;
        collectingDesc = false;
      }
      const depth = hMatch[1].length;
      let rawHeading = hMatch[2].replace(/\s+#+\s*$/, '').trim();
      let customId = '';
      const idMatch = rawHeading.match(/\s*\{#([^\s{}]+)\}\s*$/u);
      if (idMatch) {
        customId = idMatch[1];
        rawHeading = rawHeading.slice(0, idMatch.index).trim();
      }
      const cleanText = stripInlineMarkdown(rawHeading);
      const slug = customId || slugger.slug(cleanText);
      if (depth === 1 && !title) {
        title = cleanText;
      } else if (depth === 2 || depth === 3) {
        headings.push({ depth, text: cleanText, slug });
      }
      continue;
    }

    if (!foundDesc && title) {
      const trimmed = line.trim();
      if (!trimmed) {
        if (collectingDesc) {
          foundDesc = true;
          collectingDesc = false;
        }
        continue;
      }
      if (
        trimmed.startsWith('<') ||
        trimmed.startsWith('>') ||
        trimmed.startsWith(':::') ||
        trimmed.startsWith('import ') ||
        trimmed.startsWith('export ') ||
        /^[-*+]\s/.test(trimmed) ||
        /^\d+\.\s/.test(trimmed) ||
        trimmed.startsWith('|')
      ) {
        if (collectingDesc) {
          foundDesc = true;
          collectingDesc = false;
        }
        continue;
      }
      collectingDesc = true;
      descriptionLines.push(stripInlineMarkdown(trimmed));
    }
  }

  return {
    title,
    description: descriptionLines.join(' ').trim(),
    headings,
  };
}

function docCardGridToMarkdown(attrText) {
  // Parse items={[ { title: '...', description: '...', link: '...' }, ... ]}
  const itemMatches = [
    ...attrText.matchAll(
      /\{\s*title:\s*['"`]([^'"`]+)['"`],\s*description:\s*['"`]([^'"`]+)['"`],\s*link:\s*['"`]([^'"`]+)['"`]/g,
    ),
  ];
  if (itemMatches.length === 0) return '';
  return itemMatches
    .map(([, t, d, l]) => `- [${t}](${l}): ${d}`)
    .join('\n');
}

function toCleanMarkdown(rawMd) {
  const { body } = parseFrontmatter(rawMd);
  let md = body;

  // Strip script/style blocks if any remain
  md = md.replace(/<script[\s\S]*?<\/script>\s*/gi, '');
  // Strip LegacySection wrapper + obsolete v0.1/v0.2 blocks from LLM/clean markdown
  md = md.replace(/<LegacySection\b[^>]*>[\s\S]*?<\/LegacySection>\s*/g, '');
  // Strip invisible anchor shims
  md = md.replace(/<span\b[^>]*aria-hidden=["']true["'][^>]*\/>\s*/g, '');
  md = md.replace(/<span\b[^>]*aria-hidden=["']true["'][^>]*>\s*<\/span>\s*/g, '');
  // Replace self-closing lab embeds cleanly
  md = md.replace(
    /<(?:AnimatedFlowDemo|ConfigLayersDemo|StreamRepairDemo|WorkflowDagDemo|SupportCards)\b[^>]*\/>\s*/g,
    '',
  );
  // Replace DocCardGrid with clean markdown links
  md = md.replace(/<DocCardGrid\s+items=\{(\[[\s\S]*?\])\}\s*\/>/g, (_, arr) => {
    const out = docCardGridToMarkdown(arr);
    return out ? `${out}\n` : '';
  });
  // Unwrap Callout -> clean blockquote
  md = md.replace(
    /<Callout\b([^>]*)>([\s\S]*?)<\/Callout>/g,
    (_, attrs, inner) => {
      const titleMatch = attrs.match(/title=["']([^"']*)["']/);
      const typeMatch = attrs.match(/type=["']([^"']*)["']/);
      const label = titleMatch?.[1] || (typeMatch?.[1] || 'NOTE').toUpperCase();
      const lines = inner
        .trim()
        .split(/\r?\n/)
        .map((l) => (l ? `> ${l}` : '>'));
      return `> **${label}**\n>\n${lines.join('\n')}`;
    },
  );
  // Unwrap Details -> clean bold section
  md = md.replace(
    /<Details\b([^>]*)>([\s\S]*?)<\/Details>/g,
    (_, attrs, inner) => {
      const titleMatch = attrs.match(/title=["']([^"']*)["']/);
      const label = titleMatch?.[1] ? `**${titleMatch[1]}**\n\n` : '';
      return `${label}${inner.trim()}`;
    },
  );
  // Unwrap CodeTabs / CodeTab
  md = md.replace(/<\/?CodeTabs\b[^>]*>\s*/g, '');
  md = md.replace(/<CodeTab\b([^>]*)>/g, (_, attrs) => {
    const label = attrs.match(/label=["']([^"']*)["']/)?.[1];
    return label ? `**${label}**\n\n` : '';
  });
  md = md.replace(/<\/CodeTab>/g, '');
  // Convert DownloadLink / Badge
  md = md.replace(
    /<DownloadLink\b[^>]*href=["']([^"']+)["'][^>]*>([\s\S]*?)<\/DownloadLink>/g,
    '[$2]($1)',
  );
  md = md.replace(/<Badge\b[^>]*\btext=["']([^"']+)["'][^>]*\/>/g, '`$1`');
  md = md.replace(/<Badge\b[^>]*>([\s\S]*?)<\/Badge>/g, '`$1`');
  // Strip {#custom-id} suffixes on headings (outside fences)
  const outLines = [];
  let inFence = false;
  let fenceChar = '';
  let fenceLen = 0;
  for (const line of md.split(/\r?\n/)) {
    const fm = line.match(/^\s*(`{3,}|~{3,})/);
    if (fm) {
      if (!inFence) {
        inFence = true;
        fenceChar = fm[1][0];
        fenceLen = fm[1].length;
      } else if (fm[1][0] === fenceChar && fm[1].length >= fenceLen && line.trim() === fm[1]) {
        inFence = false;
      }
      outLines.push(line);
      continue;
    }
    if (!inFence && /^#{1,6}\s+/.test(line)) {
      outLines.push(line.replace(/\s*\{#[^\s{}]+\}\s*$/u, ''));
    } else {
      outLines.push(line);
    }
  }
  return `${outLines.join('\n').replace(/\n{3,}/g, '\n\n').trim()}\n`;
}

function toPlainSearchText(cleanMd) {
  return cleanMd
    .replace(/```[\s\S]*?```/g, (block) =>
      block.replace(/^```[^\n]*\n?/, '').replace(/```$/, ' '),
    )
    .replace(/!\[([^\]]*)\]\([^)]+\)/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/^#{1,6}\s+/gm, '')
    .replace(/[>*_#|]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

function buildSectionLookup() {
  const map = new Map();
  for (const section of routesConfig.navSections ?? []) {
    const sectionLabels = section.labels ?? {};
    const visitItems = (items) => {
      for (const item of items ?? []) {
        if (item.link) {
          map.set(normalizeCanonicalPath(item.link), {
            sectionId: section.id,
            sectionLabels,
            navLabels: item.labels ?? {},
          });
        }
        if (item.items) visitItems(item.items);
      }
    };
    if (section.link) {
      map.set(normalizeCanonicalPath(section.link), {
        sectionId: section.id,
        sectionLabels,
        navLabels: sectionLabels,
      });
    }
    visitItems(section.items);
  }
  return map;
}

function main() {
  const version = readCargoVersion();
  const sectionLookup = buildSectionLookup();
  const defaultLocale = localesConfig.find((l) => l.default)?.code ?? 'en';

  const docsMeta = {};
  const searchIndex = [];
  const rawOutBase = path.join(DOCS_ROOT, 'public', 'raw');
  fs.rmSync(rawOutBase, { recursive: true, force: true });

  const enLlmsEntries = [];

  for (const localeObj of localesConfig) {
    const locale = localeObj.code;
    const localeDir = path.join(DOCS_ROOT, locale);
    const files = walkMarkdownFiles(localeDir);
    docsMeta[locale] = {};

    for (const { fullPath, relPath } of files) {
      const canonicalSlug = filePathToCanonicalSlug(relPath);
      if (!canonicalSlug) continue; // skip root index if any

      const canonicalPath = canonicalSlugToPath(canonicalSlug);
      const rawContent = fs.readFileSync(fullPath, 'utf8');
      const { meta, body } = parseFrontmatter(rawContent);
      const parsed = extractHeadingsAndTitle(body);
      const cleanMd = toCleanMarkdown(rawContent);
      const plainText = toPlainSearchText(cleanMd);
      const navInfo = sectionLookup.get(normalizeCanonicalPath(canonicalPath));

      const title =
        meta.title ||
        parsed.title ||
        navInfo?.navLabels?.[locale] ||
        canonicalSlug;
      const description = meta.description || parsed.description || '';
      const sectionTitle =
        navInfo?.sectionLabels?.[locale] ||
        (canonicalSlug === 'donate'
          ? locale === 'zh'
            ? '赞助支持'
            : 'Support'
          : canonicalSlug === 'premium'
            ? 'Premium'
            : locale === 'zh'
              ? '文档'
              : 'Documentation');

      const entry = {
        slug: canonicalSlug,
        canonicalPath,
        sourceRelPath: `${locale}/${relPath.replace(/\\/g, '/')}`,
        title,
        description,
        section: sectionTitle,
        headings: parsed.headings,
      };
      docsMeta[locale][canonicalSlug] = entry;

      // Write clean markdown for "Copy Markdown" & LLM crawlers
      const rawRel = canonicalSlug.endsWith('/index')
        ? `${canonicalSlug}.md`
        : `${canonicalSlug}.md`;
      const rawDest = path.join(rawOutBase, locale, rawRel);
      fs.mkdirSync(path.dirname(rawDest), { recursive: true });
      fs.writeFileSync(rawDest, cleanMd, 'utf8');

      searchIndex.push({
        slug: canonicalSlug,
        canonicalPath,
        locale,
        title,
        section: sectionTitle,
        description,
        body: plainText.slice(0, 6000),
        headings: parsed.headings.map((h) => ({
          text: h.text,
          slug: h.slug,
        })),
      });

      if (locale === defaultLocale) {
        enLlmsEntries.push({
          ...entry,
          cleanMd,
        });
      }
    }
  }

  const genDir = path.join(DOCS_ROOT, 'src', 'generated');
  fs.mkdirSync(genDir, { recursive: true });

  const allSlugPaths = Array.from(
    new Set(
      Object.values(docsMeta[defaultLocale] ?? {}).map((e) => ({
        slug: e.slug,
        canonicalPath: e.canonicalPath,
      })),
    ),
  );

  for (const localeObj of localesConfig) {
    const loc = localeObj.code;
    const locTs = `/* Auto-generated by scripts/generate-meta.mjs — do not edit manually. */
import type { DocEntry } from './docs-meta';

export const LOCALE_META: Record<string, DocEntry> = ${JSON.stringify(docsMeta[loc] ?? {}, null, 2)};
`;
    fs.writeFileSync(path.join(genDir, `meta-${loc}.ts`), locTs, 'utf8');
  }

  const tsOut = `/* Auto-generated by scripts/generate-meta.mjs — do not edit manually. */

export const DOC_VERSION = ${JSON.stringify(version)};

export interface DocHeading {
  depth: 2 | 3;
  text: string;
  slug: string;
}

export interface DocEntry {
  slug: string;
  canonicalPath: string;
  sourceRelPath: string;
  title: string;
  description: string;
  section: string;
  headings: DocHeading[];
}

export interface SearchRecord {
  slug: string;
  canonicalPath: string;
  locale: string;
  title: string;
  section: string;
  description: string;
  body: string;
  headings: Array<{ text: string; slug: string }>;
}

export const ALL_CANONICAL_SLUGS: string[] = ${JSON.stringify(
    allSlugPaths.map((x) => x.slug),
  )};

export const ALL_CANONICAL_PATHS: string[] = ${JSON.stringify(
    ['/', ...allSlugPaths.map((x) => x.canonicalPath)],
  )};

const metaLoaders = import.meta.glob<{ LOCALE_META: Record<string, DocEntry> }>('./meta-*.ts');
const loadedMetaCache = new Map<string, Record<string, DocEntry>>();

export async function loadLocaleMeta(locale: string): Promise<void> {
  if (loadedMetaCache.has(locale)) return;
  const loader = metaLoaders[\`./meta-\${locale}.ts\`] ?? metaLoaders['./meta-${defaultLocale}.ts'];
  if (!loader) return;
  const mod = await loader();
  loadedMetaCache.set(locale, mod.LOCALE_META);
}

export function resolveDocEntry(
  canonicalSlug: string,
  locale: string,
): { entry: DocEntry | null; resolvedLocale: string; isFallback: boolean } {
  const localeMap = loadedMetaCache.get(locale);
  if (localeMap?.[canonicalSlug]) {
    return { entry: localeMap[canonicalSlug], resolvedLocale: locale, isFallback: false };
  }
  const defaultMap = loadedMetaCache.get(${JSON.stringify(defaultLocale)});
  if (defaultMap?.[canonicalSlug]) {
    return {
      entry: defaultMap[canonicalSlug],
      resolvedLocale: ${JSON.stringify(defaultLocale)},
      isFallback: locale !== ${JSON.stringify(defaultLocale)},
    };
  }
  return { entry: null, resolvedLocale: locale, isFallback: false };
}
`;

  fs.writeFileSync(path.join(genDir, 'docs-meta.ts'), tsOut, 'utf8');
  fs.writeFileSync(
    path.join(DOCS_ROOT, 'public', 'search-index.json'),
    JSON.stringify(searchIndex),
    'utf8',
  );

  // Generate llms.txt & llms-full.txt dynamically
  const llmsLines = [
    `# Rust-Srec Documentation (v${version})`,
    '',
    '> Automated streaming media recorder with multi-layer configuration inheritance, FLV/HLS/MPEG-TS stream recovery, interactive danmu archiving, DAG post-processing pipelines, and multi-channel notifications.',
    '',
    'Site: https://docs.srec.rs/',
    'Repository: https://github.com/hua0512/rust-srec',
    'Chinese Documentation: https://docs.srec.rs/zh/',
    '',
    '## Documentation Index',
    '',
  ];
  for (const item of enLlmsEntries) {
    const descPart = item.description ? `: ${item.description}` : '';
    const urlPath = item.canonicalPath === '/' ? '' : item.canonicalPath.replace(/^\//, '');
    llmsLines.push(`- [${item.title}](https://docs.srec.rs/${urlPath})${descPart}`);
  }
  fs.writeFileSync(
    path.join(DOCS_ROOT, 'public', 'llms.txt'),
    `${llmsLines.join('\n')}\n`,
    'utf8',
  );

  const llmsFullChunks = [
    `# Rust-Srec Complete Documentation (v${version})`,
    '',
    `Source: https://docs.srec.rs/`,
    '',
  ];
  for (const item of enLlmsEntries) {
    const urlPath = item.canonicalPath === '/' ? '' : item.canonicalPath.replace(/^\//, '');
    llmsFullChunks.push(`---`);
    llmsFullChunks.push(`URL: https://docs.srec.rs/${urlPath}`);
    llmsFullChunks.push(`Section: ${item.section}`);
    llmsFullChunks.push('');
    llmsFullChunks.push(item.cleanMd.trim());
    llmsFullChunks.push('');
  }
  fs.writeFileSync(
    path.join(DOCS_ROOT, 'public', 'llms-full.txt'),
    `${llmsFullChunks.join('\n')}\n`,
    'utf8',
  );

  console.log(
    `Generated metadata for v${version}: ${Object.keys(docsMeta.en ?? {}).length} EN docs, ${Object.keys(docsMeta.zh ?? {}).length} ZH docs, ${searchIndex.length} search records.`,
  );
}

main();
