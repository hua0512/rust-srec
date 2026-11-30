# Documentation AGENTS.md

Applies to `rust-srec/docs/`. Backend rules in the parent directory do not govern docs work.

Language-specific writing style, punctuation, examples, and glossaries live beside each locale:

| Locale | Guide | Frontend UI labels |
| --- | --- | --- |
| English (`en/`) | [en/AGENTS.md](en/AGENTS.md) | `rust-srec/frontend/src/locales/en/messages.po` |
| Simplified Chinese (`zh/`) | [zh/AGENTS.md](zh/AGENTS.md) | `rust-srec/frontend/src/locales/zh-CN/messages.po` |
| Future locales (`<lang>/`) | Add `<lang>/AGENTS.md` with that language's style and glossary | Matching `rust-srec/frontend/src/locales/<locale>/messages.po` |

When editing localized strings outside `<lang>/` (such as `.vitepress/config.mts`, `.vitepress/theme/components/*.vue`, or `public/env.<lang>.example`), follow the corresponding `<lang>/AGENTS.md`.

## Writing Principles (All Languages)

Documentation should read as though it were written natively for its reader—clear, direct, and free of mechanical translationese.

### Audience and Voice

Match depth and vocabulary to the section's reader:

- **User guides** (`getting-started/`, `guides/`, `concepts/`, `platforms/`): Write for someone running the app, not reading the source. Lead with the outcome, concrete steps, observable behavior, recovery actions, and data-loss caveats. Keep internal types, locks, and Rust APIs in `development/`.
- **Reference and API** (`reference/`, `api/`): Be exact, scannable, and unambiguous. State defaults, precedence, limits, and error codes directly without repeating tutorials.
- **Operations** (`operations/`): Write like a runbook—concrete topologies, failure modes, checklists, and recovery steps.
- **Development** (`development/`): Preserve exact crate, type, table, and contract names, while keeping explanations readable instead of packing unrelated invariants into one dense paragraph.
- **Release notes** (`release-notes/`): Follow [the release-notes style guide](../../.claude/skills/release-rust-srec/references/style.md).

### Prose Craft and Localization

- **Write for today's behavior**: Describe how the app works now. Keep historical "previously / no longer" narration in `release-notes/` and upgrade/migration guides.
- **Lead with the point**: Put the conclusion, condition, or user action up front instead of burying the main verb behind stacked clauses.
- **Keep paragraphs scannable**: Split dense walls of text (beyond ~4–5 sentences or mixing distinct rules) into short paragraphs or bullet lists.
- **Prefer active, concrete verbs**: Say what the app or user does instead of using abstract nominalizations or stacked passive clauses.
- **Translate meaning, not syntax**: Keep facts, interfaces, links, and navigation structure aligned across locales, but write each locale natively rather than mirroring another language's grammar. A pure wording polish in one locale does not require mechanical edits to others.
- **Verify real UI labels**: Always check the locale's `messages.po` (and `rust-srec/src-tauri/` for untranslated desktop tray labels) before naming pages, tabs, settings, buttons, or notification events. Format UI elements consistently in **bold** and use inline code only for technical literals (env vars, JSON keys, CLI flags, URL patterns, file paths).

## Site Structure and Navigation

VitePress multi-language site configured in `.vitepress/config.mts`:

- `getting-started/`: Installation, Docker, first recording, basic configuration, FAQ.
- `guides/` and `concepts/`: User workflows and explanations (`concepts/` URLs are kept for compatibility).
- `reference/`: Settings, environment variables, filename templates, configuration overrides, actions, workflows.
- `platforms/`, `api/`: Per-platform guides, REST API, API keys, and MCP.
- `operations/`: Production deployment, storage, backup/restore, monitoring, upgrading, security, data governance, support.
- `development/`: Contributor setup, runtime architecture, and subsystem contracts.
- `release-notes/`: Versioned notes plus `unreleased.md`; at docs root, `release-notes-body.md` is the GitHub release body and `release-notes.md` documents that workflow.
- `public/`: Shared static assets (reference via root-relative paths like `/stream-rec.svg`) and downloadable templates.

Navigation and link rules:

- **Sidebars and locales**: Register new navigable pages in every locale's `sidebar` in `.vitepress/config.mts`. When adding a new locale, create `<lang>/AGENTS.md` alongside `<lang>/`, add `.vitepress/theme/locales/<lang>.ts` and register it in `.vitepress/theme/locales/index.ts`, and wire the locale entry in `.vitepress/config.mts` (`srcExclude` excludes `**/AGENTS.md` automatically).
- **Anchors and moved sections**: Preserve explicit `{#...}` anchors and `<div id="..." class="legacy-section">` IDs whenever editing or renaming headings. If renaming a heading without an explicit `{#...}` that other pages or release notes link to, add `{#old-slug}`. A `legacy-section` block is visible only when targeted and must link to the exact replacement section.
- **Dead links**: Localhost examples and downloadable static templates in `public/` are ignored via `ignoreDeadLinks` in `.vitepress/config.mts` (`/api/docs` is not ignored).

## Commands and Validation

Use Node from the repo-root `.nvmrc` and pnpm from `rust-srec/docs/package.json`. Run from `rust-srec/docs/`:

- `pnpm install --frozen-lockfile`: Install dependencies (CI parity).
- `pnpm run docs:dev`: Local dev server with hot reload.
- `pnpm run docs:build`: Production static build to `.vitepress/dist/` (git-ignored, along with `.vitepress/cache/`).
- `pnpm run docs:check`: Verify locale page parity, release-note section/bullet parity, `zh/` prose guardrails, theme component i18n, and built HTML `#anchor` links (run after `docs:build` to include built-HTML checks; pass `--require-dist` in CI).
- `pnpm run docs:preview`: Preview the built site locally.

Mermaid diagrams are supported out of the box. For prose-only edits, check affected facts, UI labels, and links; run `pnpm run docs:build` and `pnpm run docs:check` for navigation/config changes, complex Markdown, multi-page rewrites, or release-page preparation, and preview affected pages when layout needs inspection. Docs changes do not require backend or frontend builds.
