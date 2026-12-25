#!/usr/bin/env node
// Bump the single rust-srec "app version".
//
// Source of truth: root Cargo.toml [workspace.package].version
// This flows into:
// - rust-srec/Cargo.toml (version.workspace = true)
// - rust-srec/desktop-host/Cargo.toml (version.workspace = true)
//
// The desktop packages take their version from rust-srec/desktop/package.json,
// which this script changes as well.
//
// After bumping, runs `cargo update --workspace` so Cargo.lock carries the new
// workspace-member versions; release builds use `--locked` and fail otherwise.
//
// Optional docs scaffolding (`--docs`) also:
// - creates versioned release note pages under rust-srec/docs/en|zh/release-notes/
// - makes the new version the Latest entry in the release-notes indexes and
//   moves the previous one to the archive
// - adds the new version to rust-srec/docs/routes.json release-notes section
// - updates rust-srec/docs/release-notes.md guide links
// - replaces rust-srec/docs/release-notes-body.md with a placeholder for the
//   new version (kept as is when it already describes that version)
// - updates the pinned `VERSION=vX.Y.Z` install examples
//
// Edits are textual so the surrounding formatting stays unchanged, and running
// the script again for the same version leaves curated content alone.
//
// Pass `--from-latest` to seed the localized release-note pages from the latest
// existing version files before converting them into placeholders.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

function die(msg) {
  process.stderr.write(`${msg}\n`);
  process.exit(1);
}

function isSemver(v) {
  return /^\d+\.\d+\.\d+$/.test(v);
}

function compareSemver(a, b) {
  const aParts = a.split('.').map(Number);
  const bParts = b.split('.').map(Number);

  for (let i = 0; i < 3; i += 1) {
    if (aParts[i] !== bParts[i]) {
      return aParts[i] - bParts[i];
    }
  }

  return 0;
}

function readText(filePath) {
  return fs.readFileSync(filePath, 'utf8');
}

function writeMaybe(filePath, content, dryRun) {
  if (dryRun) {
    process.stdout.write(`[dry-run] Would update ${path.relative(process.cwd(), filePath)}\n`);
    return;
  }

  fs.writeFileSync(filePath, content, 'utf8');
}

function ensureDir(dirPath, dryRun) {
  if (fs.existsSync(dirPath)) {
    return;
  }

  if (dryRun) {
    process.stdout.write(`[dry-run] Would create directory ${path.relative(process.cwd(), dirPath)}\n`);
    return;
  }

  fs.mkdirSync(dirPath, { recursive: true });
}

function setWorkspacePackageVersion(cargoTomlText, version) {
  const header = '[workspace.package]';
  const headerIdx = cargoTomlText.indexOf(header);
  if (headerIdx === -1) {
    die('Missing [workspace.package] in root Cargo.toml');
  }

  const afterHeaderIdx = headerIdx + header.length;
  const rest = cargoTomlText.slice(afterHeaderIdx);
  const nextSectionOffset = rest.search(/^\[/m);
  const sectionEndIdx =
    nextSectionOffset === -1
      ? cargoTomlText.length
      : afterHeaderIdx + nextSectionOffset;

  const section = cargoTomlText.slice(afterHeaderIdx, sectionEndIdx);
  const versionLineRe = /^version\s*=\s*"[^"]+"\s*$/m;

  let newSection;
  if (versionLineRe.test(section)) {
    newSection = section.replace(versionLineRe, `version = "${version}"`);
  } else {
    // Insert version immediately after the section header for readability.
    const prefix = section.startsWith('\r\n')
      ? '\r\n'
      : section.startsWith('\n')
        ? '\n'
        : '\n';
    newSection = `${prefix}version = "${version}"${section}`;
  }

  return (
    cargoTomlText.slice(0, afterHeaderIdx) +
    newSection +
    cargoTomlText.slice(sectionEndIdx)
  );
}

function setPackageVersion(packageJsonText, version) {
  const versionLineRe = /^(  "version": ")[^"]+(",?)$/m;
  if (!versionLineRe.test(packageJsonText)) {
    die('Missing "version" in rust-srec/desktop/package.json');
  }
  return packageJsonText.replace(
    versionLineRe,
    (_line, before, after) => `${before}${version}${after}`,
  );
}

// Keep Cargo.lock in step with the bumped [workspace.package].version. The
// release workflows build with `--locked`, so a lockfile still pinning the old
// workspace-member versions fails the build. `cargo update --workspace` rewrites
// only the workspace members (rust-srec, rust-srec-desktop-host) and leaves external
// dependencies at their locked versions.
function syncCargoLock(repoRoot, dryRun) {
  if (dryRun) {
    process.stdout.write('[dry-run] Would run `cargo update --workspace` to sync Cargo.lock\n');
    return;
  }

  try {
    execFileSync('cargo', ['update', '--workspace'], { cwd: repoRoot, stdio: 'inherit' });
  } catch {
    process.stderr.write(
      'WARNING: `cargo update --workspace` failed (cargo missing or offline). ' +
        'Run it manually and commit Cargo.lock before tagging — release builds use --locked.\n'
    );
  }
}

function listVersionedReleaseNoteFiles(dirPath) {
  if (!fs.existsSync(dirPath)) {
    return [];
  }

  return fs
    .readdirSync(dirPath, { withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => entry.name)
    .filter((name) => /^v\d+\.\d+\.\d+\.md$/.test(name))
    .map((name) => ({
      fileName: name,
      version: name.slice(1, -3),
      fullPath: path.join(dirPath, name),
    }))
    .sort((a, b) => compareSemver(b.version, a.version));
}

function findLatestVersionedReleaseNote(dirPath) {
  return listVersionedReleaseNoteFiles(dirPath)[0] ?? null;
}

function scaffoldReleaseNoteContent(templateText, version) {
  return templateText
    .replace(/##\s+`v\d+\.\d+\.\d+`/, `## \`v${version}\``)
    .replace(
      /This update focuses on [^\n]+/,
      'Release summary placeholder. Replace this paragraph with the final high-level summary for the release.'
    )
    .replace(
      /这个版本的重点不在[^\n]+/,
      '发布摘要占位。请将这一段替换为该版本的最终高层总结。'
    )
    .replace(
      /## Highlights[\s\S]*?## Behavior changes \/ review before upgrading/,
      `## Highlights\n\n- Add the most user-visible change here\n- Add the biggest behavior or compatibility change here\n- Add one more important improvement here\n\n## Behavior changes / review before upgrading`
    )
    .replace(
      /## 重点更新[\s\S]*?## 升级前建议重点关注/,
      `## 重点更新\n\n- 在这里补充最值得用户关注的版本变化\n- 在这里补充最大的行为变化或兼容性影响\n- 在这里补充另一个重要改进\n\n## 升级前建议重点关注`
    )
    .replace(
      /## Maintenance[\s\S]*/,
      `## Maintenance\n- Update this section with dependency, CI, or tooling changes\n`
    )
    .replace(
      /## 其他改进[\s\S]*/,
      `## 其他改进\n\n### 录制、处理链与性能\n- 在这里补充录制链或性能方向的改进\n\n### 工程与维护\n- 在这里补充依赖、CI 或工具链更新\n\n## 总结\n\n- 在这里补充适合发布说明收尾的总结\n`
    );
}

function defaultEnglishReleaseNoteTemplate(version) {
  return `# Release Notes

## \`v${version}\`

Release summary placeholder. Replace this paragraph with the final high-level summary for the release.

## Highlights

- Add the most user-visible change here
- Add the biggest behavior or compatibility change here
- Add one more important improvement here

## Behavior changes / review before upgrading

- Add the most important upgrade warning here
- Add any compatibility or migration note here

## Improvements

### Recording, pipeline, and processing
- Add recording or processing improvements here

### Frontend
- Add frontend changes here

### Notifications and visibility
- Add notification or API visibility updates here

### Platform support
- Add platform-specific changes here

## Maintenance
- Update this section with dependency, CI, or tooling changes
`;
}

function defaultChineseReleaseNoteTemplate(version) {
  return `# 更新日志

## \`v${version}\`

发布摘要占位。请将这一段替换为该版本的最终高层总结。

## 重点更新

- 在这里补充最值得用户关注的版本变化
- 在这里补充最大的行为变化或兼容性影响
- 在这里补充另一个重要改进

## 升级前建议重点关注

- 在这里补充最重要的升级提醒
- 在这里补充兼容性或迁移注意事项

## 其他改进

### 录制、处理链与性能
- 在这里补充录制链或性能方向的改进

### 工程与维护
- 在这里补充依赖、CI 或工具链更新

## 总结

- 在这里补充适合发布说明收尾的总结
`;
}

// Point every release page reference at `version`, keeping its locale prefix
// (`/en/`, `/zh/` or none) and any `.md` suffix.
function retargetReleaseLinks(text, version) {
  return text.replace(/(release-notes\/v)\d+\.\d+\.\d+/g, `$1${version}`);
}

// The GitHub release body is published verbatim, so a body left over from the
// previous release is replaced with an obvious placeholder rather than
// retargeted. A body that already describes `version` is curated content and
// only has its links retargeted.
function scaffoldReleaseBody(bodyText, version) {
  if (bodyText.startsWith(`## rust-srec v${version}\n`)) {
    return retargetReleaseLinks(bodyText, version);
  }

  return `## rust-srec v${version}

Release summary placeholder. Replace this section with the final GitHub Release body.

### Highlights
- Add the most user-visible change here
- Add one more important improvement here

### Upgrade notes
Add compatibility or migration guidance here, or state that none is required.

Full release notes: https://docs.srec.rs/en/release-notes/v${version} · 中文版：https://docs.srec.rs/zh/release-notes/v${version}
`;
}

function updateReleaseNotesGuide(templateText, version) {
  return retargetReleaseLinks(
    templateText.replace(/`v\d+\.\d+\.\d+`/g, `\`v${version}\``),
    version,
  );
}

const LATEST_BADGE_RE = / <Badge type="tip" text="[^"]*" \/>/;

// Make `version` the Latest entry and move the previous Latest entry, without
// its badge, to the top of the archive. The badge keeps its localized text.
// When `version` is already Latest, its curated summary is left alone.
function upsertLatestReleaseIndex(indexText, version, draftSummary) {
  const sectionRe =
    /^(##[ \t]+(?:Latest release|最新版本)[ \t]*)\n([\s\S]*?)^(##[ \t]+(?:Archive|历史版本)[ \t]*)\n/m;
  const match = indexText.match(sectionRe);
  if (!match) {
    die('Release notes index is missing Latest/Archive sections');
  }

  const [, latestHeading, latestBody, archiveHeading] = match;
  const entry = `- [\`v${version}\`](./v${version}.md)`;
  const currentLatest = latestBody
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find((line) => line.startsWith('- [`v'));
  if (currentLatest?.startsWith(entry)) {
    return indexText;
  }

  const badge = currentLatest?.match(LATEST_BADGE_RE)?.[0] ?? '';
  const archived = currentLatest ? `\n${currentLatest.replace(LATEST_BADGE_RE, '')}\n` : '';
  return indexText.replace(
    sectionRe,
    () => `${latestHeading}\n\n${entry}${badge} — ${draftSummary}\n\n${archiveHeading}\n${archived}`,
  );
}

// Insert a `vX.Y.Z` entry into `rust-srec/docs/routes.json` under the
// `release-notes` section just before the current newest `vX.Y.Z` entry so
// the sidebar stays in descending order. routes.json keeps each sidebar entry
// on one line; the newest entry's line is copied so the rest of the file keeps
// its formatting. The operation is idempotent once the version link is present.
function ensureVersionInRoutes(routesJsonText, version) {
  const findReleaseItems = (text) =>
    JSON.parse(text).navSections?.find((s) => s.id === 'release-notes')?.items;

  const items = findReleaseItems(routesJsonText);
  if (!Array.isArray(items)) {
    die('Could not find release-notes section in rust-srec/docs/routes.json');
  }

  const versionLink = `/release-notes/v${version}`;
  if (items.some((item) => item.link === versionLink)) {
    return routesJsonText;
  }

  const newest = items.find((item) => /^\/release-notes\/v\d+\.\d+\.\d+$/.test(item.link ?? ''));
  if (!newest) {
    die('rust-srec/docs/routes.json has no versioned release-notes entry to insert before');
  }

  const lines = routesJsonText.split('\n');
  const lineIdx = lines.findIndex((line) => line.includes(`"link": "${newest.link}"`));
  if (lineIdx === -1) {
    die(`Could not find the line for ${newest.link} in rust-srec/docs/routes.json`);
  }

  const newestLabel = newest.link.slice('/release-notes/'.length);
  const newLine = lines[lineIdx]
    .replaceAll(newest.link, versionLink)
    .replaceAll(`"${newestLabel}"`, `"v${version}"`)
    .replace(/,?\s*$/, ',');
  lines.splice(lineIdx, 0, newLine);
  const updated = lines.join('\n');

  const updatedItems = findReleaseItems(updated);
  const inserted = updatedItems?.find((item) => item.link === versionLink);
  if (
    updatedItems?.length !== items.length + 1 ||
    inserted?.labels?.en !== `v${version}` ||
    inserted?.labels?.zh !== `v${version}`
  ) {
    die(`Could not insert ${versionLink} into rust-srec/docs/routes.json; its ${newest.link} entry must be on one line`);
  }

  return updated;
}

const PINNED_VERSION_FILES = [
  'rust-srec/docs/en/getting-started/docker.md',
  'rust-srec/docs/zh/getting-started/docker.md',
  'rust-srec/docs/en/operations/upgrading.md',
  'rust-srec/docs/zh/operations/upgrading.md',
  'rust-srec/docs/public/install.sh',
];

// Install and upgrade examples pin the current release with `VERSION=vX.Y.Z`.
function updatePinnedInstallVersions(repoRoot, version, dryRun) {
  for (const relPath of PINNED_VERSION_FILES) {
    const filePath = path.join(repoRoot, relPath);
    const text = readText(filePath);
    const updated = text.replace(/VERSION=v\d+\.\d+\.\d+/g, `VERSION=v${version}`);
    if (updated === text && !text.includes(`VERSION=v${version}`)) {
      process.stderr.write(`warning: no VERSION=vX.Y.Z example found in ${relPath}\n`);
      continue;
    }
    if (updated !== text) {
      writeMaybe(filePath, updated, dryRun);
    }
  }
}

function updateDocsForVersion(repoRoot, version, dryRun, fromLatest) {
  const docsRoot = path.join(repoRoot, 'rust-srec', 'docs');
  const enReleaseDir = path.join(docsRoot, 'en', 'release-notes');
  const zhReleaseDir = path.join(docsRoot, 'zh', 'release-notes');
  const enIndexPath = path.join(enReleaseDir, 'index.md');
  const zhIndexPath = path.join(zhReleaseDir, 'index.md');
  const routesPath = path.join(docsRoot, 'routes.json');
  const releaseNotesGuidePath = path.join(docsRoot, 'release-notes.md');
  const releaseNotesBodyPath = path.join(docsRoot, 'release-notes-body.md');
  const newEnPath = path.join(enReleaseDir, `v${version}.md`);
  const newZhPath = path.join(zhReleaseDir, `v${version}.md`);

  ensureDir(enReleaseDir, dryRun);
  ensureDir(zhReleaseDir, dryRun);

  const latestEn = fromLatest ? findLatestVersionedReleaseNote(enReleaseDir) : null;
  const latestZh = fromLatest ? findLatestVersionedReleaseNote(zhReleaseDir) : null;

  if (fromLatest && (!latestEn || !latestZh)) {
    die('Expected existing localized release note templates in rust-srec/docs/en|zh/release-notes');
  }

  if (!fs.existsSync(newEnPath)) {
    const content = fromLatest
      ? scaffoldReleaseNoteContent(readText(latestEn.fullPath), version)
      : defaultEnglishReleaseNoteTemplate(version);
    writeMaybe(newEnPath, content, dryRun);
  }

  if (!fs.existsSync(newZhPath)) {
    const content = fromLatest
      ? scaffoldReleaseNoteContent(readText(latestZh.fullPath), version)
      : defaultChineseReleaseNoteTemplate(version);
    writeMaybe(newZhPath, content, dryRun);
  }

  const enIndex = upsertLatestReleaseIndex(
    readText(enIndexPath),
    version,
    'draft release notes for the next rust-srec release',
  );
  writeMaybe(enIndexPath, enIndex, dryRun);

  const zhIndex = upsertLatestReleaseIndex(
    readText(zhIndexPath),
    version,
    '新版本发布说明草稿，待补充最终摘要',
  );
  writeMaybe(zhIndexPath, zhIndex, dryRun);

  let routesText = readText(routesPath);
  routesText = ensureVersionInRoutes(routesText, version);
  writeMaybe(routesPath, routesText, dryRun);

  let releaseNotesGuide = readText(releaseNotesGuidePath);
  releaseNotesGuide = updateReleaseNotesGuide(releaseNotesGuide, version);
  writeMaybe(releaseNotesGuidePath, releaseNotesGuide, dryRun);

  let releaseNotesBody = readText(releaseNotesBodyPath);
  releaseNotesBody = scaffoldReleaseBody(releaseNotesBody, version);
  writeMaybe(releaseNotesBodyPath, releaseNotesBody, dryRun);

  updatePinnedInstallVersions(repoRoot, version, dryRun);
}

function main() {
  const args = process.argv.slice(2);
  const positional = args.filter((arg) => !arg.startsWith('--'));
  const flags = new Set(args.filter((arg) => arg.startsWith('--')));
  const version = positional[0];
  if (!version) {
    die('Usage: node scripts/bump-rust-srec-version.mjs <X.Y.Z> [--docs] [--dry-run]');
  }
  if (!isSemver(version)) {
    die(`Invalid version: ${version} (expected X.Y.Z)`);
  }

  const allowedFlags = new Set(['--docs', '--dry-run', '--from-latest']);
  for (const flag of flags) {
    if (!allowedFlags.has(flag)) {
      die(`Unknown flag: ${flag}`);
    }
  }

  const updateDocs = flags.has('--docs');
  const dryRun = flags.has('--dry-run');
  const fromLatest = flags.has('--from-latest');

  const repoRoot = process.cwd();
  const rootCargoTomlPath = path.join(repoRoot, 'Cargo.toml');
  if (!fs.existsSync(rootCargoTomlPath)) {
    die(`Not found: ${rootCargoTomlPath} (run from repo root)`);
  }

  const before = readText(rootCargoTomlPath);
  const after = setWorkspacePackageVersion(before, version);
  if (after !== before) {
    writeMaybe(rootCargoTomlPath, after, dryRun);
  }

  const desktopPackagePath = path.join(repoRoot, 'rust-srec', 'desktop', 'package.json');
  const desktopPackage = readText(desktopPackagePath);
  const desktopPackageAfter = setPackageVersion(desktopPackage, version);
  if (desktopPackageAfter !== desktopPackage) {
    writeMaybe(desktopPackagePath, desktopPackageAfter, dryRun);
  }

  syncCargoLock(repoRoot, dryRun);

  if (updateDocs) {
    updateDocsForVersion(repoRoot, version, dryRun, fromLatest);
  }

  process.stdout.write(`${dryRun ? '[dry-run] ' : ''}Updated the Cargo workspace and desktop package to ${version}.\n`);
  if (updateDocs) {
    process.stdout.write(`${dryRun ? '[dry-run] ' : ''}Updated docs release-note scaffolding for v${version}.\n`);
    if (fromLatest) {
      process.stdout.write(`${dryRun ? '[dry-run] ' : ''}Scaffolded localized release-note pages from the latest existing version templates.\n`);
    } else {
      process.stdout.write(`${dryRun ? '[dry-run] ' : ''}Scaffolded localized release-note pages from the built-in placeholder templates.\n`);
    }
  }
  process.stdout.write(`Next tag: rust-srec-v${version}\n`);
  if (!updateDocs) {
    process.stdout.write('Tip: pass --docs to scaffold versioned release-note docs and update the archive/sidebar.\n');
  }
}

main();
