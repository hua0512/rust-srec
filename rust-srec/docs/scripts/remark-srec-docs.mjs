import path from 'node:path';
import fs from 'node:fs';
import crypto from 'node:crypto';
import { renderMermaidSVG } from 'beautiful-mermaid';

const routesConfig = JSON.parse(
  fs.readFileSync(new URL('../routes.json', import.meta.url), 'utf8'),
);
const dirSlugSet = new Set(routesConfig.dirSlugs ?? []);

function renderThemedMermaidSvg(rawCode) {
  const rawSvg = renderMermaidSVG(rawCode.trim(), {
    bg: '#ffffff',
    fg: '#18181b',
    accent: '#c23b16',
    surface: '#f4f4f5',
    border: '#d4d4d8',
    muted: '#52525b',
    transparent: true,
    padding: 20,
  });

  const suffix = crypto
    .createHash('sha1')
    .update(rawCode)
    .digest('hex')
    .slice(0, 8);

  // Scope internal SVG <defs> IDs to prevent collisions across diagrams & lightbox,
  // remove remote Google Fonts @import, and bind palette variables to live site theme tokens.
  const idMap = new Map();
  let scoped = rawSvg.replace(/\bid="([^"]+)"/g, (_, id) => {
    const next = `${id}-${suffix}`;
    idMap.set(id, next);
    return `id="${next}"`;
  });
  for (const [oldId, nextId] of idMap) {
    scoped = scoped.replaceAll(`url(#${oldId})`, `url(#${nextId})`);
    scoped = scoped.replaceAll(`href="#${oldId}"`, `href="#${nextId}"`);
  }

  scoped = scoped
    .replace(/\s*@import\s+url\([^)]+\);\s*/g, '\n  ')
    .replace(
      "font-family: 'Inter', system-ui, sans-serif;",
      'font-family: var(--font-sans);',
    )
    .replace(
      /style="--bg:#ffffff;--fg:#18181b;--accent:#c23b16;--muted:#52525b;--surface:#f4f4f5;--border:#d4d4d8[^"]*"/,
      'style="--accent:var(--brand);--line:var(--subtle);background:transparent"',
    );

  return scoped;
}

function walk(node, fn) {
  if (!node || typeof node !== 'object') return;
  fn(node);
  if (Array.isArray(node.children)) {
    for (const child of node.children) {
      walk(child, fn);
    }
  }
}

function normalizeCanonicalPath(rawPathname) {
  let clean = rawPathname.replace(/\\/g, '/');
  if (!clean.startsWith('/')) clean = '/' + clean;
  clean = clean.replace(/\/index\.(?:mdx?|html)$/i, '/');
  clean = clean.replace(/\.(?:mdx?|html)$/i, '');
  clean = clean.replace(/\/+/g, '/');

  // Strip accidental locale prefix
  clean = clean.replace(/^\/(?:en|zh)(?=\/|$)/, '') || '/';

  const trimmed = clean.replace(/^\/+|\/+$/g, '');
  if (!trimmed) return '/';
  if (dirSlugSet.has(trimmed)) return `/${trimmed}/`;
  return `/${trimmed}`;
}

function getRelDirFromFile(filePath) {
  if (!filePath) return '/';
  const norm = String(filePath).replace(/\\/g, '/');
  const match = norm.match(/\/(?:en|zh)\/(.+?)$/);
  if (!match) return '/';
  const rel = match[1];
  const dir = path.posix.dirname(rel);
  return dir === '.' ? '/' : `/${dir}/`;
}

function extractHeadingCustomId(heading) {
  if (!Array.isArray(heading.children) || heading.children.length === 0) return;

  const last = heading.children[heading.children.length - 1];
  if (last?.type === 'mdxTextExpression' && typeof last.value === 'string') {
    const commentMatch = last.value.match(/^\/\*srec-id:([^*\s]+)\*\/$/);
    if (commentMatch) {
      const id = decodeURIComponent(commentMatch[1]);
      heading.children.pop();
      const prev = heading.children[heading.children.length - 1];
      if (prev?.type === 'text' && typeof prev.value === 'string') {
        prev.value = prev.value.replace(/\s+$/, '');
        if (!prev.value) heading.children.pop();
      }
      heading.data = {
        ...(heading.data ?? {}),
        hProperties: {
          ...((heading.data && heading.data.hProperties) || {}),
          id,
        },
      };
      return;
    }
  }

  for (let i = heading.children.length - 1; i >= 0; i -= 1) {
    const child = heading.children[i];
    if (child.type !== 'text' || typeof child.value !== 'string') {
      if (child.type === 'text' && child.value === '') continue;
      break;
    }
    const match = child.value.match(/\s*\{#([^\s{}]+)\}\s*$/u);
    if (match) {
      const id = match[1];
      child.value = child.value.slice(0, match.index);
      if (!child.value) {
        heading.children.splice(i, 1);
      }
      heading.data = {
        ...(heading.data ?? {}),
        hProperties: {
          ...((heading.data && heading.data.hProperties) || {}),
          id,
        },
      };
    }
    break;
  }
}

const ALERT_TYPE_MAP = {
  NOTE: 'info',
  TIP: 'tip',
  WARNING: 'warning',
  IMPORTANT: 'info',
  CAUTION: 'danger',
};

function transformBlockquoteAlert(parent, index) {
  const node = parent.children[index];
  if (!node || node.type !== 'blockquote' || !Array.isArray(node.children)) return;
  const firstPara = node.children[0];
  if (!firstPara || firstPara.type !== 'paragraph' || !Array.isArray(firstPara.children)) return;
  const firstText = firstPara.children[0];
  if (!firstText || firstText.type !== 'text') return;

  const m = firstText.value.match(
    /^\[!(NOTE|TIP|WARNING|IMPORTANT|CAUTION)\](?:[ \t]+([^\r\n]+))?(?:\r?\n|$)/i,
  );
  if (!m) return;

  const rawType = m[1].toUpperCase();
  const type = ALERT_TYPE_MAP[rawType] || 'info';
  const title = m[2] ? m[2].trim() : undefined;

  firstText.value = firstText.value.slice(m[0].length).replace(/^\s+/, '');
  if (!firstText.value) {
    firstPara.children.shift();
  }
  if (firstPara.children.length === 0) {
    node.children.shift();
  }

  const attrs = [{ type: 'mdxJsxAttribute', name: 'type', value: type }];
  if (title) {
    attrs.push({ type: 'mdxJsxAttribute', name: 'title', value: title });
  }

  parent.children[index] = {
    type: 'mdxJsxFlowElement',
    name: 'Callout',
    attributes: attrs,
    children: node.children,
  };
}

function transformChildren(parent) {
  if (!parent || !Array.isArray(parent.children)) return;
  for (let i = 0; i < parent.children.length; i += 1) {
    const child = parent.children[i];
    if (child.type === 'code' && child.lang === 'mermaid') {
      let svg = '';
      try {
        svg = renderThemedMermaidSvg(child.value);
      } catch {
        svg = '';
      }
      parent.children[i] = {
        type: 'mdxJsxFlowElement',
        name: 'MermaidDiagram',
        attributes: [
          { type: 'mdxJsxAttribute', name: 'code', value: child.value },
          { type: 'mdxJsxAttribute', name: 'svg', value: svg },
        ],
        children: [],
      };
      continue;
    }
    if (child.type === 'blockquote') {
      transformBlockquoteAlert(parent, i);
    }
    transformChildren(parent.children[i]);
  }
}

export default function remarkSrecDocs() {
  return (tree, file) => {
    const currentDir = getRelDirFromFile(file?.path ?? file?.history?.[0]);

    transformChildren(tree);

    walk(tree, (node) => {
      if (node.type === 'heading') {
        extractHeadingCustomId(node);
      } else if (node.type === 'link' && typeof node.url === 'string') {
        const url = node.url.trim();
        if (
          !url ||
          url.startsWith('#') ||
          /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(url)
        ) {
          return;
        }
        // Keep static downloadable public files unchanged
        if (
          /\.(?:yml|yaml|sh|ps1|example|png|jpe?g|webp|svg|txt|json)$/i.test(
            url.split('#')[0],
          )
        ) {
          return;
        }

        const hashIdx = url.indexOf('#');
        const rawPath = hashIdx >= 0 ? url.slice(0, hashIdx) : url;
        const hash = hashIdx >= 0 ? url.slice(hashIdx) : '';

        if (!rawPath) {
          node.url = hash;
          return;
        }

        const resolved = rawPath.startsWith('/')
          ? rawPath
          : path.posix.resolve(currentDir, rawPath);
        node.url = `${normalizeCanonicalPath(resolved)}${hash}`;
      }
    });
  };
}
