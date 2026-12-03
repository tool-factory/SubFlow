import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DOCS_DIR = path.resolve(__dirname, '..');
const DIST_DIR = path.join(DOCS_DIR, 'dist');
const VERSIONS = JSON.parse(fs.readFileSync(path.join(DOCS_DIR, 'versions.json'), 'utf8'));

function normalizeBase(raw) {
  if (!raw || raw === '/') return '/';
  const lead = raw.startsWith('/') ? raw : `/${raw}`;
  return lead.endsWith('/') ? lead : `${lead}/`;
}

const DOCS_BASE = normalizeBase(process.env.DOCS_BASE || '/');

function walkHtml(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkHtml(full, out);
    } else if (entry.isFile() && entry.name.endsWith('.html')) {
      out.push(full);
    }
  }
  return out;
}

function versionForRelPath(relHtmlPath) {
  const norm = relHtmlPath.replace(/\\/g, '/');
  const first = norm.split('/')[0] || '';
  const match = VERSIONS.versions.find((v) => v.prefix && v.prefix === first);
  return match || VERSIONS.versions.find((v) => v.id === VERSIONS.latest);
}

function resolveDistTarget(href, pageRelDir) {
  const clean = href.split('#')[0].split('?')[0];
  if (!clean) return null;
  if (/^(https?:|mailto:|tel:|data:|javascript:)/i.test(clean)) return null;

  let relFromDist;
  if (clean.startsWith('/')) {
    if (DOCS_BASE !== '/') {
      if (!clean.startsWith(DOCS_BASE)) {
        return { error: `Root-relative URL '${clean}' is missing DOCS_BASE '${DOCS_BASE}'` };
      }
      relFromDist = clean.slice(DOCS_BASE.length);
    } else {
      relFromDist = clean.slice(1);
    }
  } else {
    relFromDist = path.posix.normalize(path.posix.join(pageRelDir, clean));
  }

  relFromDist = decodeURIComponent(relFromDist).replace(/^\/+/, '');
  const exact = path.join(DIST_DIR, relFromDist);
  if (fs.existsSync(exact) && fs.statSync(exact).isFile()) {
    return { path: exact, rel: relFromDist };
  }
  const indexHtml = path.join(DIST_DIR, relFromDist, 'index.html');
  if (fs.existsSync(indexHtml) && fs.statSync(indexHtml).isFile()) {
    return { path: indexHtml, rel: relFromDist };
  }
  const withHtml = path.join(DIST_DIR, `${relFromDist}.html`);
  if (fs.existsSync(withHtml) && fs.statSync(withHtml).isFile()) {
    return { path: withHtml, rel: relFromDist };
  }
  return { error: `Broken target '${clean}' (resolved under dist as '${relFromDist}')` };
}

function contentTypeFor(filePath) {
  if (filePath.endsWith('.js') || filePath.endsWith('.mjs')) return 'application/javascript; charset=utf-8';
  if (filePath.endsWith('.json')) return 'application/json; charset=utf-8';
  if (filePath.endsWith('.wasm')) return 'application/wasm';
  if (filePath.endsWith('.css')) return 'text/css; charset=utf-8';
  if (filePath.endsWith('.html')) return 'text/html; charset=utf-8';
  if (filePath.endsWith('.png')) return 'image/png';
  return 'application/octet-stream';
}

async function verifyPagefindLive(errors) {
  const pfDir = path.join(DIST_DIR, 'pagefind');
  const pfJs = path.join(pfDir, 'pagefind.js');
  const pfEntry = path.join(pfDir, 'pagefind-entry.json');
  const pfFilterDir = path.join(pfDir, 'filter');

  if (!fs.existsSync(pfJs) || !fs.existsSync(pfEntry) || !fs.existsSync(pfFilterDir)) {
    errors.push(`Pagefind index incomplete in ${pfDir}`);
    return null;
  }

  const origin = 'http://local.verify';
  const basePath = `${DOCS_BASE}pagefind/`;

  // Serve docs/dist/ directly to pagefind.js via an in-memory fetch shim (zero sockets; sandbox-safe)
  const prevWindow = globalThis.window;
  const prevDocument = globalThis.document;
  const prevLocation = globalThis.location;
  const prevFetch = globalThis.fetch;
  const fakeLocation = { origin, href: `${origin}${DOCS_BASE}`, pathname: DOCS_BASE };
  globalThis.window = { location: fakeLocation };
  globalThis.location = fakeLocation;
  globalThis.document = { documentElement: { lang: 'en' } };
  globalThis.fetch = async (input) => {
    const raw = typeof input === 'string' ? input : input?.url || String(input);
    let urlPath = raw.replace(/^https?:\/\/[^/]+/, '').split('?')[0];
    if (DOCS_BASE !== '/' && urlPath.startsWith(DOCS_BASE)) {
      urlPath = urlPath.slice(DOCS_BASE.length);
    } else {
      urlPath = urlPath.replace(/^\/+/, '');
    }
    const target = path.join(DIST_DIR, decodeURIComponent(urlPath));
    if (fs.existsSync(target) && fs.statSync(target).isFile()) {
      const buf = fs.readFileSync(target);
      return new Response(buf, {
        status: 200,
        headers: { 'Content-Type': contentTypeFor(target) },
      });
    }
    return new Response('Not found', { status: 404 });
  };

  try {
    const pfMod = await import(pathToFileURL(pfJs).href);
    await pfMod.options({ basePath, baseUrl: DOCS_BASE });
    await pfMod.init();

    const filters = await pfMod.filters();
    const verCounts = filters?.version || {};
    const manifestVersionIds = VERSIONS.versions.map((v) => v.id);
    for (const v of manifestVersionIds) {
      if (!verCounts[v] || verCounts[v] < 1) {
        errors.push(`Pagefind missing or empty version filter bucket '${v}': ${JSON.stringify(verCounts)}`);
      }
    }
    const latestId = VERSIONS.latest;
    const latestCascade = await pfMod.search('Bottom-Up', { filters: { version: [latestId] } });
    if (latestCascade.results.length < 1) {
      errors.push(`Expected Pagefind ${latestId} search for "Bottom-Up" to return >= 1 hit, got 0`);
    }

    const latestGrep = await pfMod.search('git grep', { filters: { version: [latestId] } });
    if (latestGrep.results.length < 1) {
      errors.push(`Expected Pagefind ${latestId} search for "git grep" to return >= 1 hit, got 0`);
    }

    const latestDiamond = await pfMod.search('DiamondVersionSkew', {
      filters: { version: [latestId] },
    });
    if (latestDiamond.results.length < 1) {
      errors.push(
        `Expected Pagefind ${latestId} search for "DiamondVersionSkew" to return >= 1 hit, got 0`
      );
    }

    let v1CascadeHits = null;
    let v2GrepHits = null;
    let v3DiamondHits = null;
    if (verCounts.v1) {
      const v1Cascade = await pfMod.search('Bottom-Up', { filters: { version: ['v1'] } });
      v1CascadeHits = v1Cascade.results.length;
      if (v1CascadeHits !== 0) {
        errors.push(`Expected Pagefind v1 search for "Bottom-Up" to return 0 hits, got ${v1CascadeHits}`);
      }
    }
    if (verCounts.v2) {
      const v2Grep = await pfMod.search('git grep', { filters: { version: ['v2'] } });
      v2GrepHits = v2Grep.results.length;
      if (v2GrepHits !== 0) {
        errors.push(`Expected Pagefind v2 search for "git grep" to return 0 hits, got ${v2GrepHits}`);
      }
    }
    if (verCounts.v3) {
      const v3Hit = await pfMod.search('DiamondVersionSkew', { filters: { version: ['v3'] } });
      v3DiamondHits = v3Hit.results.length;
      if (v3DiamondHits !== 0) {
        errors.push(`Expected Pagefind v3 search for "DiamondVersionSkew" to return 0 hits, got ${v3DiamondHits}`);
      }
    }

    return {
      verCounts,
      latestVersion: latestId,
      latestCascadeHits: latestCascade.results.length,
      v1CascadeHits,
      latestGrepHits: latestGrep.results.length,
      v2GrepHits,
      latestDiamondHits: latestDiamond.results.length,
      v3DiamondHits,
    };
  } finally {
    globalThis.window = prevWindow;
    globalThis.location = prevLocation;
    globalThis.document = prevDocument;
    globalThis.fetch = prevFetch;
  }
}

async function main() {
  if (!fs.existsSync(DIST_DIR)) {
    throw new Error(`Missing build output directory: ${DIST_DIR}`);
  }

  const htmlFiles = walkHtml(DIST_DIR);
  const errors = [];
  let checkedLinks = 0;
  let checkedShots = 0;

  const hrefRegex = /<a\b[^>]*\bhref="([^"]+)"/gi;
  const imgRegex = /<img\b[^>]*\bsrc="([^"]+)"/gi;

  for (const filePath of htmlFiles) {
    const relHtml = path.relative(DIST_DIR, filePath).replace(/\\/g, '/');
    const html = fs.readFileSync(filePath, 'utf8');
    const htmlNoScripts = html.replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, '');
    const is404 = relHtml === '404.html';
    const pageRelDir = path.posix.dirname(relHtml) === '.' ? '' : path.posix.dirname(relHtml);
    const ver = versionForRelPath(relHtml);

    // Check 1: Internal Links
    let m;
    hrefRegex.lastIndex = 0;
    while ((m = hrefRegex.exec(htmlNoScripts)) !== null) {
      const href = m[1];
      const resolved = resolveDistTarget(href, pageRelDir);
      if (!resolved) continue;
      checkedLinks++;
      if (resolved.error) {
        errors.push(`[Link] ${relHtml}: ${resolved.error}`);
      }
    }

    // Check 2: Screenshots & Version Asset Isolation (INV-4)
    imgRegex.lastIndex = 0;
    while ((m = imgRegex.exec(htmlNoScripts)) !== null) {
      const src = m[1];
      if (!src.includes('screenshots/')) continue;
      checkedShots++;
      const resolved = resolveDistTarget(src, pageRelDir);
      if (!resolved || resolved.error) {
        errors.push(`[Screenshot] ${relHtml}: ${resolved?.error || `Unresolved '${src}'`}`);
        continue;
      }
      const stat = fs.statSync(resolved.path);
      if (stat.size <= 1024) {
        errors.push(`[Screenshot] ${relHtml}: Tiny screenshot (${stat.size} bytes) at '${resolved.rel}'`);
      }
      if (!is404) {
        const expectedPrefix = `screenshots/${ver.id}/`;
        if (!resolved.rel.startsWith(expectedPrefix)) {
          errors.push(
            `[Asset Isolation] ${relHtml} (${ver.id}) references '${resolved.rel}', expected prefix '${expectedPrefix}'`
          );
        }
      }
    }

    // Check 3: Version Metadata, SEO & Banner Ignore
    if (!is404) {
      const filterTag = `data-pagefind-filter="version[content]" content="${ver.id}"`;
      if (!html.includes(filterTag)) {
        errors.push(`[Metadata] ${relHtml}: Missing ${filterTag}`);
      }
      if (ver.status !== 'latest') {
        if (!html.includes('name="robots" content="noindex, follow"')) {
          errors.push(`[SEO] ${relHtml}: Archived version missing noindex, follow meta tag`);
        }
        if (!html.includes('class="sf-version-banner"') || !html.includes('data-pagefind-ignore')) {
          errors.push(`[Banner] ${relHtml}: Archived version missing data-pagefind-ignore banner`);
        }
      }
    }
  }

  // Check 4: Live Pagefind Version-Scoped Search Isolation
  const pfStats = await verifyPagefindLive(errors);

  if (errors.length > 0) {
    console.error(`\nDocs verification FAILED with ${errors.length} error(s) (DOCS_BASE=${DOCS_BASE}):`);
    for (const err of errors.slice(0, 40)) {
      console.error(`  - ${err}`);
    }
    if (errors.length > 40) {
      console.error(`  ... and ${errors.length - 40} more`);
    }
    process.exit(1);
  }

  console.log(`Docs verification PASSED (DOCS_BASE=${DOCS_BASE}):`);
  console.log(`  HTML pages scanned : ${htmlFiles.length}`);
  console.log(`  Internal links OK  : ${checkedLinks}`);
  console.log(`  Screenshots OK     : ${checkedShots}`);
  if (pfStats) {
    console.log(`  Pagefind versions  : ${JSON.stringify(pfStats.verCounts)}`);
    console.log(
      `  Search checks      : "Bottom-Up" ${pfStats.latestVersion}=${pfStats.latestCascadeHits}; "git grep" ${pfStats.latestVersion}=${pfStats.latestGrepHits}; "DiamondVersionSkew" ${pfStats.latestVersion}=${pfStats.latestDiamondHits}` +
        (pfStats.v1CascadeHits !== null ? ` (v1=${pfStats.v1CascadeHits})` : '') +
        (pfStats.v2GrepHits !== null ? ` (v2=${pfStats.v2GrepHits})` : '') +
        (pfStats.v3DiamondHits !== null ? ` (v3=${pfStats.v3DiamondHits})` : '')
    );
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
