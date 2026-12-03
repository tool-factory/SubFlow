import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import versionsData from '../versions.json';

interface SectionDef {
  label: string;
  dir: string;
}

const CURATED_SECTIONS: SectionDef[] = [
  { label: 'Getting Started', dir: 'getting-started' },
  { label: 'Workspace & Navigation', dir: 'workspace' },
  { label: 'Foreach & Automation', dir: 'automation' },
  { label: 'Daily Git & Code Review', dir: 'git-workflows' },
  { label: 'Submodule Sync & Health', dir: 'submodules' },
  { label: 'Branches & Worktrees', dir: 'branches-worktrees' },
  { label: 'Fleet Code Search', dir: 'search' },
  { label: 'Configuration & Exports', dir: 'configuration' },
  { label: 'Reference', dir: 'reference' },
];

const DOCS_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  'content',
  'docs'
);

function hasDocFiles(dirPath: string): boolean {
  if (!fs.existsSync(dirPath)) return false;
  const entries = fs.readdirSync(dirPath, { withFileTypes: true });
  for (const entry of entries) {
    if (entry.isFile() && /\.(md|mdx)$/i.test(entry.name)) {
      return true;
    }
    if (entry.isDirectory() && hasDocFiles(path.join(dirPath, entry.name))) {
      return true;
    }
  }
  return false;
}

function hasChangelog(versionPrefix: string): boolean {
  const base = versionPrefix ? path.join(DOCS_ROOT, versionPrefix) : DOCS_ROOT;
  return (
    fs.existsSync(path.join(base, 'changelog.mdx')) ||
    fs.existsSync(path.join(base, 'changelog.md'))
  );
}

export function buildDynamicSidebar() {
  const items: Array<
    | { label: string; autogenerate: { directory: string } }
    | { label: string; slug: string }
  > = [];

  for (const ver of versionsData.versions) {
    const prefix = ver.prefix;

    for (const sec of CURATED_SECTIONS) {
      const relDir = prefix ? `${prefix}/${sec.dir}` : sec.dir;
      const absDir = path.join(DOCS_ROOT, relDir);
      if (hasDocFiles(absDir)) {
        items.push({
          label: sec.label,
          autogenerate: { directory: relDir },
        });
      }
    }

    if (hasChangelog(prefix)) {
      items.push({
        label: 'Changelog & Releases',
        slug: prefix ? `${prefix}/changelog` : 'changelog',
      });
    }
  }

  return items;
}
