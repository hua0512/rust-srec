# English Documentation Style (`en/`)

Applies to `rust-srec/docs/en/` and English strings in `routes.json`, `src/i18n/en.ts`, and `public/env.example`, extending [docs/AGENTS.md](../AGENTS.md).

## Voice and Prose

- **Plain, direct, active**: Favor concrete verbs and short sentences over formal, bureaucratic, or implementation-heavy wording.
- **Second person**: Address the reader directly as `you`.
- **UI labels**: Verify exact names against `rust-srec/frontend/src/locales/en/messages.po` (and `rust-srec/src-tauri/` for desktop tray labels). Use **bold** consistently for pages, tabs, buttons, settings, and notification events (`**Sessions**`, `**Pipeline Jobs**`, `**Output Folder**`, `**Stream Password**`, `**Remove Input on Success**`), and use `→` for navigation paths (`**Settings → Global → Output Folder**`).
- **Consistency**: Keep terminology aligned across pages (`session`, `part` / `segment`, `action`, `action preset`, `workflow`, `account profile`, `saved proxy`). Avoid switching between internal code names and UI labels without explanation.

## Good vs. Avoid

| Avoid | Prefer |
| --- | --- |
| The feature enables users to perform configuration of upload proxies for individual steps. | Configure a proxy for each upload step under **Proxy**. |
| Fixed an issue where deleting a job preset that a pipeline still uses caused runtime failures. | Prevented deleting or renaming a job preset or workflow still used by a pipeline, which previously caused runtime failures. |
| Saving changes on a platform settings page now stays on that page. | Saving changes on a platform settings page now keeps you on that page instead of returning to the list. |

## Release Notes

For `en/release-notes/`, also follow [the release-notes style guide](../../../.claude/skills/release-rust-srec/references/style.md): British spelling (`colour`, `cancelled`, `recognising`), no contractions (`cannot`, `does not`), no Oxford comma in simple series (`platform, template and streamer`), and direct fix openings (`Fixed ...`, `Prevented ...`).
