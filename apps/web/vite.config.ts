import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { tanstackStart } from '@tanstack/react-start/plugin/vite'
import viteReact from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'
import { changelogRss, parseChangelog, type WhatsNew } from './src/lib/changelog'
import { SITE } from './src/lib/origin'

// The app's version is always the latest release's: the release workflow bumps it as it tags.
const cargo = readFileSync(new URL('../desktop/Cargo.toml', import.meta.url), 'utf8')
const version = /^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1]
if (!version) throw new Error('No version in apps/desktop/Cargo.toml')

const changelog = parseChangelog(readFileSync(new URL('../../CHANGELOG.md', import.meta.url), 'utf8'))
const entries = JSON.parse(readFileSync(new URL('../desktop/src/data/releases.json', import.meta.url), 'utf8')) as WhatsNew[]
const rss = changelogRss(changelog, entries, { site: SITE, repo: 'https://github.com/ZainW/mrow' })

// A release's demo is recorded after the site first deploys, so its folder in public/whats-new may not exist yet.
const demosDir = new URL('./public/whats-new/', import.meta.url)
const demos: Record<string, { width: number; height: number }> = {}
for (const dir of existsSync(demosDir) ? readdirSync(demosDir) : []) {
  const file = new URL(`${dir}/demo.json`, demosDir)
  if (existsSync(file)) demos[dir] = JSON.parse(readFileSync(file, 'utf8'))
}

/**
 * Every public page, read from src/routes: index.tsx is "/", __root.tsx is the layout rather than a
 * page, and the rest are their own name. A route with no entry below stops the build, so a new page
 * can't quietly go missing from the sitemap.
 */
const PAGES: Record<string, { changefreq: string; priority: string }> = {
  '/': { changefreq: 'weekly', priority: '1.0' },
  '/download': { changefreq: 'weekly', priority: '0.9' },
  '/reviewing': { changefreq: 'monthly', priority: '0.8' },
  '/mine': { changefreq: 'monthly', priority: '0.8' },
  '/ask': { changefreq: 'monthly', priority: '0.8' },
  '/keys': { changefreq: 'monthly', priority: '0.8' },
  '/changelog': { changefreq: 'weekly', priority: '0.7' },
  '/privacy': { changefreq: 'yearly', priority: '0.3' },
}
const routes = readdirSync(new URL('./src/routes/', import.meta.url))
  // 404.tsx is the page the host serves for an address with no page, not one to list.
  .filter((file) => file.endsWith('.tsx') && file !== '__root.tsx' && file !== '404.tsx')
  .map((file) => (file === 'index.tsx' ? '/' : `/${file.replace(/\.tsx$/, '')}`))
for (const route of routes) if (!PAGES[route]) throw new Error(`No sitemap entry for the route ${route}`)
const pages = [...routes].sort((a, b) => Number(PAGES[b]?.priority) - Number(PAGES[a]?.priority) || a.localeCompare(b))

/** /sitemap.xml: one absolute URL per page, no dates, since a rebuild isn't a change to the text. */
const sitemap = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${pages
  .map((page) => `  <url><loc>${SITE}${page}</loc><changefreq>${PAGES[page]?.changefreq}</changefreq><priority>${PAGES[page]?.priority}</priority></url>`)
  .join('\n')}
</urlset>
`

/** /changelog/rss.xml, built from the same CHANGELOG.md the changelog page reads. */
const changelogFeed: Plugin = {
  name: 'mrow:changelog-rss',
  configureServer(server) {
    server.middlewares.use('/changelog/rss.xml', (_req, res) => {
      res.setHeader('Content-Type', 'application/rss+xml; charset=utf-8')
      res.end(rss)
    })
  },
  generateBundle() {
    if (this.environment.name === 'client') this.emitFile({ type: 'asset', fileName: 'changelog/rss.xml', source: rss })
  },
}

/** /sitemap.xml, the list robots.txt points crawlers at. */
const sitemapFile: Plugin = {
  name: 'mrow:sitemap',
  generateBundle() {
    if (this.environment.name === 'client') this.emitFile({ type: 'asset', fileName: 'sitemap.xml', source: sitemap })
  },
}

export default defineConfig({
  server: { port: 3000 },
  define: { __MROW_VERSION__: JSON.stringify(version), __MROW_DEMOS__: JSON.stringify(demos) },
  plugins: [
    // Start's plugin must come before React's. Every page is prerendered from the links between
    // them, so dist/client is plain static assets (Cloudflare, see wrangler.jsonc). Pages are
    // written as reviewing.html rather than reviewing/index.html, so /reviewing is served as is.
    // Nothing links to /404, so it's named here: it becomes 404.html, which wrangler.jsonc serves
    // for any address with no page.
    tanstackStart({ pages: [{ path: '/404' }], prerender: { enabled: true, crawlLinks: true, autoSubfolderIndex: false } }),
    viteReact(),
    changelogFeed,
    sitemapFile,
  ],
})
