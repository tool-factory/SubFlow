import versionsData from '../../versions.json';

export interface VersionEntry {
  id: string;
  label: string;
  prefix: string;
  status: 'latest' | 'archived' | string;
  tabs: number;
}

export interface VersionsManifest {
  latest: string;
  versions: VersionEntry[];
}

export const VERSIONS_MANIFEST: VersionsManifest = versionsData as VersionsManifest;
export const ALL_VERSIONS: VersionEntry[] = VERSIONS_MANIFEST.versions;
export const LATEST_VERSION: VersionEntry =
  ALL_VERSIONS.find((v) => v.id === VERSIONS_MANIFEST.latest) ?? ALL_VERSIONS[0];

export function normalizeBaseUrl(baseUrl: string): string {
  if (!baseUrl || baseUrl === '/') return '/';
  const withLead = baseUrl.startsWith('/') ? baseUrl : `/${baseUrl}`;
  return withLead.endsWith('/') ? withLead : `${withLead}/`;
}

export function stripBaseFromPath(pathname: string, baseUrl: string): string {
  const base = normalizeBaseUrl(baseUrl);
  let rel = pathname;
  if (base !== '/' && rel.startsWith(base)) {
    rel = rel.slice(base.length);
  } else if (rel.startsWith('/')) {
    rel = rel.slice(1);
  }
  return rel.replace(/^\/+|\/+$/g, '');
}

export function detectVersionFromPath(pathname: string, baseUrl = '/'): VersionEntry {
  const rel = stripBaseFromPath(pathname, baseUrl);
  const firstSegment = rel.split('/')[0] ?? '';
  const match = ALL_VERSIONS.find((v) => v.prefix !== '' && v.prefix === firstSegment);
  return match ?? LATEST_VERSION;
}

export function stripVersionPrefix(relSlug: string): string {
  const cleaned = relSlug.replace(/^\/+|\/+$/g, '');
  if (!cleaned) return '';
  const segments = cleaned.split('/');
  const first = segments[0] ?? '';
  if (ALL_VERSIONS.some((v) => v.prefix !== '' && v.prefix === first)) {
    return segments.slice(1).join('/');
  }
  return cleaned;
}

export function buildVersionHref(
  version: VersionEntry,
  unprefixedSlug: string,
  baseUrl = '/'
): string {
  const base = normalizeBaseUrl(baseUrl);
  const cleanSlug = unprefixedSlug.replace(/^\/+|\/+$/g, '');
  const parts = [version.prefix, cleanSlug].filter((p) => p.length > 0);
  if (parts.length === 0) return base;
  return `${base}${parts.join('/')}/`;
}

export function buildTargetVersionUrl(
  currentPathname: string,
  targetVersion: VersionEntry,
  availableSlugs: ReadonlySet<string>,
  baseUrl = '/'
): string {
  const rel = stripBaseFromPath(currentPathname, baseUrl);
  const inner = stripVersionPrefix(rel);
  const candidateSlug = [targetVersion.prefix, inner].filter((p) => p.length > 0).join('/');
  if (candidateSlug === '' || availableSlugs.has(candidateSlug)) {
    return buildVersionHref(targetVersion, inner, baseUrl);
  }
  return buildVersionHref(targetVersion, '', baseUrl);
}
