import { defineRouteMiddleware } from '@astrojs/starlight/route-data';
import type { StarlightRouteData } from '@astrojs/starlight/route-data';
import { detectVersionFromPath } from './utils/versions';

type SidebarEntry = StarlightRouteData['sidebar'][number];
type SidebarLink = Extract<SidebarEntry, { type: 'link' }>;

function filterEntriesForVersion(
  entries: SidebarEntry[],
  activeVersionId: string,
  baseUrl: string
): SidebarEntry[] {
  const out: SidebarEntry[] = [];
  for (const entry of entries) {
    if (entry.type === 'link') {
      const linkVer = detectVersionFromPath(entry.href, baseUrl);
      if (linkVer.id === activeVersionId) {
        out.push(entry);
      }
    } else if (entry.type === 'group') {
      const filtered = filterEntriesForVersion(entry.entries, activeVersionId, baseUrl);
      if (filtered.length > 0) {
        out.push({
          ...entry,
          entries: filtered,
        });
      }
    }
  }
  return out;
}

function flattenLinks(entries: SidebarEntry[]): SidebarLink[] {
  const links: SidebarLink[] = [];
  for (const entry of entries) {
    if (entry.type === 'link') {
      links.push(entry);
    } else if (entry.type === 'group') {
      links.push(...flattenLinks(entry.entries));
    }
  }
  return links;
}

export const onRequest = defineRouteMiddleware((context) => {
  const { starlightRoute } = context.locals;
  const baseUrl = import.meta.env.BASE_URL || '/';
  const trimmedBase = baseUrl === '/' ? '' : baseUrl.replace(/\/+$/, '');
  const activeVersion = detectVersionFromPath(context.url.pathname, baseUrl);

  // Prefix root-relative hero CTA links when deploying under a non-root base path
  const hero = starlightRoute.entry.data.hero;
  if (trimmedBase && hero?.actions) {
    for (const action of hero.actions) {
      if (
        action.link.startsWith('/') &&
        !action.link.startsWith('//') &&
        !action.link.startsWith(`${trimmedBase}/`) &&
        action.link !== trimmedBase
      ) {
        action.link = `${trimmedBase}${action.link}`;
      }
    }
  }

  const filteredSidebar = filterEntriesForVersion(
    starlightRoute.sidebar,
    activeVersion.id,
    baseUrl
  );
  starlightRoute.sidebar = filteredSidebar;

  const flat = flattenLinks(filteredSidebar);
  const currentIdx = flat.findIndex((link) => link.isCurrent);
  if (currentIdx >= 0) {
    starlightRoute.pagination = {
      prev: currentIdx > 0 ? flat[currentIdx - 1] : undefined,
      next: currentIdx < flat.length - 1 ? flat[currentIdx + 1] : undefined,
    };
  } else {
    starlightRoute.pagination = { prev: undefined, next: undefined };
  }
});
