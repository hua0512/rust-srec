# Simplified Chinese Documentation Style (`zh/`)

Applies to `rust-srec/docs/zh/` and Chinese strings in `routes.json`, `src/i18n/zh.ts`, and `public/env.zh.example`, extending [docs/AGENTS.md](../AGENTS.md).

## Voice and Prose

Aim for the natural, direct, human register of `src/i18n/zh.ts` and `zh/release-notes/v0.6.0.md`—clear and approachable, neither stiff translationese nor overly casual slang.

- **Think and write in Chinese**: Grasp the meaning first, then write natural Chinese directly instead of translating English clause by clause. Break up nested `……的……的……` chains, turn English passive voice into natural Chinese active or topic-comment phrasing, and pull trailing conditions (`unless`, `even if`, `when`) to the front of the sentence.
- **Pronoun**: Always address the reader as `你`, never `您`.
- **Verify real UI labels**: Check every page, tab, button, setting, and notification event against `rust-srec/frontend/src/locales/zh-CN/messages.po` (and `rust-srec/src-tauri/` for untranslated desktop tray labels). Bold UI names and notification events consistently, and never leave translated UI strings in English (use **录制会话**, **处理任务**, **输出文件夹**, **直播密码**, **弹幕关闭时结束录制**, **成功后移除输入**, **Web 推送**, **低 / 普通 / 高 / 紧急**).
- **Spacing, punctuation, and layout**:
  - Put a single space on each side of inline `**粗体**` adjacent to Chinese characters (`在 **设置 → 全局** 中`), and no extra space next to Chinese punctuation (`，。：；、（`).
  - Use full-width Chinese punctuation (`，。：；（）“”`) in prose (including `<LegacySection>` notices). Avoid half-width `.` or `:` ending Chinese sentences and avoid corner quotes (`「」`).
  - Use `→` (not `>`) in UI navigation paths. Prefer Arabic numerals for technical counts, durations, and limits (`5 秒`, `16 个`, `3 次`).
  - Do not hard-wrap lines inside Chinese paragraphs—line breaks between CJK characters render as stray spaces in rendered HTML.
  - Omit redundant English parentheticals on Chinese headings and UI labels unless disambiguating an API field, config key, or untranslated identifier.

## Good vs. Avoid

| Avoid (mechanical / calqued) | Prefer (natural Chinese) |
| --- | --- |
| 正在进行的下载会采纳以下设置；它不会采纳 `output_folder`。 | 正在进行的下载会即时应用以下变更；`output_folder` 等设置则只对下一次下载生效。 |
| 提交新材料会整体替换材料包，不提交材料的编辑则保留已保存的秘密，界面不返回秘密值。 | 提交新的登录信息会整体替换原有凭据，未提交登录信息的编辑会保留已保存的敏感凭据；列表界面从不返回明文密钥或 Cookie。 |
| 继承的主播使用网站覆盖其 URL 的账号。若有两个网站都覆盖它，更具体的网站优先。 | 采用继承设置的主播会自动使用适用网站匹配其链接的账号；若同时匹配多个网站，更具体的域名优先。 |
| 仅向可信任其以运行后端的操作系统账户身份执行操作的人员和集成授予这些凭据。 | 只有当你信任某位成员或某个外部集成以运行后端的系统账号身份执行操作时，才应向其授予这些凭据。 |
| 删除仍被选用的代理会以 HTTP 409 失败，并在响应中列出这些使用者。 | 试图删除仍被引用的代理会报错并返回 HTTP 409，同时列出所有引用方。 |
| 除非 **默认代理** 设为 **系统代理**，否则更新后它们的连接方式就会改变。 | 如果你的 **默认代理** 当前不是 **系统代理**，更新后它们的连接方式就会随之变化。 |
| 备份年龄或恢复验证间隔超过政策；结束扫描以八天为上限。 | 备份已过期或距上次恢复演练过久；计算下一次停止时间时最多向后扫描 8 天。 |

## Glossary and Recurring Calques

| Concept / English | Preferred Chinese | Avoid |
| --- | --- | --- |
| Session / Sessions page | `会话` / **录制会话** | `场次` |
| Tab | `标签页` | `选项卡` |
| Segment | `分段`（仅在 `分片 MP4` / `fMP4` 或精确 UI 标签 **最大分片大小** 中用 `分片`） | 随意混用 `分片` |
| Pipeline / Workflow / Action / Job preset | 界面与用户指南用 **处理管道** / `后处理` / **工作流** / **操作** / **操作预设**；API 与开发文档按需注明 `处理器` / `流水线` | 同页内无故混用 |
| Account / Credential profile | 用户指南用 `账号配置`（简写 `账号`）；API、参考与开发文档用 `凭据配置` | `账号材料`、`材料包`、`秘密值` |
| Output-root write gate | `输出目录写入保护`（开发文档首次提及可注 `OutputRootGate`） | `写入门`、`写入门控`、`写入门禁`、`写入门键` |
| Revoke | `撤销` | `吊销` |
| systemd unit | `systemd 服务单元` / `服务单元` | 中文正文里裸写 `unit` |
| Remote (rclone / rship) | `远程存储` | 裸词 `远程` 作名词 |
| Desktop app / Post-processing | `桌面应用` / `后处理` | `桌面客户端` / `后期处理` |
| Effective settings / schedule | `生效配置` / `实际生效的时间安排` | `有效设置`（易与 valid 混淆） |
| Worker (user guides) | `工作线程` | 未翻译的 `Worker` |
| `clamp` | `限制在有效范围内` / `修正至下限` / `截断至上限` | `收敛` |
| `fails with <error>` | `因……失败` / `报错并返回……` | `以……失败` |
| `site covers its URL` | `匹配其 URL` / `涵盖其 URL` | `覆盖其 URL`（与 override 冲突） |
| `who uses` / `users` (configs / channels) | `使用该……的设置` / `引用方` | `使用者`、`选用……的……` |
| `reactor` | `调度器` / `Reactor` | `反应堆` |
| `bare` / `unquoted` · `breaking behavior` · JSON `member` | `不带引号` · `不兼容变更` · `字段` | `未引用` · `破坏性行为` · `成员` |
| `end-of-life calendar` · `recovery debt` · `double-charged` | `停止维护时间表` · `未完成的恢复状态` · `重复计入` | `停止支持日历` · `恢复欠账` · `重复收费` |

## Release Notes

For `zh/release-notes/`, also follow [the release-notes style guide](../../../.claude/skills/release-rust-srec/references/style.md) (use `详见[...]` for same-page section links and `参见[...]` for docs links, and keep strict section and bullet parity with `en/release-notes/`).
