import { createHash } from 'node:crypto';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { defineConfig, type PluginOption } from 'vite';
import { lingui } from '@lingui/vite-plugin';
import { devtools } from '@tanstack/devtools-vite';
import { tanstackRouter } from '@tanstack/router-plugin/vite';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import oxlintPlugin from 'vite-plugin-oxlint';

import {
  buildThemeScriptHTML,
  CRITICAL_THEME_CSS,
} from './src/lib/theme-script.ts';
import { computeThemeCacheId } from './theme-cache-id.ts';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

// Must equal the __THEME_CACHE_ID__ define below: ThemeSettingsSync stamps the
// css cache with the define value, and the script injected by themePrePaint
// only replays cache entries stamped with its own cacheId argument.
const themeCacheId = computeThemeCacheId();

/**
 * The desktop build has no SSR document (the web app injects the blocking
 * theme script via the root route's head()), so inject the same script plus
 * the critical background CSS here. It runs during parse, before first paint.
 *
 * The content security policy goes in with them, because it has to name the
 * script by its hash. The backend's address is only known when the app runs and
 * may be any server, which is why requests, images and media may go anywhere.
 * hls.js runs its worker from a blob.
 */
function themePrePaint(): PluginOption {
  const script = buildThemeScriptHTML(themeCacheId);
  const scriptHash = createHash('sha256').update(script).digest('base64');
  const policy = [
    "default-src 'self'",
    `script-src 'self' 'sha256-${scriptHash}'`,
    "style-src 'self' 'unsafe-inline'",
    "font-src 'self' data:",
    "connect-src 'self' data: blob: http: https: ws: wss:",
    "img-src 'self' data: blob: http: https:",
    "media-src 'self' data: blob: http: https:",
    "worker-src 'self' blob:",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
  ].join('; ');
  return {
    name: 'rust-srec:theme-pre-paint',
    transformIndexHtml: (_html, { server }) => [
      // The development server injects scripts of its own.
      ...(server
        ? []
        : [
            {
              tag: 'meta',
              attrs: {
                'http-equiv': 'Content-Security-Policy',
                content: policy,
              },
              injectTo: 'head-prepend' as const,
            },
          ]),
      {
        tag: 'style',
        children: CRITICAL_THEME_CSS,
        injectTo: 'head-prepend',
      },
      {
        tag: 'script',
        children: script,
        injectTo: 'head-prepend',
      },
    ],
  };
}

export default defineConfig({
  define: {
    __THEME_CACHE_ID__: JSON.stringify(themeCacheId),
  },
  plugins: [
    themePrePaint(),
    devtools(),
    // After devtools(), which tags console calls with their source line and
    // must see the code before macros are rewritten.
    lingui({ macroTransform: true }),
    tailwindcss(),
    tanstackRouter({
      target: 'react',
      autoCodeSplitting: true,
      // Keep colocated route tests out of the generated route tree.
      routeFileIgnorePattern: '^__tests__$',
      // The web build's TanStack Start plugin appends this block to the route tree both builds
      // share. Writing the same footer here keeps the committed file identical whichever build
      // ran last.
      routeTreeFileFooter: [
        [
          "import type { getRouter } from './router.tsx'",
          "import type { startInstance } from './start.ts'",
          "declare module '@tanstack/react-start' {",
          '  interface Register {',
          '    ssr: true',
          '    router: Awaited<ReturnType<typeof getRouter>>',
          '    config: Awaited<ReturnType<typeof startInstance.getOptions>>',
          '  }',
          '}',
        ].join('\n'),
      ],
    }),
    react(),
    // Limit oxlint to source folders (avoid linting build outputs).
    oxlintPlugin({ path: 'src' }),
  ],
  resolve: {
    tsconfigPaths: true,
    alias: [
      // Desktop build does not run a TanStack Start server.
      // Replace server functions with a direct in-browser implementation.
      {
        find: /^@\/server\/createServerFn$/,
        replacement: path.resolve(
          __dirname,
          'src/server/createServerFn.desktop.ts',
        ),
      },
      // Hard-stop any accidental TanStack Start runtime imports.
      {
        find: /^@tanstack\/react-start$/,
        replacement: path.resolve(__dirname, 'src/desktop/start-stub.ts'),
      },
      {
        find: /^@tanstack\/react-start\/server$/,
        replacement: path.resolve(__dirname, 'src/desktop/start-stub.ts'),
      },
    ],
  },
  server: {
    host: '127.0.0.1',
    port: 15275,
    strictPort: true,
    proxy: {
      // Dev-only: keep matching the backend default when running the web stack.
      '/api': {
        target: 'http://127.0.0.1:12555',
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: 'dist-desktop',
    emptyOutDir: true,
    chunkSizeWarningLimit: 1200,
    rollupOptions: {
      input: {
        desktop: path.resolve(__dirname, 'index.desktop.html'),
      },
      output: {
        codeSplitting: {
          groups: [
            { name: 'vendor-player-art', test: /node_modules[\\/]artplayer/ },
            { name: 'vendor-player-hls', test: /node_modules[\\/]hls\.js/ },
            {
              name: 'vendor-player-mpegts',
              test: /node_modules[\\/]mpegts\.js/,
            },
            // The app opens on the dashboard, whose routes would otherwise load
            // about 150 small chunks of code that other pages use as well. This
            // one holds them and everything they import.
            {
              name: 'first-screen',
              test: /src[\\/]routes[\\/](__root|_authed([\\/]_dashboard([\\/]dashboard(\.lazy)?)?)?)\.tsx/,
            },
          ],
        },
      },
    },
  },
});
