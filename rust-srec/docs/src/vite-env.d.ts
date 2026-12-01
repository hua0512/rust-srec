/// <reference types="vite/client" />

declare module './scripts/remark-srec-docs.mjs' {
  const plugin: () => (tree: unknown, file?: unknown) => void;
  export default plugin;
}

declare module '*.md' {
  import type { ComponentType } from 'react';
  const Component: ComponentType<{ components?: Record<string, ComponentType<any>> }>;
  export default Component;
}
