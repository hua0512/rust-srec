# Release Notes Writing Style

Use this guide when adding, editing, or auditing entries in `rust-srec/docs/<lang>/release-notes/unreleased.md` and versioned `vX.Y.Z.md` pages.

Use the [shared UI label guidance](../../../../rust-srec/docs/AGENTS.md#prose-craft-and-localization) and the affected locale's writing guide for terminology and punctuation. For a routine entry, apply these conventions to that entry and any related bullets. See the [audit scope](#audit-checklist) for full release preparation.

## Core principles

- **Write for users, not contributors.** Lead with what users will see differently, why it matters, and whether they need to change a setting or workflow after upgrading.
- **Describe observable behavior, not internals.** Never cite Rust/TypeScript types, struct fields, file paths, traits, commit/PR history, or internal architecture. Avoid engineering and UI-implementation jargon (such as *keyframe*, *container*, *scheduler*, *Web Worker*, *structured lists*, *direct row actions*, `全宽卡片`, `代理行`, `引用详情`, `降频重试`).
- **Keep each bullet scannable.** Aim for 1–2 crisp sentences (up to 3 only for **Before you upgrade** / **升级前须知** items that require user action). State what changed, why it matters, and key caveats, then link to the docs site (`https://docs.srec.rs/<lang>/...`) for detailed procedures and full option lists instead of pasting documentation into a release note.
- **Skip UI inventories and routine chrome.** Summarize a redesigned page or new feature by what users can now do, not by cataloging every button, tab, sidebar group, card count, hover tooltip, badge, preset name, spacing tweak, or standard save/discard bar. Users will see routine layout details as soon as they open the page.
- **Treat unreleased work as one release.** Before omitting a regression, [verify the release baseline](../SKILL.md#release-baseline). Skip a fix only when its cause is confirmed unreleased. Fold follow-ups into the original staged bullet and update any earlier mentions of renamed UI labels. State required actions once under **Before you upgrade** / **升级前须知** and link back to that section.

## Formatting and alignment

- **Verify real UI labels.** Bold UI names consistently and reserve inline code for technical literals (`HTTP_PROXY`, `--retries`, URL patterns, short IDs like `#6c333b6b`).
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
| 重新设计了 **设置** 界面：打开后左侧边栏切换为专属导航，按 **录制配置**、**系统** 和 **偏好设置** 分组并提供 **返回应用**；**全局设置** 拆分为五个标签页，新增实时路径预览、可点击变量、格式快捷选项及底部 **放弃更改** 与 **保存更改** 操作条；其他设置页同步统一排版与间距。 | 重新设计了 **设置** 界面：左侧边栏切换为设置专属导航，**语言** 合并进 **外观与语言**；**全局设置** 拆分为多个标签页，并新增 **示例输出** 实时路径预览与可点击追加的 **文件名模板** 变量。 |
| Redesigned **Backup & Restore** with a compact **Local File Backup** card: alongside **Select File** and **Export JSON**, you can now drag and drop `.json` files, invalid files show an immediate error, and a notice warns that backups store cookies and credentials in plain text. | Redesigned the **Backup & Restore** settings page to support drag-and-drop `.json` imports, upfront validation for invalid files and a clear reminder that exported backups contain cookies and credentials in plain text. |

## Audit checklist

For routine edits to `unreleased.md`, check the affected entries and related labels, bilingual alignment and links. Apply the [docs validation rules](../../../../rust-srec/docs/AGENTS.md#commands-and-validation) to the changed material.

For a requested full audit or promotion to `vX.Y.Z.md`, review the complete set of entries against these criteria. During release preparation, run the [preparation checks](prepare.md#validate-and-finish-preparation) once on the final content.

1. Every bullet explains the user-visible outcome first and requires no source-code context to understand.
2. Bullets stay concise (1–2 sentences; up to 3 for upgrade notices) without UI-spec inventories, pasted feature manuals, or repeated upgrade caveats.
3. Unreleased follow-up PRs are consolidated into their original bullets, unreleased regressions are omitted, and earlier staged entries match any later UI label renames.
4. UI names match the corresponding locale catalog or desktop translations and use **bold** consistently.
5. Locale style guides (`docs/<lang>/AGENTS.md`) are satisfied with no leftover banned terms, unspaced `**粗体**` in `zh`, or contractions / US spelling / `Fixed an issue where` in `en`.
6. Locales share section structure, bullet counts, order and valid localized links to `https://docs.srec.rs/<lang>/...`.
