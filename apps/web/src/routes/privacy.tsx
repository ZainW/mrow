import { createFileRoute, Link } from '@tanstack/react-router'
import { Chapter, PageHead } from '../components/Chapter'
import { FlowFigure } from '../components/figures'
import { Page } from '../components/Layout'
import { seo } from '../lib/site'

export const Route = createFileRoute('/privacy')({
  head: () =>
    seo({
      path: '/privacy',
      title: 'What Mrow talks to',
      description:
        'Mrow has no server, no account and no analytics. It reaches GitHub and GitLab through gh and glab, the agent you ask, and GitHub releases for updates.',
    }),
  component: Privacy,
})

function Privacy() {
  return (
    <Page>
      <PageHead title="What Mrow talks to">
        <p>
          Mrow has no server, no web version, no sign-up and no analytics. It’s an app on your computer and nothing
          else. Here is everything it connects to, and when.
        </p>
      </PageHead>

      <Chapter id="forges" title="GitHub and GitLab, through their own tools" figure={<FlowFigure />}>
        <p>
          Every request to GitHub or GitLab goes through the <code>gh</code> and <code>glab</code> tools you already
          use. Their tokens stay where those tools keep them, and Mrow never sees one. Pictures uploaded to a GitLab
          project sit behind your login, so those come through <code>glab</code> too.
        </p>
        <p>
          Avatars and other pictures in a description or comment are downloaded with <code>curl</code> from wherever
          they’re hosted, the way a browser would load them.
        </p>
      </Chapter>

      <Chapter id="ask" title="The agent, when you ask">
        <p>
          Nothing goes to an agent until you ask: a question in the chat, or Explain on a hunk. Then your question goes
          to the agent you chose, with the request’s description, diff and threads and whatever you attached (a hunk,
          or the comments pending in your review), and from the agent to whichever model it uses. Attaching sends
          nothing by itself. The agent can read
          and search your clone, and it can’t post anything. It can’t change your code either, unless you turn on editing
          for your own requests in Settings → Ask; then it works in a checkout of that request’s branch. <Link to="/ask"
          className="text-link inline">How each agent is held to that</Link>.
        </p>
        <p>
          To make that checkout, Mrow runs <code>git fetch</code> in your clone for the request’s branch, from the
          remote it’s on, with whatever sign-in git already has there.
        </p>
      </Chapter>

      <Chapter id="updates" title="Updates, every few hours">
        <p>
          Builds from the releases check for a new version shortly after launch and then every six hours. Each check
          downloads <code>latest.json</code> from this project’s GitHub releases with <code>curl</code>, sending nothing
          but a <code>Mrow/&lt;version&gt;</code> user agent. When there’s a new version, Mrow downloads it from the same
          place, checks its signature and checksum, and puts it in place when you click Restart to Update.
        </p>
        <p>Turn it off in Settings → Updates. A build you made from source never checks.</p>
      </Chapter>

      <Chapter id="kept" title="What it keeps">
        <p>Everything Mrow keeps is in files on your computer, and none of it is sent anywhere.</p>
        <p>
          Its own folder (<code>~/Library/Application Support/Mrow</code> on macOS, <code>~/.config/mrow</code> on
          Linux) holds your settings and snoozes, the inbox, your starred reviewers, the tabs you had open, where each
          project’s clone is, which chat goes with which request, and the models your agent last offered. It holds where
          the window was and how big, so it opens there again; on Wayland the desktop keeps that to itself, so there’s
          nothing to save.
        </p>
        <p>
          For each review it also holds when you last looked at it, the commits you marked viewed or skipped, the files
          you marked Viewed, each with a fingerprint of its diff, and the commit and list of files your last approval or
          review was sent on.{' '}
          <Link to="/reviewing" hash="since" className="text-link inline">
            Since your review
          </Link>{' '}
          compares the request against those after a push.
        </p>
        <p>
          Comments you haven’t sent are saved in <code>drafts.json</code> in the same folder, so quitting doesn’t lose
          them: new comments, replies, comments on a line and review summaries, up to 200, each dropped thirty days
          after you last touched it. One on a line is kept with that line’s text and its commit, to find the line again.
          Pictures uploaded to a GitLab project are kept in that folder too, once Mrow has shown them.
        </p>
        <p>
          So it can open with something on screen, Mrow keeps each account’s lists and the changes and threads of the last
          20 requests you opened, up to 64 MB, in its cache folder (<code>~/Library/Caches/Mrow</code>,{' '}
          <code>~/.cache/mrow</code>). Downloaded updates go there too, with the folders the agents run in and a short
          log of what the graphics library reported about itself.
        </p>
        <p>
          If you let the agent edit your own requests, the checkout it works in is kept in <code>worktrees</code>, under{' '}
          <code>~/Library/Application Support/Mrow</code> or <code>~/.local/share/mrow</code>, unless your clone already
          has the branch checked out.
        </p>
      </Chapter>
    </Page>
  )
}
