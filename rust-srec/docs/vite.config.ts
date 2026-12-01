import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import mdx from '@mdx-js/rollup';
import remarkFrontmatter from 'remark-frontmatter';
import remarkMdxFrontmatter from 'remark-mdx-frontmatter';
import remarkGfm from 'remark-gfm';
import rehypeSlug from 'rehype-slug';
import rehypeShiki from '@shikijs/rehype';
import remarkSrecDocs from './scripts/remark-srec-docs.mjs';

const rawBase = process.env.DOCS_BASE || '/';
const base = rawBase.endsWith('/') ? rawBase : `${rawBase}/`;

function preMdxHeadingIds() {
  return {
    name: 'srec-pre-mdx-heading-ids',
    enforce: 'pre' as const,
    transform(code: string, id: string) {
      const cleanId = id.split('?')[0];
      if (!cleanId.endsWith('.md') && !cleanId.endsWith('.mdx')) return null;
      const lines = code.split(/\r?\n/);
      let inFence = false;
      let fenceChar = '';
      let changed = false;
      const out = lines.map((line) => {
        const fm = line.match(/^\s*(`{3,}|~{3,})/);
        if (fm) {
          if (!inFence) {
            inFence = true;
            fenceChar = fm[1][0];
          } else if (fm[1][0] === fenceChar && line.trim().startsWith(fenceChar.repeat(3))) {
            inFence = false;
          }
          return line;
        }
        if (inFence) return line;
        const hm = line.match(/^(#{1,6}\s+.*?)\s*\{#([^\s{}]+)\}\s*$/u);
        if (!hm) return line;
        changed = true;
        return `${hm[1]} {/*srec-id:${encodeURIComponent(hm[2])}*/}`;
      });
      return changed ? { code: out.join('\n'), map: null } : null;
    },
  };
}

export default defineConfig(({ isSsrBuild }) => ({
  base,
  plugins: [
    preMdxHeadingIds(),
    {
      enforce: 'pre',
      ...mdx({
        mdxExtensions: ['.mdx', '.md'],
        mdExtensions: [],
        remarkPlugins: [
          remarkFrontmatter,
          remarkMdxFrontmatter,
          remarkGfm,
          remarkSrecDocs,
        ],
        rehypePlugins: [
          rehypeSlug,
          [
            rehypeShiki,
            {
              themes: {
                light: 'github-light',
                dark: 'github-dark-dimmed',
              },
              defaultColor: false,
              transformers: [
                {
                  name: 'add-language-attr',
                  pre(
                    this: { options?: { lang?: string } },
                    node: { properties?: Record<string, unknown> },
                  ) {
                    const lang = this.options?.lang;
                    if (lang && node.properties) {
                      node.properties['data-language'] =
                        lang === 'plaintext' ? 'text' : lang;
                    }
                  },
                },
              ],
            },
          ],
        ],
      }),
    },
    react(),
    tailwindcss(),
  ],
  build: isSsrBuild
    ? {
        outDir: 'dist-ssr',
        ssr: true,
        rolldownOptions: {
          input: 'src/entry-server.tsx',
        },
      }
    : {
        outDir: 'dist',
        manifest: true,
        rolldownOptions: {
          output: {
            codeSplitting: {
              groups: [
                {
                  name: 'react-vendor',
                  test: /node_modules[\\/](?:react|react-dom|scheduler)[\\/]/,
                  priority: 30,
                },
                {
                  name: 'router-vendor',
                  test: /node_modules[\\/](?:react-router|@remix-run|cookie-es)[\\/]/,
                  priority: 25,
                },
              ],
            },
          },
        },
      },
}));
