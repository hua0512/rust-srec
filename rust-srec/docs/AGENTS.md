# Documentation AGENTS.md

Applies to `rust-srec/docs/`. Backend rules in the parent directory do not govern docs work.

Language-specific writing style, punctuation, examples, and glossaries live beside each locale:

| Locale | Guide | Frontend UI labels |
| --- | --- | --- |
| English (`en/`) | [en/AGENTS.md](en/AGENTS.md) | `rust-srec/frontend/src/locales/en/messages.po` |
| Simplified Chinese (`zh/`) | [zh/AGENTS.md](zh/AGENTS.md) | `rust-srec/frontend/src/locales/zh-CN/messages.po` |
| Future locales (`<lang>/`) | Add `<lang>/AGENTS.md` with that language's style and glossary | Matching `rust-srec/frontend/src/locales/<locale>/messages.po` |

When editing localized strings outside `<lang>/` (such as `routes.json`, `locales.json`, `src/i18n/<lang>.ts`, or `public/env.<lang>.example`), follow the corresponding `<lang>/AGENTS.md`.

## Writing Principles (All Languages)

Documentation should read as though it were written natively for its reader—clear, direct, and free of mechanical translationese.

### Audience and Voice

Match depth and vocabulary to the section's reader:

- **User guides** (`getting-started/`, `guides/`, `concepts/`, `platforms/`): Write for someone running the app, not reading the source. Lead with the outcome, concrete steps, observable behavior, recovery actions, and data-loss caveats. Keep internal types, locks, and Rust APIs in `development/`.
- **Reference and API** (`reference/`, `api/`): Be exact, scannable, and unambiguous. State defaults, precedence, limits, and error codes directly without repeating tutorials.
- **Operations** (`operations/`): Write like a runbook—concrete topologies, failure modes, checklists, and recovery steps.
- **Development** (`development/`): Preserve exact crate, type, table, and contract names, while keeping explanations readable instead of packing unrelated invariants into one dense paragraph.
- **Release notes** (`release-notes/`): Use the [writing guide](../../.claude/skills/release-rust-srec/references/style.md) for the affected entries. Reserve the full audit for release preparation or a requested audit.

### Prose Craft and Localization

- **Write for today's behavior**: Describe how the app works now. Keep historical "previously / no longer" narration in `release-notes/` and upgrade/migration guides.
- **Lead with the point**: Put the conclusion, condition, or user action up front instead of burying the main verb behind stacked clauses.
- **Keep paragraphs scannable**: Split dense walls of text (beyond ~4–5 sentences or mixing distinct rules) into short paragraphs or bullet lists.
- **Prefer active, concrete verbs**: Say what the app or user does instead of using abstract nominalizations or stacked passive clauses.
- **Translate meaning, not syntax**: Keep facts, interfaces, links, and navigation structure aligned across locales, but write each locale natively rather than mirroring another language's grammar. A pure wording polish in one locale does not require mechanical edits to others.
- **UI labels**: Check new or changed references against the relevant locale's `messages.po` or the [desktop tray translations](../src-tauri/locales/). Reuse verified labels until the source changes. Bold UI elements consistently. Use inline code for technical literals such as env vars, JSON keys, CLI flags, URL patterns and file paths.

## Site Structure and Navigation

Standalone static site (Vite 8, React 19, MDX 3, and pre-rendered SSG) configured in `locales.json`, `routes.json`, `vite.config.ts`, and `src/i18n/`:

- `getting-started/`: Installation, Docker, first recording, basic configuration, FAQ.
- `guides/` and `concepts/`: User workflows and explanations (`concepts/` URLs are kept for compatibility).
- `reference/`: Settings, environment variables, filename templates, configuration overrides, actions, workflows.
- `platforms/`, `api/`: Per-platform guides, REST API, API keys, and MCP.
- `operations/`: Production deployment, storage, backup/restore, monitoring, upgrading, security, data governance, support.
- `development/`: Contributor setup, runtime architecture, and subsystem contracts.
- `release-notes/`: Versioned notes plus `unreleased.md`; at docs root, `release-notes-body.md` is the GitHub release body and `release-notes.md` documents that workflow.
- `public/`: Shared static assets (reference via root-relative paths like `/stream-rec.svg`) and downloadable templates.
- `src/`, `locales.json`, `routes.json`: Localized UI dictionaries (`src/i18n/`), navigation tree, interactive demos, and MDX components.

Navigation and link rules:

- **Sidebars and locales**: Register new navigable pages in `routes.json` (`navSections`, plus `dirSlugs` for new top-level `index.md` directories) and refresh `src/generated/docs-meta.ts` via the docs build or `pnpm run gen-meta`. When adding a new locale, create `<lang>/AGENTS.md` alongside `<lang>/`, add the locale entry to `locales.json`, add `src/i18n/<lang>.ts` implementing `SiteDictionary` (`src/i18n/types.ts`) and register its loader in `DICT_LOADERS` (`src/i18n/context.tsx`). Both `scripts/generate-meta.mjs` and `src/lib/docs.ts` exclude `AGENTS.md` automatically.
- **Anchors and moved sections**: Preserve explicit `{#...}` anchors and `<LegacySection id="..." ...>` blocks whenever editing or renaming headings. If renaming a heading without an explicit `{#...}` that other pages or release notes link to, add `{#old-slug}`. A `<LegacySection>` block stays hidden unless targeted by hash and must link to the exact replacement section.
- **Links and static templates**: Write doc links without locale prefixes (for example `/concepts/engines` or `./installation#desktop-app`); `scripts/remark-srec-docs.mjs` normalizes them at build time and `MdxAnchor` (`src/components/mdx/MdxPrimitives.tsx`) keeps the active locale via `localize()`. Root-relative links to static files under `public/` (such as `/env.example` or `/docker-compose.dri.yml`) remain unchanged.

## Commands and Validation

Use Node from the repo-root `.nvmrc` and pnpm from `rust-srec/docs/package.json`. Run from `rust-srec/docs/`:

- `pnpm install --frozen-lockfile`: Install dependencies (CI parity).
- `pnpm run gen-meta`: Regenerate `src/generated/docs-meta.ts` from `locales.json`, `routes.json`, and `<lang>/**/*.md`.
- `pnpm run typecheck`: Run TypeScript type checking (`tsc --noEmit`).
- `pnpm run docs:dev`: Local dev server with hot reload (regenerates metadata first).
- `pnpm run docs:build`: Production client + SSR build and static pre-render to `dist/` (git-ignored).
- `pnpm run verify`: Verify `dist/` bundle budgets, static assets, sitemap, raw markdown exports, SEO tags, and internal HTML links/anchors.
- `pnpm run docs:check`: Check locale page parity, release-note heading and bullet counts, Chinese prose guardrails and UI i18n. If `dist/` exists, this also checks built HTML anchors. Use `--require-dist` after a fresh build for the full check.
- `pnpm run docs:preview`: Preview the built `dist/` site locally.

Choose checks by impact. Docs work alone requires no backend or application frontend build.

- **Prose and routine release-note entries**: check changed facts, labels, links and corresponding entries across locales. Use `pnpm run docs:check` when source parity or prose checks help. An existing `dist/` may be stale.
- **Navigation, site configuration, anchor moves, complex Markdown/MDX, multi-page rewrites or release-page preparation**: run `pnpm run docs:build`, `pnpm run verify` and `pnpm run docs:check -- --require-dist`. The build regenerates metadata and pre-renders Mermaid diagrams to SVG. Preview affected pages when layout or rendering needs inspection.
