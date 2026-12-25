# Frontend Agent Guide

Applies to `rust-srec/frontend/`. The backend service rules in the parent directory do not govern frontend work.

One TanStack Start codebase ships twice: SSR for the web (`src/router.tsx`) and CSR for the Electron desktop app (`src/router.desktop.tsx`, `src/main.desktop.tsx`). Changes must work in both.

## CONVENTIONS

- API calls go through server functions in `src/server/functions/`.
- Reach the desktop shell only through `src/desktop/bridge.ts`. `src/desktop/bridge-types.ts` is the contract with `../desktop`, which imports it. Guard shell calls with `isDesktopRuntime()`: `isDesktopBuild()` is also true when the desktop build is opened in a browser.
- Save files to disk only through `src/lib/save-file.ts`. A browser never confirms a save, and the desktop app reports each one through its download handler (`../desktop/src/main/downloads.ts`).
- The desktop app ends a page that waits in the tray, without `beforeunload`, once `src/desktop/page-release.ts` agrees. A page is kept until its route is listed there; list it only when its address restores it, and hold drafts that are neither in a dialog nor in a text field with `usePageHold` (`src/lib/page-hold.ts`).
- Follow the shadcn/ui patterns in `src/components/ui/`, with `cn()` for class merging.
- Lint and format with **oxlint** and **oxfmt**, not ESLint.
- Never hand-edit generated files: `src/routeTree.gen.ts`, `src/api/proto/gen/*_pb.ts` (from `../proto` through `buf.gen.yaml`) and the compiled `src/locales/*/messages.ts`.

## PITFALLS

Each of these has broken the app before and passes lint, types and unit tests.

- **Translations**: the runtime loads the compiled `src/locales/<locale>/messages.ts`, not the `.po`. After changing a `<Trans>`/`msg` string, run `pnpm extract`, fill the `zh-CN` msgstr (an empty one falls back to English), then `pnpm compile`, and include the affected `.po` and `.ts` outputs for both locales in the change. Review the diff for unrelated removals. Generic words collide by msgid: give them a `context` (`<Trans context="pagination">Next</Trans>`). Hardcoded English often hides in `components/ui/*`.
- **Literal braces in `<Trans>`**: a string literal such as `{'{platform}'}` is inlined into the ICU message and renders as empty in every locale. Put the text in a module-level const and reference the identifier.
- **List-page state**: filters, search and pagination live in the URL. Use a non-lazy route file with `validateSearch`, `useUpdateSearch` (`@/hooks/use-update-search`) for writes, and `SearchInput` (`@/components/shared/search-input`), which debounces and is IME-safe for pinyin. Keep ephemeral UI (selection, dialogs) in `useState`.
- **Search-param validation**: use `searchParamsValidator` (`src/lib/search-params.ts`) with every field `.optional()`. `schema.parse` in `validateSearch` turns one bad value (`?page=abc`, a removed enum value in an old bookmark) into a full-page error with a Zod dump.
- **react-hook-form nested fields**: a field under a `null` parent object gets `null` (which `z.number().optional()` rejects, blocking submit), and registering a key the default object lacks makes `isDirty` true with empty `dirtyFields`. Seed every schema key (see `components/config/shared/danmu-statistics-value.ts`) and collapse all-undefined override objects back to `null` on submit. The global config PATCH treats `null` as omitted, so reset the form from the PATCH response.
- **Linked dependencies**: move `@tanstack/react-start`, `@tanstack/react-router` and `@tanstack/router-plugin` together.
- **Session cookie**: `src/utils/session.server.ts` owns the `srec_session` cookie (Iron seal via `iron-webcrypto`). It keeps one state per request, and a version check stops a slower seal from overwriting a newer write. The `{ data }` payload must keep unsealing cookies written by the older h3 session format, which a test fixture pins.
- **`MediaOutput.format`** is the file type (`VIDEO`, `AUDIO`, `THUMBNAIL`, `DANMU_XML`), never a container like `mp4`. Present it with `getMediaFileTypeMeta` (`src/lib/media-file-type.ts`); derive a real extension from `file_path`, as `src/lib/media.ts` does (its `getFileExtension` is module-private).
- **Card grids**: use the `CARD_GRID`, `COMPACT_CARD_GRID` and `STAT_GRID` constants from `src/lib/grid.ts`, never viewport `md:/lg:/xl:grid-cols-N`. Breakpoints ignore the sidebar and settings nav, so mid-size windows get cramped cards. Inside cards, `truncate` needs `min-w-0` or `grid-cols-1`.
- **`line-clamp-N`** sizes the content box while `overflow: hidden` clips at the padding box. Don't combine it with padding or a fixed height on the same element, or line N+1 paints into the padding.
- **Tailwind `group-hover:`** matches any `.group` ancestor. The desktop `Sidebar` wrapper in `components/ui/sidebar.tsx` is a plain `group`, so per-row hover effects inside it use named groups (`group/row`, `group-hover/row:`).
- **Removing a control's border**: `Input`, `Textarea`, `SelectTrigger`, `Badge` and `TabsList` take their width from `[border-width:var(--control-border-width,1px)]`, which tailwind-merge does not drop for `border-0`. Use `border-none`. An `Input` inside a bordered wrapper also needs `dark:bg-transparent`.
- **Style recalculation**: inherited changes on `body`/`main` restyle the whole page (Radix modal `pointer-events`, react-remove-scroll's body variable, `inert`), and flipping `data-state` re-matches every `data-state` selector in the subtree. Check a modal primitive or scroll lock for these before using it on a page-level overlay; that is why the mobile nav is `SidebarMobile`, not a Radix `Sheet`. Key an element's own state on a dedicated attribute (`data-drawer`).
- **Endless animations**: one looping CSS animation, one `requestAnimationFrame` loop or one transition as long as the interval between its updates keeps the whole page drawing at the display's refresh rate. Six recordings cost 1.7 CPU cores that way at 165 Hz. Keep status dots, badges and live figures still between updates; only a loader that ends may loop.
- **Pre-paint scripts on the web build**: behind Cloudflare Rocket Loader every `<script>` is deferred past first paint unless the SSR markup carries `data-cfasync="false"` (setting it from JS is too late). The theme script spreads `THEME_SCRIPT_ATTRS` (`src/lib/theme-script.ts`); anything else that must run before paint needs the same. For a web-only visual bug, inspect the served HTML first.

## TESTING

Write Vitest tests only when a realistic bug would slip past TypeScript, oxlint, and backend E2E tests.

- **Do test**: form dirty-state tracking, `null`-reset vs inherit/override merging, and payload stripping; auth/session cookie security, concurrency, and legacy format compatibility; token-refresh coordination and WebSocket reconnect lifecycles; non-trivial client state machines, DAG/layout math, URL/path encoding, and keyboard/accessibility invariants that break silently.
- **Do not test**: schema defaults or literals that types enforce, static copy, CSS classes or label tables, prop forwarding and thin wrappers, or that a mock was called with the arguments the test supplied.

## COMMANDS

Run from `rust-srec/frontend/`; the scripts are in `package.json`.

- `pnpm dev` serves the web app on http://localhost:15275, and `pnpm dev:desktop` the desktop build on http://127.0.0.1:15275.
- `pnpm build:desktop` runs `proto:gen` first.
- `pnpm fmt` rewrites files. Limit it to the intended files.

## VALIDATION

For behavior changes, run `pnpm fmt:check`, `pnpm lint` and relevant tests (`pnpm test <test-file>`). Add `pnpm typecheck` when types or interfaces change, `pnpm build` for routing, SSR or bundling changes, and `pnpm build:desktop` for desktop integration. For changes to `../proto/` or Buf settings, run `pnpm proto:gen` and review the generated files.
