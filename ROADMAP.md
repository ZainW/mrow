# Roadmap

What Mrow could do next. Nothing here is promised or scheduled; the order within a section is
roughly by value.

## Shipped

- **v0.1.0**: the review queue from GitLab and GitHub on macOS and Linux; Ask with Claude,
  opencode or pi drafting comments you approve; Mine, stacks, merging, the inbox and
  notifications; one Mrow per user on Linux; a review as one page with a contents rail.
- **v0.1.1**: a macOS disk image beside the archive, with the release signed with a Developer
  ID and notarized.
- **v0.2.0**: a review in three tabs (Overview, Changes, Conversation); finishing a review in
  the app with resolved threads, pending reviews and Request Changes; pipeline jobs with
  per-job retry, diff context, editing your own comments, managing your own requests, loading
  ahead and Mermaid diagrams.
- **v0.3.0**: open threads no longer block merging and actions show as done once confirmed;
  steering Ask mid-answer; the command palette, review keys, file folders, snoozing and opening
  filled from disk; requests you asked changes on wait in a fold until the author pushes.
- **v0.3.1**: open threads no longer hold the merge of an approved request.
- **v0.4.0**: 41 Rex themes from a redesigned Settings sheet; Ask can edit and run commands on
  your own requests in a checkout; review commit by commit with unified, inline or split
  diffs; a What's New sheet after updates with a demo.
- **v0.4.1**: readable small and muted text and controls in every theme, with fixes to
  messages, the inbox, the reviewer picker, Ask and Settings; What's New entries and demos live
  in `releases.json` and on the site.
- **v0.5.0**: favourite and default reviewers; hiding tests, stories and generated files in
  Changes and a Shape tab (since retired); reference links, streamed answers and notifications
  on Linux.
- **v0.6.0**: panes, sheets and popovers move instead of snapping, with Reduce Motion
  respected; a changed account refreshes the queue however Settings closes.

## On main, not released

### Reviewing

- Approving sends the commit you read, says so when new changes have arrived instead of approving them, and waits until the changes have loaded.
- A notice under a review's bar reloads the changes when new ones arrive.
- **Finish Review** (⇧⌘R) opens a panel listing the comments held in your review, in Changes order, with Edit and Delete, how much was viewed, and keys for Comment, Approve and Request Changes.
- A reply to a thread is held in your pending review until you send the review; on GitHub, replies to conversation comments post straight away.
- A review's Overview shows where it sits in its stack, with context parts you weren't asked to review, and jumps between its parts.
- A resolved thread reads as finished, not switched off.
- A failed load of the changes or the conversation offers **Try Again** in one error card.
- A job's log shows in its colours and draws only the lines in view.

### Coming back to a review

- **Start Reading / Continue Reading** is one card on Overview for every request you review: on a first visit it counts the files and the author's `## Review guide` steps; on a return it leads with Since your review. Changes lists files changed again first, then the walkthrough, then the rest, with a line saying why and a choice of "As the forge lists them"; V goes on through that order and, while a reading order applies, after the last file, back to Overview, saying how many files the quick filter still hides.
- **Since your review** in Overview and Changes lists files to revisit after a push: changed patches, new or gone files, unseen replies, threads on older lines and unviewed files; it says when it can't compare.
- A comment you were writing is still there after Mrow quits. One on a line comes back on that line only while the line reads the same, follows it when it has moved, and when it has changed is kept in a row under the review's bar, to copy or discard.
- Mrow reopens where it was closed, at the size it had.

### The queue

- **All accounts** puts both accounts in every list, marks each row with its forge, and lets the command palette find a request in any list of either account.
- Before any account works, a first-run card says for each forge whether its tool is missing, at the wrong path, switched off or signed out, with the next step and **Check Again**.
- A forge that asks Mrow to slow down pauses its automatic refreshes and says so in the sidebar's footer.
- The queue and the conversation show an outline while they load for the first time.
- The inbox groups updates into one row per request and opens the thing that changed (the thread, the failed job, the new commits); it hears replies to you and mentions too.
- Messages stack and wait while you read them, and ⌘Z takes back a snooze or mute while its message is up; an Undo that came too late says so.
- A banner clicked while Mrow was starting opens its request in the app.
- Queue rows show one meta line, with a reason line when there is news; the four lists stay on one line in a narrow window, and narrow cards keep 22-point margins.
- Dark-theme marks and controls are easier to tell apart: selected rows, failed-pipeline marks, label chips and checkboxes.

### Your own requests

- Mine's section titles sit a step above its date headings, and its rows are tighter.

### Ask

- Every hunk has **Ask** and **Explain**: Ask attaches the hunk to the chat, Explain also sends a fixed question about it.
- **Check my review** in the Finish Review panel attaches your held comments to Ask with a question about them, and sends nothing until you do.
- A comment the agent drafts can join your pending review instead of posting at once.

### Reading diffs and pictures

- Pictures and diagrams in comments open in a zoomable viewer with ← and → between them, and a button or ⌘C copies the picture.
- The quick filter in Changes hides tests, stories and generated files without an experiment; it counts each kind, keeps a line above Changes saying what is hidden and how many open threads are in it, and **Show All** clears it.
- **Exported changes** marks files whose `pub` or `export` declarations changed, expands under a file header to jump to those lines, and filters Changes to those files.
- Changes gives code more room, sets hunk ranges and their context apart, makes changed words and file names easier to read, and puts the viewed progress beside its count.
- Wrapped code is indented with a continuation mark in the gutter, gutters fit the line numbers, and long lines fade at the side they scroll past.
- Rune's own diff view draws every diff in Changes, as Unified or Split; the Inline layout and the experiment's switch are gone. The file list stays over the diff in a scroller of its own, and **Hide Files** folds it to its toolbar.

### Keyboard and accessibility

- Tab reaches every action button, the header, sidebar and tab buttons, a file's fold and Viewed, a thread's Reply and Resolve, and a long diff's rows that haven't been drawn yet.
- E resolves or reopens the thread the keys are on; C, R, Reply and Edit put the caret in the comment box on the tab that's open.
- The queue and inbox move with Home, End and the paging keys; folds and stacks open from the keyboard, and Delete after Delete clears what's new in the inbox.
- A review's tabs move with the arrow keys, Home and End, and a screen reader hears which is open; the header's tabs move with the arrows, close with a middle click and scroll when they don't fit.
- The sidebar and Ask pane resize with the arrow keys, and a double click on a divider restores its default width.
- The command palette and reviewer picker page through their lists, arrows go round the ends, and a held arrow stops at the end.
- Settings tabs and theme swatches move with the arrow keys, and the days Done looks back can be typed.
- Fields show a focus ring while edited; a message at the foot of the window is announced once, progress bars read out their value, and an Ask answer can be copied from the keyboard.
- Tips share one look in every theme and draw a command's keys as keycaps.

### Experiments

- Checkpoints and function analysis (experimental, the old Guided review switch): save a checkpoint on this device, compare two revisions from your local clone and **Analyze functions** for changed functions and possible callers. Start and Continue Reading, the reading order and the author's walkthrough no longer need it.
- Reorder tabs by dragging (experimental): move header tabs by drag or ⌥← and ⌥→, and keep the order.
- Snooze until a date (experimental): **Pick a Date…** opens a calendar for the morning a request should come back.
- Find in job logs (experimental): a Find bar on a job's open log marks matches and steps between them.
- Custom shortcuts (experimental): choose your own keys for commands in Settings → Shortcuts; tips and menus follow them.
- Insights (experimental): charts how long reviews have waited, who is waiting, where your own requests stand and how many reviews you did each day.
- Check spelling in comments (experimental): marks misspelled words in comments, review summaries, titles and descriptions.
- Find in a review (experimental): ⌘F searches the open review's changes, comments or description instead of filtering the list.
- Previews on hover (experimental): rest the pointer on a request reference or a person's picture for a card of what Mrow knows.
- Filter changed files (experimental): a field over the Changes file list narrows it to the paths typed.
- Review windows (experimental): open a request in a window of its own.
- Comment on several lines (experimental): drag down line numbers or Shift-click one to leave one comment on the lines between.
- Compare changed pictures (experimental): see a picture's old and new versions side by side, under a divider, or one over the other.

## Not verified against a live forge

- Resolving threads, holding comments in a pending review and submitting a review haven't been
  run against either forge; GitLab's Request Changes needs 17.x, and GitHub can't hold a
  comment on the whole pull request in a review, so there the summary stands in.
- Approvals that send the commit that was read haven't been run against either forge.
- GitHub is asked which commit a pending review was started on (`commit { oid }` on the review,
  from its GraphQL schema), so an approval is never submitted with one started on another
  commit; that answer hasn't been read from GitHub itself.
- On GitLab an approving review now approves first and publishes the comments and the summary
  after; that order, and what Mrow says and shows when a later step fails, haven't been run
  against a GitLab host.
- Replies held in a pending review haven't been run against either forge (GitHub can't hold a
  reply to a conversation comment in a review, so those post at once).
- The lookups that find the other parts of a stack haven't been run against either forge.
- The rate-limit messages Mrow recognizes are taken from what `gh` and `glab` document and
  print, not yet seen from a live forge.
- Reply and mention events in the inbox haven't been seen from a live forge.
- GitLab reviewer changes use `mergeRequestSetReviewers` with `operationMode`; after a rebase,
  a `merge_error` left over from an earlier merge could read as the rebase failing.
- GitHub only re-runs Actions jobs, names a check's stage after its app, can't take a comment
  on a line outside the diff, and merges the base in rather than rebasing; a closed request
  leaves Mine at the next refresh.
- The GitLab side of Mine is written but hasn't been run against a GitLab host yet, and none of
  the merge actions have been run against a real request on either forge.
- The tabs haven't been run on macOS (menu bar included), against live forge data, or through
  the frame-time benchmark.
- Banners on Linux have been posted to a real daemon, but a click on one hasn't been tried.
- The disk cache hasn't been run against a forge, and nothing has run on macOS.

## Next

- Actions on the banner (Open threads, Merge, Open job), and a waiting count on Linux.
- Reason lines that need more than the queue has: "pushed 3 commits and asked again".
- A comment on a whole file (C comments on the request today).
- Suggestion blocks.
- Filter by project or label, and group by repository.
- Failed jobs by name, with links, behind the pipeline chip.
- A setting for whether team review requests and mentions count as your turn.
- More than one account per forge (github.com and an Enterprise host, two GitLab hosts).
- "Review this" in Ask: a summary, the risky parts and drafted line comments, as a pending
  review.
- A text-size setting.
- Stacks across forks or projects.
