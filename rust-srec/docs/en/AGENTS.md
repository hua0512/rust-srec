# English Documentation Style (`en/`)

Applies to `rust-srec/docs/en/` and English strings in `routes.json`, `src/i18n/en.ts`, and `public/env.example`, extending [docs/AGENTS.md](../AGENTS.md).

## Voice and Prose

- **Plain, direct, active**: Favor concrete verbs and short sentences over formal, bureaucratic, or implementation-heavy wording.
- **Second person**: Address the reader directly as `you`.
- **UI labels**: Follow the [shared label checks](../AGENTS.md#prose-craft-and-localization). Use the English names (for example **Recordings**, **Post-processing**, **Output Folder**, **Stream Password**, **Remove Input on Success**) and `→` for navigation paths (**Settings → Global → Output Folder**).
- **Consistency**: Keep terminology aligned across pages (`recording` for one recorded broadcast, which the API and database call a session, `chat`, which the API and database call danmu, `part` / `segment`, `action`, `action preset`, `workflow`, `account profile`, `saved proxy`). Avoid switching between internal code names and UI labels without explanation.

## Good vs. Avoid

| Avoid | Prefer |
| --- | --- |
| The feature enables users to perform configuration of upload proxies for individual steps. | Configure a proxy for each upload step under **Proxy**. |
| Fixed an issue where deleting a job preset that a pipeline still uses caused runtime failures. | Prevented deleting or renaming a job preset or workflow still used by a pipeline, which previously caused runtime failures. |
| Saving changes on a platform settings page now stays on that page. | Saving changes on a platform settings page now keeps you on that page instead of returning to the list. |

## Release Notes

For `en/release-notes/`, follow the [English release-note conventions](../../../.claude/skills/release-rust-srec/references/style.md#locale-specific-release-note-rules).
