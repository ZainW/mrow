export type ChangeItem = { text: string; pr?: number; breaking?: boolean }
export type Release = { version: string; date: string; anchor: string; sections: { title: string; items: ChangeItem[] }[] }

/** One release's "What's New" entry, as apps/desktop/src/data/releases.json writes it. */
export type Visual = 'agent-edits' | 'themes' | 'reviewers' | 'shape' | 'panes' | 'hunk-keys' | 'hunk-ask' | 'inbox' | 'kept-comment' | 'search'
export type WhatsNew = {
  version: string
  headline: string
  hero: { title: string; body: string; demo: string } | null
  features: { title: string; body: string; visual: Visual }[]
  also: string[]
}

const HEADING = /^##\s+v?(\d+\.\d+\.\d+\S*)\s+\((\d{4}-\d{2}-\d{2})\)\s*$/
const PR_SUFFIX = /\s*\(#(\d+)\)\s*$/
const BREAKING = /\s*\(\*\*breaking\*\*\)\s*$/

/** The repo's CHANGELOG.md (git-cliff output), newest release first. Pure, so vite.config.ts can use it too. */
export function parseChangelog(md: string): Release[] {
  const releases: Release[] = []
  let release: Release | undefined
  let section: Release['sections'][number] | undefined
  for (const line of md.split(/\r?\n/)) {
    const heading = HEADING.exec(line)
    const [, version, date] = heading ?? []
    if (version && date) {
      release = { version, date, anchor: `v${version.replaceAll('.', '-')}`, sections: [] }
      releases.push(release)
      section = undefined
    } else if (release && line.startsWith('### ')) {
      section = { title: line.slice(4).trim(), items: [] }
      release.sections.push(section)
    } else if (section && line.startsWith('- ')) {
      section.items.push(changeItem(line.slice(2).trim()))
    }
  }
  return releases
}

/** One changelog line, as cliff.toml writes it: `Message (#12) (**breaking**)`, inline code in backticks. */
function changeItem(line: string): ChangeItem {
  const breaking = BREAKING.exec(line)
  let text = breaking ? line.slice(0, breaking.index) : line
  const pr = PR_SUFFIX.exec(text)
  if (pr) text = text.slice(0, pr.index)
  text = text.replace(/`([^`]+)`/g, '$1')
  return { text, ...(pr && { pr: Number(pr[1]) }), ...(breaking && { breaking: true }) }
}

/** A release date as "November 16, 2026". */
export function formatDate(iso: string) {
  return new Date(`${iso}T00:00:00Z`).toLocaleDateString('en-US', { year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC' })
}

const xml = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

/** An RSS 2.0 feed with one entry per release. */
export function changelogRss(releases: Release[], entries: WhatsNew[], { site, repo }: { site: string; repo: string }): string {
  const items = releases.map((r) => {
    const entry = entries.find((e) => e.version === r.version)
    const intro = entry
      ? `<p><strong>${xml(entry.headline)}</strong></p>` +
        [...(entry.hero ? [entry.hero] : []), ...entry.features].map((f) => `<h3>${xml(f.title)}</h3><p>${xml(f.body)}</p>`).join('') +
        (entry.also.length ? `<ul>${entry.also.map((a) => `<li>${xml(a)}</li>`).join('')}</ul>` : '')
      : ''
    const body = intro + r.sections
      .map(
        (s) =>
          `<h3>${xml(s.title)}</h3><ul>${s.items
            .map((i) => `<li>${i.breaking ? '<strong>Breaking:</strong> ' : ''}${xml(i.text)}${i.pr ? ` (<a href="${repo}/pull/${i.pr}">#${i.pr}</a>)` : ''}</li>`)
            .join('')}</ul>`,
      )
      .join('')
    return `    <item>
      <title>Mrow ${r.version}</title>
      <link>${site}/changelog#${r.anchor}</link>
      <guid isPermaLink="true">${site}/changelog#${r.anchor}</guid>
      <pubDate>${new Date(`${r.date}T00:00:00Z`).toUTCString()}</pubDate>
      <description>${xml(body)}</description>
    </item>`
  })
  const built = releases[0] ? new Date(`${releases[0].date}T00:00:00Z`).toUTCString() : new Date(0).toUTCString()
  return `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
  <channel>
    <title>Mrow changelog</title>
    <link>${site}/changelog</link>
    <description>What changed in each release of Mrow.</description>
    <language>en</language>
    <lastBuildDate>${built}</lastBuildDate>
    <atom:link href="${site}/changelog/rss.xml" rel="self" type="application/rss+xml" />
${items.join('\n')}
  </channel>
</rss>
`
}
