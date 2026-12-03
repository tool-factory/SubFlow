import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import { buildDynamicSidebar } from './src/sidebar';

const site = process.env.DOCS_SITE || 'https://subflow.dev';
const rawBase = process.env.DOCS_BASE || '/';
const base = rawBase === '/' ? '/' : `${rawBase.startsWith('/') ? '' : '/'}${rawBase.replace(/\/+$/, '')}/`;

/**
 * Rehype plugin that prepends non-root `base` (e.g. `/SubModule/`) to
 * root-relative Markdown/MDX `<a href="/...">` links so GitHub Pages project
 * deployments never produce 404s.
 */
function rehypePrefixBase(basePrefix) {
  if (!basePrefix || basePrefix === '/') return () => {};
  const trimmed = basePrefix.replace(/\/+$/, '');
  const walk = (node) => {
    if (!node || typeof node !== 'object') return;
    if (node.type === 'element' && node.tagName === 'a' && node.properties?.href) {
      const href = String(node.properties.href);
      if (href.startsWith('/') && !href.startsWith('//') && !href.startsWith(`${trimmed}/`) && href !== trimmed) {
        node.properties.href = `${trimmed}${href}`;
      }
    }
    if (Array.isArray(node.children)) {
      for (const child of node.children) walk(child);
    }
  };
  return () => (tree) => walk(tree);
}

export default defineConfig({
  site,
  base,
  markdown: {
    rehypePlugins: [rehypePrefixBase(base)],
  },
  integrations: [
    starlight({
      title: 'SubFlow',
      description: 'Native Rust GUI for Git submodules, visual foreach workflows, worktrees, and fleet releases.',
      favicon: '/favicon.png',
      logo: {
        src: './src/assets/icon.png',
        alt: 'SubFlow Logo',
      },
      customCss: ['./src/styles/subflow.css'],
      pagefind: true,
      routeMiddleware: './src/routeData.ts',
      sidebar: buildDynamicSidebar(),
      components: {
        Head: './src/components/Head.astro',
        Header: './src/components/Header.astro',
        PageFrame: './src/components/PageFrame.astro',
        Search: './src/components/Search.astro',
      },
    }),
  ],
});
