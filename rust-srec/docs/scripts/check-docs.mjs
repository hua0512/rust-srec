import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const DOCS_ROOT = path.resolve(__dirname, '..')
const DIST_ROOT = path.join(DOCS_ROOT, 'dist')
const LOCALES_PATH = path.join(DOCS_ROOT, 'locales.json')
const REQUIRE_DIST = process.argv.includes('--require-dist')

const errors = []
const warnings = []

function walkMarkdown(dir, base = dir) {
  const results = []
  if (!fs.existsSync(dir)) return results
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      results.push(...walkMarkdown(full, base))
    } else if (entry.isFile() && entry.name.endsWith('.md') && entry.name !== 'AGENTS.md') {
      results.push({
        full,
        rel: path.relative(base, full).replace(/\\/g, '/'),
      })
    }
  }
  return results.sort((a, b) => a.rel.localeCompare(b.rel))
}

function walkSourceFiles(dir, results = []) {
  if (!fs.existsSync(dir)) return results
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      walkSourceFiles(full, results)
    } else if (entry.isFile() && /\.(?:ts|tsx)$/.test(entry.name)) {
      results.push(full)
    }
  }
  return results
}

function loadLocaleConfig() {
  if (!fs.existsSync(LOCALES_PATH)) {
    errors.push('locales.json not found.')
    return { locales: [], defaultLocale: 'en' }
  }
  const parsed = JSON.parse(fs.readFileSync(LOCALES_PATH, 'utf8'))
  if (!Array.isArray(parsed)) {
    errors.push('locales.json must be an array.')
    return { locales: [], defaultLocale: 'en' }
  }
  const locales = parsed
    .map((entry) => entry?.code)
    .filter((code) => typeof code === 'string' && fs.existsSync(path.join(DOCS_ROOT, code)))
    .sort()
  const defaultLocale = parsed.find((entry) => entry?.default)?.code ?? 'en'
  return { locales, defaultLocale }
}

function parseVersionTuple(filename) {
  const m = filename.match(/^v(\d+)\.(\d+)\.(\d+)\.md$/)
  if (!m) return null
  return [Number(m[1]), Number(m[2]), Number(m[3])]
}

function isModernReleaseNote(filename) {
  if (filename === 'unreleased.md') return true
  const ver = parseVersionTuple(filename)
  if (!ver) return false
  // Enforce strict parity & zh style on v0.8.0 and later.
  return ver[0] > 0 || ver[1] >= 8
}

function sectionBulletCounts(lines) {
  const counts = []
  let current = 0
  for (const line of lines) {
    if (line.startsWith('## ')) {
      counts.push(current)
      current = 0
    } else if (line.startsWith('- ')) {
      current += 1
    }
  }
  counts.push(current)
  return counts
}

// 1. Multi-language page tree parity (compared against `en`)
const { locales, defaultLocale } = loadLocaleConfig()
if (!locales.includes('en')) {
  errors.push('Canonical locale directory `en/` not found or missing from locales.json.')
}

const filesByLocale = new Map()
for (const locale of locales) {
  filesByLocale.set(locale, walkMarkdown(path.join(DOCS_ROOT, locale)))
}

const enRelSet = new Set((filesByLocale.get('en') ?? []).map((f) => f.rel))
for (const locale of locales) {
  if (locale === 'en') continue
  const localeRelSet = new Set((filesByLocale.get(locale) ?? []).map((f) => f.rel))
  for (const rel of enRelSet) {
    if (!localeRelSet.has(rel)) {
      errors.push(`[parity] Missing page in ${locale}/: ${rel}`)
    }
  }
  for (const rel of localeRelSet) {
    if (!enRelSet.has(rel)) {
      errors.push(`[parity] Extra page in ${locale}/ not present in en/: ${rel}`)
    }
  }
}

// 2. Release-notes heading & bullet parity across locales (unreleased.md & >= v0.8.0)
const enReleaseDir = path.join(DOCS_ROOT, 'en', 'release-notes')
if (fs.existsSync(enReleaseDir)) {
  const rnFiles = fs
    .readdirSync(enReleaseDir)
    .filter((name) => name.endsWith('.md') && isModernReleaseNote(name))
    .sort()

  for (const name of rnFiles) {
    const enLines = fs.readFileSync(path.join(enReleaseDir, name), 'utf8').split(/\r?\n/)
    const enHeadings = enLines.filter((l) => l.startsWith('#')).length
    const enCounts = sectionBulletCounts(enLines)

    for (const locale of locales) {
      if (locale === 'en') continue
      const targetPath = path.join(DOCS_ROOT, locale, 'release-notes', name)
      if (!fs.existsSync(targetPath)) continue
      const lines = fs.readFileSync(targetPath, 'utf8').split(/\r?\n/)
      const headings = lines.filter((l) => l.startsWith('#')).length
      const counts = sectionBulletCounts(lines)
      if (headings !== enHeadings) {
        errors.push(`[release-notes] Heading count mismatch in ${locale}/release-notes/${name}: expected ${enHeadings}, got ${headings}`)
      }
      if (counts.join(',') !== enCounts.join(',')) {
        errors.push(`[release-notes] Section bullet counts mismatch in ${locale}/release-notes/${name}: expected [${enCounts.join(', ')}], got [${counts.join(', ')}]`)
      }
    }
  }
}

// 3. Simplified Chinese (`zh/`) style guardrails
const zhBanned = [
  [/您/, 'use 你 instead of 您'],
  [/场次/, 'use 会话 instead of 场次'],
  [/选项卡/, 'use 标签页 instead of 选项卡'],
  [/写入门(?:控|禁|键)?/, 'use 输出目录写入保护 instead of 写入门*'],
  [/反应堆/, 'use 调度器 / Reactor instead of 反应堆'],
  [/收敛/, 'avoid 收敛 (use 限制/截断/收尾)'],
  [/吊销/, 'use 撤销 instead of 吊销'],
  [/重复收费/, 'mistranslation of double-charged'],
  [/随行保存/, 'calque of stored alongside'],
  [/停止支持日历/, 'use 停止维护时间表'],
  [/零百分比/, 'use 进度为 0%'],
  [/破坏性行为/, 'use 不兼容变更'],
  [/桌面客户端/, 'use 桌面应用'],
  [/后期处理/, 'use 后处理'],
  [/材料包|账号材料|秘密值|秘密材料|已保存的秘密/, 'avoid 材料/秘密 calques'],
  [/[「」]/, 'use “” instead of 「」'],
  [/恢复欠账/, 'calque of recovery debt'],
  [/两段有名分量/, 'calque of two named components'],
]

const CJK = /[\u4e00-\u9fff]/
const CJK_WRAP_END = /[\u4e00-\u9fff，、：；]$/
const CJK_WRAP_START = /^[\u4e00-\u9fff`*]/
const BLOCK_PREFIX = /^(?:#|\||-|\*|>|:::|<|```|\d+\.)/

function checkZhMarkdownFile(fullPath, displayRel) {
  const lines = fs.readFileSync(fullPath, 'utf8').split(/\r?\n/)
  let inCode = false
  for (let idx = 0; idx < lines.length; idx++) {
    const line = lines[idx]
    const trimmed = line.trim()
    if (trimmed.startsWith('```')) {
      inCode = !inCode
      continue
    }
    if (inCode) continue

    const prose = line
      .replace(/\{#[^}]+\}/g, '')
      .replace(/id="[^"]+"/g, '')
      .replace(/\]\([^)]+\)/g, ']()')
      .replace(/`[^`]+`/g, '``')

    for (const [re, reason] of zhBanned) {
      if (re.test(prose)) {
        errors.push(`[zh-style] ${displayRel}:${idx + 1} (${reason}): ${trimmed.slice(0, 90)}`)
      }
    }

    if (line.includes('此节内容已移至') && line.trimEnd().endsWith('.')) {
      errors.push(`[zh-style] ${displayRel}:${idx + 1} (use full-width 。 in LegacySection): ${trimmed.slice(0, 90)}`)
    }

    for (const match of line.matchAll(/\*\*[^*]+\*\*/g)) {
      const start = match.index
      const end = start + match[0].length
      if (start > 0 && CJK.test(line[start - 1])) {
        errors.push(`[zh-bold-spacing] ${displayRel}:${idx + 1} missing space before ${match[0]}`)
      }
      if (end < line.length && CJK.test(line[end])) {
        errors.push(`[zh-bold-spacing] ${displayRel}:${idx + 1} missing space after ${match[0]}`)
      }
    }

    if (idx + 1 < lines.length) {
      const nextTrimmed = lines[idx + 1].trim()
      if (
        trimmed &&
        nextTrimmed &&
        !BLOCK_PREFIX.test(trimmed) &&
        !BLOCK_PREFIX.test(nextTrimmed) &&
        CJK_WRAP_END.test(trimmed) &&
        CJK_WRAP_START.test(nextTrimmed)
      ) {
        errors.push(`[zh-hard-wrap] ${displayRel}:${idx + 1} mid-sentence line wrap: ${trimmed.slice(-15)} | ${nextTrimmed.slice(0, 15)}`)
      }
    }
  }
}

for (const file of filesByLocale.get('zh') ?? []) {
  const isArchivedRn =
    file.rel.startsWith('release-notes/') &&
    file.rel !== 'release-notes/index.md' &&
    !isModernReleaseNote(path.basename(file.rel))
  if (isArchivedRn) continue
  checkZhMarkdownFile(file.full, `zh/${file.rel}`)
}

for (const extraRel of ['src/i18n/zh.ts', 'public/env.zh.example']) {
  const full = path.join(DOCS_ROOT, extraRel)
  if (!fs.existsSync(full)) continue
  const lines = fs.readFileSync(full, 'utf8').split(/\r?\n/)
  for (let idx = 0; idx < lines.length; idx++) {
    const line = lines[idx]
    for (const [re, reason] of zhBanned) {
      if (re.test(line)) {
        errors.push(`[zh-style] ${extraRel}:${idx + 1} (${reason}): ${line.trim().slice(0, 90)}`)
      }
    }
  }
}

// 4. UI components, layouts, and pages must use locale dictionaries, not binary `isZh` or `locale === 'zh'`
for (const dirRel of ['src/components', 'src/layouts', 'src/pages']) {
  const absDir = path.join(DOCS_ROOT, dirRel)
  for (const full of walkSourceFiles(absDir).sort()) {
    const content = fs.readFileSync(full, 'utf8')
    const rel = path.relative(DOCS_ROOT, full).replace(/\\/g, '/')
    if (/\bisZh\b/.test(content) || /\blocale\s*===\s*['"]zh['"]/.test(content)) {
      errors.push(`[ui-i18n] ${rel} uses hardcoded Chinese branch; use src/i18n/ copies via useI18n() instead`)
    }
  }
}

// 5. Built HTML fragment anchors & AGENTS.md exclusion check
if (!fs.existsSync(DIST_ROOT)) {
  const msg = 'dist/ not found; run `pnpm run docs:build` first to verify built HTML anchors and sitemap.'
  if (REQUIRE_DIST) {
    errors.push(`[dist] ${msg}`)
  } else {
    warnings.push(`[dist] ${msg}`)
  }
} else {
  // Ensure no AGENTS pages leaked into dist or sitemap
  function findAgentsHtml(dir) {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name)
      if (entry.isDirectory()) {
        findAgentsHtml(full)
      } else if (/AGENTS/i.test(entry.name)) {
        errors.push(`[dist] AGENTS file leaked into build output: ${path.relative(DIST_ROOT, full)}`)
      }
    }
  }
  findAgentsHtml(DIST_ROOT)

  const sitemapPath = path.join(DIST_ROOT, 'sitemap.xml')
  if (fs.existsSync(sitemapPath) && /AGENTS/i.test(fs.readFileSync(sitemapPath, 'utf8'))) {
    errors.push('[dist] AGENTS URL leaked into sitemap.xml')
  }

  const htmlIdsCache = new Map()
  function getHtmlIds(htmlPath) {
    if (!htmlIdsCache.has(htmlPath)) {
      if (!fs.existsSync(htmlPath)) {
        htmlIdsCache.set(htmlPath, null)
      } else {
        const html = fs.readFileSync(htmlPath, 'utf8')
        const ids = new Set()
        for (const m of html.matchAll(/\bid="([^"]+)"/g)) {
          ids.add(m[1])
        }
        htmlIdsCache.set(htmlPath, ids)
      }
    }
    return htmlIdsCache.get(htmlPath)
  }

  function toDistHtmlRel(targetLocale, slugPath) {
    const prefix = targetLocale === defaultLocale ? '' : `${targetLocale}/`
    const cleanSlug = slugPath.replace(/^\/+|\/+$/g, '').replace(/\/index$/, '')
    if (!cleanSlug) return `${prefix}index.html`
    if (fs.existsSync(path.join(DOCS_ROOT, targetLocale, `${cleanSlug}.md`))) {
      return `${prefix}${cleanSlug}.html`
    }
    if (fs.existsSync(path.join(DOCS_ROOT, targetLocale, cleanSlug, 'index.md'))) {
      return `${prefix}${cleanSlug}/index.html`
    }
    return `${prefix}${cleanSlug}.html`
  }

  function resolveTargetHtmlRel(sourceFile, sourceLocale, targetPath) {
    const sitePrefix = 'https://docs.srec.rs/'
    if (targetPath.startsWith('http://') || targetPath.startsWith('https://')) {
      if (!targetPath.startsWith(sitePrefix)) return null
      const sub = targetPath.slice(sitePrefix.length).replace(/\/$/, '')
      const firstSeg = sub.split('/')[0]
      if (locales.includes(firstSeg)) {
        const rest = sub.slice(firstSeg.length).replace(/^\//, '')
        return toDistHtmlRel(firstSeg, rest)
      }
      return toDistHtmlRel(defaultLocale, sub)
    }

    if (targetPath === '') {
      const rel = path
        .relative(path.join(DOCS_ROOT, sourceLocale), sourceFile)
        .replace(/\\/g, '/')
        .replace(/\.md$/, '')
      return toDistHtmlRel(sourceLocale, rel)
    }

    if (/\.(?:yml|yaml|sh|ps1|example|png|jpe?g|webp|svg|txt|json)$/i.test(targetPath)) {
      return null
    }

    if (targetPath.startsWith('/')) {
      const sub = targetPath.slice(1).replace(/\/$/, '').replace(/\.md$/, '')
      const firstSeg = sub.split('/')[0]
      if (locales.includes(firstSeg)) {
        const rest = sub.slice(firstSeg.length).replace(/^\//, '')
        return toDistHtmlRel(firstSeg, rest)
      }
      return toDistHtmlRel(sourceLocale, sub)
    }

    const resolved = path.resolve(path.dirname(sourceFile), targetPath)
    const localeDir = path.join(DOCS_ROOT, sourceLocale)
    const relFromLocale = path.relative(localeDir, resolved).replace(/\\/g, '/')
    if (relFromLocale.startsWith('..')) return null
    return toDistHtmlRel(sourceLocale, relFromLocale.replace(/\.md$/, ''))
  }

  let checkedAnchors = 0
  for (const locale of locales) {
    for (const file of filesByLocale.get(locale) ?? []) {
      const lines = fs.readFileSync(file.full, 'utf8').split(/\r?\n/)
      let inCode = false
      for (let idx = 0; idx < lines.length; idx++) {
        const line = lines[idx]
        if (line.trim().startsWith('```')) {
          inCode = !inCode
          continue
        }
        if (inCode) continue

        const cleanLine = line.replace(/`[^`]+`/g, '')
        for (const m of cleanLine.matchAll(/\]\(([^)#\s]*)#([^)\s]+)\)/g)) {
          const targetPath = m[1]
          let frag
          try {
            frag = decodeURIComponent(m[2])
          } catch {
            frag = m[2]
          }
          const htmlRel = resolveTargetHtmlRel(file.full, locale, targetPath)
          if (!htmlRel) continue
          const ids = getHtmlIds(path.join(DIST_ROOT, htmlRel))
          checkedAnchors += 1
          if (ids === null) {
            errors.push(`[anchor] ${locale}/${file.rel}:${idx + 1} missing built page ${htmlRel} (for #${frag})`)
          } else if (!ids.has(frag)) {
            errors.push(`[anchor] ${locale}/${file.rel}:${idx + 1} broken anchor #${frag} in ${htmlRel}`)
          }
        }
      }
    }
  }
  console.log(`Checked ${checkedAnchors} fragment anchors across built HTML (${locales.join(', ')}).`)
}

for (const w of warnings) {
  console.warn(`WARN: ${w}`)
}

if (errors.length > 0) {
  console.error(`\nFound ${errors.length} documentation issue(s):`)
  for (const e of errors) {
    console.error(`  - ${e}`)
  }
  process.exit(1)
}

console.log(`docs-check passed across ${locales.length} locales (${locales.join(', ')}): ${enRelSet.size} pages/locale.`)
