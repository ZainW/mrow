import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { tanstackStart } from '@tanstack/react-start/plugin/vite'
import viteReact from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'
import { changelogRss, parseChangelog, type WhatsNew } from './src/lib/changelog'

// The app's version is always the latest release's: the release workflow bumps it as it tags.
const cargo = readFileSync(new URL('../desktop/Cargo.toml', import.meta.url), 'utf8')
const version = /^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1]
if (!version) throw new Error('No version in apps/desktop/Cargo.toml')

const changelog = parseChangelog(readFileSync(new URL('../../CHANGELOG.md', import.meta.url), 'utf8'))
const entries = JSON.parse(readFileSync(new URL('../desktop/src/data/releases.json', import.meta.url), 'utf8')) as WhatsNew[]
const rss = changelogRss(changelog, entries, { site: 'https://mrow.wania.app', repo: 'https://github.com/ZainW/mrow' })

// A release's demo is recorded after the site first deploys, so its folder in public/whats-new may not exist yet.
const demosDir = new URL('./public/whats-new/', import.meta.url)
const demos: Record<string, { width: number; height: number }> = {}
for (const dir of existsSync(demosDir) ? readdirSync(demosDir) : []) {
  const file = new URL(`${dir}/demo.json`, demosDir)
  if (existsSync(file)) demos[dir] = JSON.parse(readFileSync(file, 'utf8'))
}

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

export default defineConfig({
  server: { port: 3000 },
  define: { __MROW_VERSION__: JSON.stringify(version), __MROW_DEMOS__: JSON.stringify(demos) },
  plugins: [
    // Start's plugin must come before React's. Every page is prerendered from the links between
    // them, so dist/client is plain static assets (Cloudflare, see wrangler.jsonc). Pages are
    // written as reviewing.html rather than reviewing/index.html, so /reviewing is served as is.
    tanstackStart({ prerender: { enabled: true, crawlLinks: true, autoSubfolderIndex: false } }),
    viteReact(),
    changelogFeed,
  ],
})
