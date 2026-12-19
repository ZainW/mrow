import { createFileRoute } from '@tanstack/react-router'
import { PageHead } from '../components/Chapter'
import { DemoVideo } from '../components/DemoVideo'
import { ReleaseArt } from '../components/featureArt'
import { RssIcon } from '../components/icons'
import { Page } from '../components/Layout'
import { formatDate } from '../lib/changelog'
import { useKeyLabel } from '../lib/keys'
import { demoSize, entryFor, LOG } from '../lib/releases'
import { RELEASES, REPO, seo } from '../lib/site'

export const Route = createFileRoute('/changelog')({
  head: () =>
    seo({
      path: '/changelog',
      title: 'Changelog: Mrow',
      description: 'What changed in each release of Mrow, newest first.',
    }),
  component: ChangelogPage,
})

function ChangelogPage() {
  // An entry names keys with Mac glyphs, as the app's own sheet reads it; Linux visitors read them their way.
  const keys = useKeyLabel()
  return (
    <Page>
      <PageHead title="Changelog">
        <p>
          What changed in each release of Mrow, newest first. Release builds update themselves in the background.{' '}
          <a href="/changelog/rss.xml" className="text-link inline">
            <RssIcon className="log-rss" /> Subscribe by RSS
          </a>
        </p>
      </PageHead>
      <div className="chapter log-chapter">
        <div className="ledger">
          {LOG.map((r, n) => {
            const e = entryFor(r.version)
            const size = e?.hero ? demoSize(r.version) : undefined
            const also = e?.also ?? []
            return (
              <section key={r.version} id={r.anchor} className="led-release" aria-labelledby={`${r.anchor}-title`}>
                <div className="led-gutter">
                  <h2 id={`${r.anchor}-title`}>
                    <a href={`${RELEASES}/tag/v${r.version}`} className="log-version">
                      {r.version}
                    </a>
                  </h2>
                  <time dateTime={r.date}>{formatDate(r.date)}</time>
                  {n === 0 && <span className="chip-soft">Latest</span>}
                </div>
                <div className="led-main">
                  {e && (
                    <>
                      <p className="led-headline">{keys(e.headline)}</p>
                      {e.hero && (
                        <div className={size ? 'led-hero' : 'led-hero bare'}>
                          {size && <DemoVideo version={r.version} size={size} label={e.hero.title} />}
                          <div>
                            <h3>{keys(e.hero.title)}</h3>
                            <p>{keys(e.hero.body)}</p>
                          </div>
                        </div>
                      )}
                      {e.features.map((f) => (
                        <article key={f.title} className="led-row">
                          <div className="led-thumb">
                            <ReleaseArt visual={f.visual} />
                          </div>
                          <div>
                            <h3>{keys(f.title)}</h3>
                            <p>{keys(f.body)}</p>
                          </div>
                        </article>
                      ))}
                    </>
                  )}
                  <div className={also.length ? 'led-lists' : 'led-lists one'}>
                    {also.length > 0 && (
                      <div>
                        <h3 className="led-title">Also</h3>
                        <ul>
                          {also.map((a) => (
                            <li key={a}>{keys(a)}</li>
                          ))}
                        </ul>
                      </div>
                    )}
                    <div>
                      {r.sections.map((s) => (
                        <div key={s.title}>
                          <h3 className="led-title">{s.title}</h3>
                          <ul>
                            {s.items.map((i, k) => (
                              <li key={k}>
                                {i.breaking && <strong>Breaking: </strong>}
                                {i.text}
                                {i.pr && (
                                  <>
                                    {' '}
                                    <a href={`${REPO}/pull/${i.pr}`} className="log-pr">
                                      #{i.pr}
                                    </a>
                                  </>
                                )}
                              </li>
                            ))}
                          </ul>
                        </div>
                      ))}
                    </div>
                  </div>
                </div>
              </section>
            )
          })}
        </div>
      </div>
    </Page>
  )
}
