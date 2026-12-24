import { defineConfig } from 'vite';

// `vite build` bundles the main process and `vite build --mode preload` the
// preload script. Each becomes one file: a sandboxed preload cannot load
// others, and the main process starts faster without them.
export default defineConfig(({ mode }) => {
  const preload = mode === 'preload';
  return {
    // The page is built in rust-srec/frontend.
    publicDir: false,
    build: {
      ssr: preload ? 'src/preload/preload.ts' : 'src/main/main.ts',
      outDir: 'dist',
      emptyOutDir: !preload,
      // Electron 45 is Chromium 156 with Node 24.
      target: preload ? 'chrome156' : 'node24',
      minify: false,
      sourcemap: true,
      rolldownOptions: {
        external: ['electron'],
        output: { format: 'cjs', entryFileNames: '[name].cjs' },
      },
    },
    ssr: { noExternal: true },
  };
});
