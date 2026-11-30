# Release Notes Writing Style

Use this guide when adding, editing, or auditing entries in `rust-srec/docs/<lang>/release-notes/unreleased.md` and versioned `vX.Y.Z.md` pages.

For shared prose craft, punctuation, and terminology in each language, follow the corresponding locale guide (`rust-srec/docs/en/AGENTS.md`, `rust-srec/docs/zh/AGENTS.md`, or future `rust-srec/docs/<lang>/AGENTS.md`). This document covers conventions specific to release notes.

## Core principles

- **Write for users, not contributors.** Lead with what users will see differently, why it matters, and whether they need to change a setting or workflow after upgrading.
- **Describe observable behavior, not internals.** Never cite Rust/TypeScript types, struct fields, file paths, traits, commit/PR history, or internal architecture. Avoid engineering and UI-implementation jargon (such as *keyframe*, *container*, *scheduler*, *Web Worker*, *structured lists*, *direct row actions*, `全宽卡片`, `代理行`, `引用详情`, `降频重试`).
- **Keep each bullet scannable.** Aim for 2–4 crisp sentences. State the outcome and key caveats, then link to the docs site (`https://docs.srec.rs/<lang>/...`) for detailed procedures instead of pasting full documentation into a release note.
- **Skip unreleased regressions.** A fix for a regression whose cause is in no release (`git tag --contains <sha>` is empty) gets no entry.

## Formatting and alignment

- **Verify real UI labels.** Check `rust-srec/frontend/src/locales/<locale>/messages.po` (and `rust-srec/src-tauri/` for desktop tray items) before naming settings, tabs, buttons, or notification events. Bold UI names consistently; reserve inline code for technical literals (`HTTP_PROXY`, `--retries`, URL patterns, short IDs like `#6c333b6b`).
- **Keep all locales strictly aligned.** Every locale's `unreleased.md` and `vX.Y.Z.md` must cover the same items under the same sections in the same order, with matching links.

## Locale-specific release-note rules

- **Chinese (`zh`)** — in addition to [rust-srec/docs/zh/AGENTS.md](../../../../rust-srec/docs/zh/AGENTS.md):
  - Use `详见[...]` for same-page section anchors (`#升级前须知`, `#录制与恢复`) and `参见[...]` for docs links (`https://docs.srec.rs/zh/...`).
  - Avoid filler tautologies (e.g. “设为直连时直接连接，设为已保存的代理时经由该代理连接”) and UI-layout jargon (`每条代理` / `快捷操作按钮`, not `每个代理行` / `直接操作按钮`).
- **English (`en`)** — in addition to [rust-srec/docs/en/AGENTS.md](../../../../rust-srec/docs/en/AGENTS.md):
  - Use British spelling (`colour`, `cancelled`, `recognising`, `capitalised`), avoid contractions (`cannot`, `does not`), and omit the Oxford comma in simple series (`platform, template and streamer`).
  - Open fix bullets directly with `Fixed ...` or `Prevented ...` (avoid `Fixed an issue where ...`), keep grammatical subjects aligned, and prefer clear user-facing verbs (`using each saved proxy`, `focus the field`, `announce which option was selected`).

## Good vs. avoid examples

| Avoid | Prefer |
| --- | --- |
| 重新设计了 **引擎** 和 **代理** 设置页，统一采用全宽设置卡片与分割列表布局，补充直接操作按钮，支持在代理行内展开查看引用详情。 | **引擎** 和 **代理** 设置页已改用与其他设置页一致的列表布局：每条引擎现在会显示配置摘要和快捷操作按钮，**系统代理** 拥有独立的状态卡片，每条代理也可以按需展开查看正在使用它的各项设置。 |
| 代理页面会列出选用每个已保存代理的渠道，仍被渠道选用的代理不能删除。 | **代理** 页面会列出各代理正在被哪些渠道使用，仍在使用中的代理无法删除。 |
| Fixed an issue where deleting a job preset that a pipeline still uses caused runtime failures. | Prevented deleting or renaming a job preset or workflow still used by a pipeline, which previously caused those pipelines to fail at runtime. |
| Saving changes on a platform settings page now stays on that page. | Saving changes on a platform settings page now keeps you on that page instead of returning to the list. |

## Audit checklist

Before finalizing `unreleased.md` or promoting notes to `vX.Y.Z.md`:

1. Every bullet explains the user-visible outcome first and requires no source-code context to understand.
2. Every UI setting, button, tab, and event name matches the locale's `messages.po` and uses **bold** consistently.
3. Locale style guides (`docs/<lang>/AGENTS.md`) are satisfied with no leftover banned terms, unspaced `**粗体**` in `zh`, or contractions / US spelling / `Fixed an issue where` in `en`.
4. All locales share identical section structure, bullet counts, bullet order, and valid `https://docs.srec.rs/<lang>/...` links (run `pnpm run docs:build` and `pnpm run docs:check` from `rust-srec/docs/`).
