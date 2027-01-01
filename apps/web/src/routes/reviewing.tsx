import { createFileRoute, Link } from '@tanstack/react-router'
import { Chapter, KeyList, Keys, PageHead } from '../components/Chapter'
import { AccountsFigure, FinishFigure, GuideFigure, QueueFigure, ReviewFigure, SinceFigure } from '../components/figures'
import { Page } from '../components/Layout'
import { seo } from '../lib/site'

export const Route = createFileRoute('/reviewing')({
  head: () =>
    seo({
      path: '/reviewing',
      title: 'Reviewing in Mrow',
      description:
        'The reviews waiting on you, sorted by when you were asked. Each opens in three tabs, Overview, Changes and Conversation. After a push it says which files to read again, and you finish it in the app: resolve threads, hold comments, then comment, request changes or approve.',
    }),
  component: Reviewing,
})

function Reviewing() {
  return (
    <Page>
      <PageHead title="The reviews waiting on you">
        <p>
          Mrow keeps the requests you were asked to review in one list, newest ask first. Each one opens in three tabs, and
          you can see it through to the end without going to the browser.
        </p>
      </PageHead>

      <Chapter
        id="queue"
        title="Sorted by when you were asked"
        aside={
          <>
            <p>
              On macOS the Dock badge counts what’s waiting on you. A new review request, or one asked again, sends a
              notification and lands in the <Link to="/mine" hash="inbox" className="text-link inline">inbox</Link>, and so
              does a push to one you asked changes on.
            </p>
            <p>
              Mrow refreshes every five minutes (you can change that) and whenever you come back to it. If GitHub or
              GitLab asks it to slow down, it holds its own refreshes for that account for a while, and says so at the
              foot of the sidebar.
            </p>
            <KeyList items={[[['⌘1', '⌘2', '⌘3', '⌘4'], 'To review, Reviewed, Mine, Done']]} />
          </>
        }
        figure={<QueueFigure />}
      >
        <p>
          Most review lists sort by when a request was opened or last touched. Mrow sorts by the moment you were asked to
          look. When someone asks again after pushing fixes, the request comes back to the top of Today, and its row says
          who asked again. An ordinary row is its title, its number and its author.
        </p>
        <p>
          The list falls into Today, Yesterday, This week, This month and Older. Anything that has waited on you for more
          than two days shows its age in clay, so the old ones don’t hide under the new.
        </p>
        <p>
          Ask for changes and the request gets out of your way. It waits in a folded <em>Waiting on authors</em> at the
          end of To review, out of the count and the badge, until its author pushes. Then it rises to{' '}
          <em>Changes came in</em> at the top, with who pushed and when. <strong>Review Again</strong> brings one back
          without waiting.
        </p>
      </Chapter>

      <Chapter
        id="review"
        title="Overview, Changes, Conversation"
        aside={
          <KeyList
            items={[
              [['⌥⌘1', '⌥⌘2', '⌥⌘3'], 'Overview, Changes, Conversation'],
              [['J', 'K'], 'Next or previous file, in Changes'],
              [['L', 'H'], 'Next or previous hunk'],
              [['N', 'P'], 'Next or previous open thread'],
              [['R', 'E', 'C'], 'Reply to the thread, resolve or reopen it, write a comment'],
              [['⌘['], 'Go back to where you were before a jump'],
              [['⇧⌘A'], 'Approve'],
            ]}
          />
        }
        figure={<ReviewFigure />}
      >
        <p>
          A review is three tabs under a bar that stays put. <strong>Overview</strong> has who asked and when, one card
          that says how your review stands and takes you into it, and the description rendered the way its author wrote
          it. <strong>Changes</strong> lists the files, how many you’ve viewed, then each diff with syntax highlighting
          and line numbers. <strong>Conversation</strong> has every thread, those on lines too, then a box to add to it.
          A thread’s file and line take you to that line in Changes.
        </p>
        <p>
          In Changes a thread hangs from the line it’s about: a mark in that line’s gutter, and under it a card that
          starts where the code does. A resolved thread with nothing new in it folds to one row, and opens when you
          press it or step to it.
        </p>
        <p>
          The bar holds the way out to GitHub or GitLab, Review and Approve on every tab, so a quick approval never
          takes a scroll. Approve names the commit you read. Once Mrow has seen new commits arrive, at a refresh, it
          says so and loads them instead of approving what you haven’t seen. Each tab keeps its place when you leave it.
        </p>
        <p>
          The keys walk you through it. <Keys keys={['J']} /> and <Keys keys={['K']} /> go from file to file,{' '}
          <Keys keys={['L']} /> and <Keys keys={['H']} /> from hunk to hunk, and <Keys keys={['N']} /> and{' '}
          <Keys keys={['P']} /> from open thread to open thread. <Keys keys={['R']} /> replies to the thread you’re on,{' '}
          <Keys keys={['E']} /> resolves it or reopens it, and <Keys keys={['C']} /> starts a comment. After any jump,{' '}
          <Keys keys={['⌘[']} /> takes you back to where you were. Past eight files, the list groups them by folder,
          each with how many you’ve viewed and how many lines it changes, folded so the first diff still starts on the
          first screen. <strong>Hide Files</strong> folds the list away, leaving the count in the toolbar.
        </p>
        <p>
          When the request is one of a stack, Overview shows where it sits: every part in order, the ones you weren’t
          asked to review marked as context, and a way to each. Pictures and diagrams in a description or comment open
          in a viewer you can zoom, with <Keys keys={['←']} /> and <Keys keys={['→']} /> between them.
        </p>
        <p>
          Reading text is set in Charis SIL, a serif made for long reading. The interface is Inter and the code is Geist
          Mono.
        </p>
      </Chapter>

      <Chapter
        id="reading"
        title="Start Reading, and an order to read in"
        aside={
          <>
            <p>
              Authors add a walkthrough with <strong>Edit</strong> on their own request. Mrow reads up to 24 steps, and
              only paths that are in the diff.
            </p>
            <KeyList items={[[['V'], 'Mark the file viewed and go on to the next']]} />
          </>
        }
        figureWidth="text"
        figure={<GuideFigure />}
      >
        <p>
          The card on Overview is the way in. On a first visit it says how many files there are, and{' '}
          <strong>Start Reading</strong> opens the first. Once you’ve viewed some it reads{' '}
          <strong>Continue Reading</strong>, and names the next one.
        </p>
        <p>
          An author can give the files an order. A <code>## Review guide</code> heading in the description, over a list
          of paths in backticks with a note after each, is a walkthrough. The card counts its steps, Changes lists
          those files first in the author’s order, and each note sits above its file’s diff. A line over the list says
          why it’s in the order it is, and the menu beside it puts the files back <strong>As the Forge Lists Them</strong>.
        </p>
        <p>
          <Keys keys={['V']} /> marks the file viewed and goes on to the next in whichever order shows. In a reading
          order, after the last file it takes you back to Overview.
        </p>
        <p>
          Chips over the list hide <strong>Tests</strong>, <strong>Stories</strong> and <strong>Generated</strong> files,
          each with its count, from the list and from the diffs. While anything is hidden, a line above Changes says how
          many files that is and how many open threads are on them, with <strong>Show All</strong>.{' '}
          <strong>Exported changes</strong> narrows the other way, to the files whose <code>pub</code> or{' '}
          <code>export</code> declarations changed; a count under such a file’s header opens to jump to those lines.
        </p>
      </Chapter>

      <Chapter
        id="since"
        title="Back after a push"
        aside={
          <p>
            Mrow compares against the Viewed marks and the list of files it saved when you sent your review, with no
            clone needed. When it lacks something to compare, such as a review you sent from the browser, it says so
            instead of guessing.
          </p>
        }
        figure={<SinceFigure />}
      >
        <p>
          You sent your review, or approved, and the author pushed again. <strong>Since your review</strong> says which
          files to read again and why: a diff that changed, a file new to the request or gone from it, a reply you
          haven’t seen, a thread left behind on older lines.
        </p>
        <p>
          The card on Overview leads with it, and <strong>Continue Reading</strong> goes to those files. In Changes each
          of their rows says its reason, the ones that changed again come first, and a file whose diff is the one you
          viewed stays viewed. <strong>All Changes</strong> takes you to the whole list.
        </p>
      </Chapter>

      <Chapter
        id="finish"
        title="Finish the review here"
        aside={
          <>
            <p>
              GitHub can’t hold a comment on the whole pull request in a review, or a reply to a conversation comment.
              Those post at once, and the summary stands in for the first. On GitLab, Request Changes uses GitLab’s own
              requested-changes state.
            </p>
            <KeyList
              items={[
                [['⌘↩'], 'Post the comment, or add it to your review once one is started'],
                [['⇧⌘R'], 'Finish Review'],
                [['⌘↩', '⇧⌘↩', '⌥⌘↩'], 'In the panel: Comment, Approve, Request Changes'],
                [['esc'], 'Close the panel'],
              ]}
            />
          </>
        }
        figure={<FinishFigure />}
      >
        <p>
          Every thread that can be resolved has <strong>Resolve</strong> under it, and <strong>Unresolve</strong> once
          it is. Resolved threads are marked and set in a quieter ink, so the open ones stand out.
        </p>
        <p>
          A comment can post at once, or wait. <strong>Start a Review</strong> holds it in a pending review on the forge,
          where only you can see it. After that, <Keys keys={['⌘↩']} /> adds each comment to the review, with <strong>Comment Now</strong>{' '}
          beside it for one that shouldn’t wait. A reply to a thread waits the same way. Pending comments show where
          they’ll land, marked Pending, and you can edit or delete them until they go.
        </p>
        <p>
          <strong>Review</strong> in the bar counts what you’re holding and opens “Finish your review”. It lists every
          pending comment in the order Changes shows their files, each with its place, Edit and Delete, then how many
          files you viewed, so you can reread what’s about to go out. Add a summary if you want one, then{' '}
          <strong>Comment</strong>, <strong>Request Changes</strong> or <strong>Approve</strong>, and everything posts
          together. Approve is still one press when nothing is held; with comments pending, it opens the panel so they
          don’t go out unseen.
        </p>
        <p>
          A comment you’re still writing isn’t lost either. Quit Mrow and it’s in its box when you come back. If the
          author changed the line it was on, Mrow keeps your words in a row under the bar, to copy or discard, instead
          of putting them on a line they weren’t about.
        </p>
      </Chapter>

      <Chapter
        id="snooze"
        title="Snooze what can wait"
        aside={
          <>
            <p>Snoozes last across launches, and end when the request merges or closes.</p>
            <KeyList
              items={[
                [['⇧⌘S'], 'Snooze until morning'],
                [['⌘Z'], 'Take it back, while its message is up'],
              ]}
            />
          </>
        }
      >
        <p>
          Snooze a request until morning, 9:00 on the next working day, so a Friday snooze comes back on Monday. Or snooze
          it until something changes on it, or mute it until you unmute it. It leaves the list, the count and the badge,
          and waits in a fold at the end of the list that says when each one comes back. A message at the foot of the
          window says what you did and offers <strong>Undo</strong>.
        </p>
        <p>
          A snoozed request doesn’t notify you. The change that ends a snooze does, as any change would. It works the same
          on your own requests in Mine.
        </p>
      </Chapter>

      <Chapter
        id="tabs"
        title="A few open at once"
        aside={
          <KeyList
            items={[
              [['⌘T'], 'Keep in a tab'],
              [['⌘W', '⌥⌘W'], 'Close the tab, close the others'],
              [['⌃Tab', '⇧⌘]', '⇧⌘['], 'Next or previous tab'],
            ]}
          />
        }
      >
        <p>
          A single click on a row previews it in a tab that the next click replaces. Double-click, or press <Keys keys={['⌘T']} />,
          to keep it, and move between the reviews you’re partway through without losing your place in any of them.
        </p>
      </Chapter>

      <Chapter
        id="accounts"
        title="GitHub and GitLab, one switcher"
        aside={
          <>
            <p>
              Sign in once with <code>gh auth login</code> or <code>glab auth login</code>. Mrow uses whatever those tools
              are signed in to.
            </p>
            <KeyList
              items={[
                [['⌃1', '⌃2'], 'Switch account'],
                [['⌃0'], 'All accounts'],
              ]}
            />
          </>
        }
        figure={<AccountsFigure />}
      >
        <p>
          Mrow reads GitHub through the <code>gh</code> command-line tool and GitLab through <code>glab</code>. Signed in
          to both? The switcher at the top of the sidebar flips between them, the way you’d switch teams in a chat app.
          Or choose <strong>All Accounts</strong> there, and both share every list, each row marked with the account
          it’s from.
        </p>
        <p>
          Either way both refresh together, so the badge and notifications cover both, and the command palette finds a
          request in any list of either account. In Settings you can turn either off, or point it at a GitHub
          Enterprise or self-hosted GitLab host.
        </p>
      </Chapter>

      <Chapter
        id="experiments"
        title="Experiments, switched off until you ask"
        aside={<p>An experiment may change, or go, from one release to the next.</p>}
      >
        <p>
          Some features are still being tried. Each has its own switch in Settings → Experimental and does nothing
          until it’s on.
        </p>
        <ul className="needs">
          <li>
            <strong>Find in a review</strong>: <Keys keys={['⌘F']} /> searches the open review’s changes, comments or
            description instead of filtering the list
          </li>
          <li>
            <strong>Comment on several lines</strong>: drag down the line numbers, or Shift-click one, and one comment
            goes on the lines between
          </li>
          <li>
            <strong>Compare changed pictures</strong>: a picture’s old and new versions side by side, under a divider,
            or one over the other
          </li>
          <li>
            <strong>Review windows</strong>: a request in a window of its own
          </li>
          <li>
            <strong>Snooze until a date</strong>: a calendar for the morning a request should come back
          </li>
          <li>
            <strong>Filter changed files</strong>: a field over the file list in Changes that narrows it to the paths
            you type
          </li>
          <li>
            <strong>Previews on hover</strong>: rest the pointer on a request’s number or a person’s picture for a card
            of what Mrow already knows
          </li>
          <li>
            <strong>Checkpoints and function analysis</strong>: compare two revisions from your local clone, and list
            changed functions with their possible callers
          </li>
        </ul>
        <p>
          The rest are <strong>Reorder tabs by dragging</strong>, <strong>Custom shortcuts</strong>,{' '}
          <strong>Check spelling in comments</strong>, <strong>Find in job logs</strong>, <strong>Insights</strong>{' '}
          and <strong>Show commits while they load</strong>.
        </p>
      </Chapter>
    </Page>
  )
}
