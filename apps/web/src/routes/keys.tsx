import { createFileRoute } from '@tanstack/react-router'
import { Keys, PageHead } from '../components/Chapter'
import { Page } from '../components/Layout'
import { seo } from '../lib/site'

export const Route = createFileRoute('/keys')({
  head: () =>
    seo({
      path: '/keys',
      title: 'Mrow’s keyboard shortcuts',
      description: 'Every keyboard shortcut in Mrow, for its lists, reviews, tabs and Ask, on macOS and Linux.',
    }),
  component: KeysPage,
})

// COMMANDS and the letter keys in apps/desktop/src/ui/actions.rs, then the keys its lists and
// panels take themselves (sidebar.rs, inbox.rs, detail/outbox.rs, lightbox.rs).
const GROUPS: { title: string; note?: string; keys: [string[], string][] }[] = [
  {
    title: 'Lists',
    keys: [
      [['⌘1', '⌘2', '⌘3', '⌘4'], 'To review, Reviewed, Mine, Done'],
      [['⌃1', '⌃2', '⌃0'], 'The first account, the second, All accounts'],
      [['↑', '↓'], 'Move through the list, the heads of its folds and stacks too'],
      [['J', 'K'], 'Next or previous request'],
      [['Home', 'End'], 'The top or the end of the list'],
      [['Page Up', 'Page Down'], 'A page up or down'],
      [['↩'], 'Open the selected request in the browser; on a fold or a stack, open or close it'],
      [['→', '←'], 'Show what’s folded away, in Mine every part of the stacks too; fold it again'],
      [['⌘K', '⌘F'], 'Filter the list'],
      [['⇧⌘S'], 'Snooze until morning'],
      [['⌘Z'], 'Take back a snooze or a mute, while its message is up'],
      [['⌘R'], 'Refresh'],
      [['⌃⌘S'], 'Show or hide the sidebar'],
    ],
  },
  {
    title: 'The inbox',
    keys: [
      [['⇧⌘I'], 'Open or close the inbox'],
      [['↑', '↓', 'J', 'K'], 'Move through the requests in it'],
      [['Home', 'End', 'Page Up', 'Page Down'], 'The top, the end, a page up or down'],
      [['↩'], 'Open what changed on the request'],
      [['Delete'], 'Mark the request’s updates done and go on to the next'],
    ],
  },
  {
    title: 'A review',
    keys: [
      [['⌥⌘1', '⌥⌘2', '⌥⌘3'], 'Overview, Changes, Conversation'],
      [['J', 'K'], 'Next or previous file, in Changes'],
      [['L', 'H'], 'Next or previous hunk, in Changes'],
      [[']', '['], 'Next or previous commit, when Changes lists commits'],
      [['⌘['], 'Go back to the place before a jump in this review'],
      [['N', 'P'], 'Next or previous open thread'],
      [['⇧N', '⇧P'], 'Next or previous thread, resolved ones too'],
      [['V'], 'Mark the file viewed and go on to the next, in the order the files show in'],
      [['R'], 'Reply to the thread'],
      [['E'], 'Resolve the thread, or reopen it'],
      [['C'], 'Write a comment'],
      [['⌘↩'], 'Post the comment; once a review is started, add it to the review'],
      [['⇧⌘A'], 'Approve; with comments pending, open Finish Review'],
      [['⌥⌘]', '⌥⌘['], 'Next or previous review'],
      [['⌘O'], 'Open in GitHub or GitLab'],
      [['⇧⌘C'], 'Copy the link'],
      [['←', '→'], 'Previous or next picture, with one open in the viewer'],
      [['⌘C'], 'Copy the picture open in the viewer'],
    ],
  },
  {
    title: 'Finish Review',
    keys: [
      [['⇧⌘R'], 'Open or close the panel'],
      [['⌘↩'], 'Comment'],
      [['⇧⌘↩'], 'Approve'],
      [['⌥⌘↩'], 'Request Changes'],
      [['esc'], 'Close the panel'],
    ],
  },
  {
    title: 'Tabs',
    keys: [
      [['⌘T'], 'Keep in a tab'],
      [['⌘W', '⌥⌘W'], 'Close the tab, close the others'],
      [['⌃Tab', '⇧⌘]'], 'Next tab'],
      [['⌃⇧Tab', '⇧⌘['], 'Previous tab'],
    ],
  },
  {
    title: 'Ask',
    keys: [
      [['⌘L'], 'Open or close the chat'],
      [['⇧⌘L'], 'New chat'],
      [['⌥⌘L'], 'Choose the model and its effort'],
      [['esc'], 'Stop the answer'],
    ],
  },
  {
    title: 'Mrow',
    keys: [
      [['⇧⌘P'], 'Command palette: run a command, or go to a request'],
      [['⌘,'], 'Settings'],
    ],
  },
  {
    title: 'Experiments',
    note: 'Each of these works once its experiment is switched on in Settings → Experimental. One more, Custom shortcuts, lets you give a command keys of your own in Settings → Shortcuts; the plain letters stay as they are.',
    keys: [
      [['⌘F'], 'Find in the open review, instead of filtering the list (Find in a review)'],
      [['⌘G', '⇧⌘G'], 'Next or previous match (Find in a review, Find in job logs)'],
      [['⌥⌘O'], 'Open the request in a window of its own (Review windows)'],
      [['⌥←', '⌥→'], 'Move the tab left or right (Reorder tabs by dragging)'],
    ],
  },
]

function KeysPage() {
  return (
    <Page>
      <PageHead title="The common actions have keys">
        <p>
          You can work through a morning’s reviews without touching the trackpad. <Keys keys={['⇧⌘P']} /> opens the command
          palette, which finds a command by name, shows its key if it has one and runs it either way. With Custom
          shortcuts switched on in Settings → Experimental, Settings → Shortcuts lets you give the rest keys of your own. On
          Linux, Ctrl stands in for ⌘ and Alt for ⌥, and switching accounts is Alt+1, Alt+2 and Alt+0. The keys below are
          written for the computer you’re reading this on.
        </p>
      </PageHead>
      <div className="chapter keys-chapter">
        <table className="shortcuts">
          <caption className="sr-only">Keyboard shortcuts</caption>
          {GROUPS.map((g) => (
            <tbody key={g.title}>
              <tr>
                <th scope="colgroup" colSpan={2}>
                  {g.title}
                </th>
              </tr>
              {g.note && (
                <tr className="shortcuts-note">
                  <td colSpan={2}>{g.note}</td>
                </tr>
              )}
              {g.keys.map(([keys, action]) => (
                <tr key={action}>
                  <td>
                    <Keys keys={keys} />
                  </td>
                  <td>{action}</td>
                </tr>
              ))}
            </tbody>
          ))}
        </table>
      </div>
    </Page>
  )
}
