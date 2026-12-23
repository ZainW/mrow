# Mrow

Monorepo: `apps/desktop` (Rust app on Anomaly's Rune, macOS and Linux) and `apps/web` (TanStack
Start site, pnpm).

## Commands

- App (`apps/desktop`): `cargo build`, `scripts/test.sh [part of a name]` (`cargo test` over several processes, since tests that share the settings wait on one lock).
  - Install on macOS: `scripts/install.sh` builds `dist/Mrow.app` (bundle id `com.zain.mrow`) and
    replaces `~/Applications/Mrow.app`. `scripts/dmg.sh` wraps that bundle in the disk image
    releases ship, zipped as `mrow-<version>-macos-aarch64.zip`, beside the archive (the archive is what the updater and `get.sh` fetch).
  - Linux: `scripts/package-linux.sh [--install]` on Linux makes `dist/mrow-linux-<arch>.tar.gz`;
    `scripts/docker-linux.sh` builds the same from macOS in Docker (`PLATFORM=linux/amd64` for
    x86_64). Headless renders on Linux need Mesa 24+ lavapipe (Ubuntu 24.04, not Debian bookworm).
  - Live read-only check: `target/debug/mrow --queue github` (or `gitlab`). Cursor agent check:
    `target/debug/mrow --ask-models [question]`. `target/debug/mrow --banner` posts one fictional
    notification and waits 15 seconds for a click.
  - `~/.cache/mrow/rune.log` keeps what Rune reports about itself (a downgraded GPU backend, a lost
    device, a surface it couldn't replace), which a window launcher from the dock has no console to
    show. Headless runs fail on duplicate sibling keys; `RUNE_STRICT_KEYS=1` does the same live.
  - Fictional scenes to PNG: `target/debug/mrow --scene <name> --size 1240x820 --snap <png>` (scenes
    include `to-review`, `changes`, `discussion` (a review's three tabs), `since-review` (files to revisit after a push), `load-failed` (a load that failed, as the card and Ask say it), `approve-waits` (Approve switched off while the changes load, its tip saying why), `approve-draft` and `approve-failed` (Approve drawn neutral on a draft and under a failed pipeline, its tip saying why), `unplaced-draft` (a comment that was being written on a line that has since changed, in its row under the bar), `start-file` and `thread-line`
    (jumps into the Changes tab; `thread-line-inline` and `thread-line-split` are the same in those layouts; `thread-fold`, `thread-fold-inline` and `thread-fold-split` have a resolved thread folded to its row over an open one), `line-range` and `line-range-thread` (the experimental comment on several lines: lines picked with their box open, and a thread left on several), `big-diff`, `huge-diff`, `files-hidden` (the file list folded to its toolbar, on a full page), `ask`, `ask-chat`, `ask-review` (my held comments attached to Ask, "Check my review" typed and unsent), `hunk-ask` (a hunk's Ask and Explain, with Ask open beside it; they shrink to icons there, and `changes` at 1500 wide shows them written out), `ask-comment` (drafted comments with Add to Review, since the fixture's review holds comments), `ask-steer`, `ask-edit` (an agent that changed my own branch), `ask-long` (a chat of sixty turns, at its end), `review-outbox` (the review panel listing four pending comments, one on a line that has changed, and how much was viewed; `review-outbox-earlier` is the panel after an approval that wasn't sent because the pending comments were written on another commit, `review-outbox-many` has fifteen, so its list scrolls, `review-outbox-one` a single one, `review-outbox-mine` is the panel on a request of my own, where Comment is the only verdict, and `review-outbox-mine-summary` is that panel once the comments have gone out and the summary hasn't: nothing pending, and still there for the summary), `mine`, `mine-stack`, `diff-inline`, `diff-split`,
    `hunk-mark` and `hunk-mark-split` (the hunk H and L are on),
    `commits`, `commits-fresh` (review by commit), `find-changes`, `find-empty`, `find-discussion` (the experimental find in a review), `changes-filtered`, `changes-filter-open`,
    `changes-filtered-empty`, `changes-filtered-thread` (the quick filter in Changes), `overview-first` and `overview-return` (the one card that opens a review: a first visit with the author's walkthrough, and back after a push), `changes-reading` (the walkthrough's order and the line over the list), `changes-stacked` (everything the top of Changes can carry at once: new commits arrived, files hidden, five files to revisit, a walkthrough; `guide`, `comparison`, `functions`, `guide-ask` and `impact` are the experimental checkpoints and analysis), `changes-exports`
    (export counts, the Exported changes chip and an open disclosure),
    `settings` (its Accounts tab), `settings-queue`, `settings-notifications`, `settings-ask`, `settings-appearance`, `settings-updates`, `settings-accounts-long` (a host, a path and a sign-in error too long for their rows), `settings-experimental`, `settings-experimental-on` (some experiments ticked), `settings-shortcuts` (the experimental custom shortcuts), `snooze-date` and
    `snooze-date-command` (the experimental calendar of the snooze menus' Pick a Date…, hung from a
    row and centred as the menu bar opens it), `pipeline` and
    `pipeline-mine` (a request's jobs, a failed job's log open in its colours), `pipeline-log-search`
    (the experimental find in that log; the jobs sit under the overview, so draw these three at
    `--size 1240x2300`), `composer-spellcheck` (the
    experimental spelling check in a comment box; its marks need the system's dictionaries, so draw it
    with `--at 2 --settle` and, on Linux, Hunspell dictionaries installed or `DICPATH` set), `whats-new-latest` (the
    sheet as an update shows it, hero or not), `whats-new-long` (a made-up entry with a long headline, a demo and five features), `lightbox-thread` (a thread with screenshots and a
    diagram), `lightbox` and `lightbox-diagram` (a picture or diagram open in the viewer), `toast` and
    `toast-stack` (one toast; three stacked, two offering Undo), `toast-over-sheet` and `toast-over-panel` (the stack over Settings and over the inbox), `hover-reference` and
    `hover-person` (the experimental hover cards: a request named in a comment, a reviewer), `queue-loading` (the queue's outline on a first load), `slowed-down` (the footer once a forge has asked Mrow to slow down), `first-run` and `first-run-one` (the card before any account works: neither tool signed in; one missing and one signed out; draw them at `--size 1240x820` and `760x820`), `all-accounts`, `all-accounts-mine`, `all-accounts-palette` and `all-accounts-offline` (both accounts in one list, Mine with a stack on each forge, the palette finding a request in any list of either, and one account down)). `MROW_SCENE_THEME=<rex theme id>` draws one in
    that theme. `MROW_SCENE_KEYS=mac` writes its keys as a Mac does (⇧⌘R for Ctrl+Shift+R, ⌃0 for
    Alt+0) on any platform, which `scripts/whats-new-demo.sh` sets for release media; only a
    headless run hears it, and it changes no key's meaning. Rune's own controls (the recorders of
    Settings → Shortcuts, a drawn menu's keys) keep the platform's names. Headless runs stay offline; set `MROW_ONLINE_IMAGES=1` to fetch avatars and pictures. Write these to a scratch
    dir, never into the repo.
    The header's tabs have three more: `tabs-overflow` (more tabs than fit; draw it at `--size 900x700`),
    and `tabs-reorder` and `tabs-reorder-overflow` (the same on the experimental strip that reorders).
    The experimental Insights sheet has four more: `insights` (a fuller queue), `insights-hover` (a
    day under the pointer), `insights-empty` (nothing loaded yet) and `insights-quiet` (a queue that
    loaded with nothing in it).
    Tips have two: `tooltip` (a header button's tip held open, its keys as keycaps) and
    `tooltip-custom` (the same once the command has keys of my own).
    `inbox-grouped` shows the inbox with grouped updates from both forges.
    What's New's demos: `whats-new` is the newest entry that has one, playing from its first
    chapter (`MROW_WHATS_NEW=<version>` shows that version's instead, and `--at <seconds>` draws
    any moment of the loop). A chapter held still, as a pick of its pill leaves it:
    `whats-new-inline`, `whats-new-split` and `whats-new-commits` (0.4.0's review commit by
    commit), and `whats-new-revisit`, `whats-new-threads`, `whats-new-finish` and
    `whats-new-accounts` (0.7.0's return to a review).
    `review-stack` shows the second of four open requests, two of them there for context.
  - Review-window scenes (`window-review`, `window-review-changes`, `window-review-find`,
    `window-review-gone`) put a
    request in a second window. Add `--window 'review:gitlab:fieldnotes/ledger!214' --size 1040x780`
    to draw that window (`--list-windows --scene window-review` prints its key); without `--window`
    they draw the main one.
  - Changed-picture scenes (the experimental Compare changed pictures): `image-diff` (side by
    side), `image-diff-swipe`, `image-diff-onion`, `image-diff-added` (one added, one deleted),
    `image-diff-svg` (over its lines), `image-diff-loading` and `image-diff-failed` (one refused,
    one too large). Their pictures are shapes drawn in `fixtures.rs`, encoded as the scene starts.
  - Frame timings: `cargo build --profile perf --features profile`, then run with
    `RUNE_FRAME_LOG=frames.jsonl` and `--script`/`--frames`. `MROW_ACP_LOG=<file>` logs the agent protocol.
  - Benchmarks: `target/perf/mrow --bench <folder> [label]` (perf profile, `profile` feature) replays
    a recorded queue (the old Swift app's `--bench-record` format) and writes `results-<label>.json`.
    Recordings are confidential; keep them in a scratch dir.
    `mrow --bench-ask <folder> [label] [turns]` needs no recording: it times the Ask chat on a
    fictional sixty-turn conversation (an answer streaming in, typing under it, scrolling through
    it) and writes `results-ask-<label>.json`; two turns is what the rest of the window costs.
- Web: `pnpm install`, `pnpm --filter @mrow/web typecheck`, `pnpm --filter @mrow/web build`.
- Formatting: `cargo fmt` (`apps/desktop/rustfmt.toml`); PRs fail on `cargo fmt --check` and on
  any compiler warning.

## Releases and CI

- Releases are manual only: `apps/desktop/scripts/release.sh [patch|minor|major|X.Y.Z]` runs
  `.github/workflows/release.yml`, which builds macOS arm64 (archive and zipped disk image, both signed and notarized) + Linux x86_64/arm64, then bumps
  the version, writes `CHANGELOG.md` (git-cliff, `cliff.toml`), tags `vX.Y.Z` and publishes the
  GitHub release with a signed `latest.json`. Commit messages are the changelog: use
  conventional commits (`feat:`, `fix:`, `perf:` appear; `(web)`-scoped and chores don't).
- The in-app "What's new" sheet reads `apps/desktop/src/data/releases.json` (newest
  first; `releases.rs` types it, and the site's `/changelog` shows the same entries); add the release's entry before running `release.sh`. A release with no entry shows no sheet.
  The same entry leads the GitHub release's notes (`mrow --release-notes <version>`). Release builds
  have no recorder, so `release.sh` then records the demo locally and adds the GIF to the notes
  (`scripts/release-demo.sh <version>` does it by hand). It also records the demo as web video
  into `apps/web/public/whats-new/<version>/` for `/changelog`; on `main` with nothing else staged
  it commits and pushes those files (`chore(web): What's New demo for <version>`), which redeploys
  the site, since the release workflow deploys it before the demo exists. Elsewhere it prints the
  git commands. The sheet's Full Changelog button opens the site's `/changelog` at that version.
  The recorder (`scripts/whats-new-demo.sh <binary> <out.gif>|--web <dir> [version]`) knows
  nothing of a demo but what `mrow --demo-timing [version]` prints: how long one loop is and when
  the poster's moment comes, from the beats the sheet plays. A new demo needs no script change,
  and its site media can be recorded and committed with its entry, as 0.7.0's were.
- Before `release.sh`, ship-check what's going out with `/emil-prep-for-prod` over the app and the
  site, translating its web checks to Rune (labels/roles, focus, Reduce Motion, placeholder and
  error views, debug output). It's an agent step, so it lives here and not in the script. Commit
  its fixes as their own `fix:` commits (`fix(web):` for the site) so they reach the changelog,
  then add the user-facing ones to the release's `releases.json` entry. Skip it for a release with no
  UI changes.
- The site deploys itself (`.github/workflows/deploy-web.yml`): on pushes to main that touch
  `apps/web`, and as the release's last job, since its download links name the version in
  `Cargo.toml`. It needs the `CLOUDFLARE_API_TOKEN` secret. Don't deploy by hand before a release
  is published: the links would point at files that don't exist yet.
- CI minutes are scarce: PR checks stay static and fast (fmt, `cargo check`, web typecheck,
  actionlint/shellcheck, `.github/scripts/hygiene.sh`), path-filtered, never on push/merge. Don't
  add builds, test matrices or macOS jobs to PR checks.
- The updater (`src/data/update.rs`) is on only in builds with `MROW_UPDATES=1`. It verifies
  `latest.json` against `packaging/update-key.hex` (Ed25519; the private key is the
  `UPDATE_SIGNING_KEY` secret). Changing that key file without the matching secret strands every
  installed copy.

## App architecture

- All forge access goes through CLIs (`glab`, `gh`) via `src/data/cli.rs`. Never handle tokens.
- Before any account works the card is `src/ui/first_run.rs` instead of "Pick a review": one row per
  forge saying where it stands and the next step (install it, sign in with `--hostname` for a host
  of Settings', switched off, or signed in). `data/first_run.rs` reads that from what the last fetch
  said: `Cli::executable`'s errors are "not installed" (`Cli::is_missing`), `Cli::tidy`'s rejected-token
  message is "signed out" (`Cli::is_signed_out`), and anything else (the network, a limit) leaves the
  old placeholder. Nothing runs a tool to find out. It goes when one account has a user.
- A rate limit is recognized in `Cli::tidy` from the CLI's own words (`src/data/limits.rs` cites what
  each prints) and comes out as one plain error ("GitHub asked Mrow to slow down. Try again after
  14:32."), which actions show as any error and the store matches (`limits::is_slow_down`). A refresh
  that lands one pauses that forge for the timers alone (`Store::refresh_auto`): until the time glab
  gave, else 1, 2, 4… up to 30 minutes, starting over at the next success. A person's refresh always
  asks. `gh` prints no reset time, so GitHub's wait is always the backoff.
- `src/data/gitlab.rs` and `github.rs` map each API onto the shared models in `src/data/models.rs`
  (`MergeRequest` is used for GitHub PRs too; `item.kind` is its forge). Views must stay
  forge-agnostic: use `kind.name()`, `.noun()` and `.reference_mark()` instead of hard-coding
  "GitLab", "merge request" or "!".
- Platform differences live in `src/data/paths.rs` (folders, tool lookup) and `src/platform.rs`
  (Dock badge, appearance, notifications through `rune-notify` on every platform). Commands and their keys are one table, `COMMANDS` in
  `src/ui/actions.rs`: the macOS menu bar on macOS, `on_key` elsewhere. Write shortcut hints with
  Mac glyphs through `components::keys`, which relabels them off macOS. Whatever writes a key for
  a person to read asks `platform::keys_as_mac()` and never `cfg!(target_os = "macos")`: a
  shortcut through `tips::keycaps` or `tips::menu_written`, a hint through `components::keys`.
- The Changes tab is a file list in a scroller of its own (`diff_view::FILES`) over one diff that
  fills the rest. `src/ui/detail/files.rs` roves focus over the list's rows (one Tab stop,
  rune-kit's headless tree keys and `treeitem` semantics). The toolbar's Hide Files
  (`detail::list_toggle`, `prefs.files_hidden`) folds the list to the toolbar, in Commits too. Which rows there are is still `src/data/file_tree.rs`'s;
  what's open is still `App::folders`. It also holds the experimental filter over the list (Settings
  → Experimental → Filter changed files, `prefs.experimental_file_filter`), which narrows the list
  to the paths typed and never the diffs. Scenes: `changes-tree-cursor` (the keyboard on a row),
  `changes-file-filter` (the filter narrowing the list).
- `src/data/exports.rs` indexes changed declaration lines (`pub` in Rust, `export` in JavaScript
  and TypeScript) by file. `src/ui/detail/exports.rs` uses that index for the file-list count and
  the disclosure under the file header, and the quick filter can show only those files. Each
  declaration links to its side of the diff; an edit can count on both sides.
- Every control is a Tab stop through `components::reach`, rune-kit's buttons and the ones drawn
  by hand alike: focus from the keyboard only, Return as Space, the accent ring (`reach_within`
  draws it inside a control that fills its row of a clipped card). In a review that's a file's
  fold head and Viewed, a thread's place, Reply and Resolve, a long file's "Show the diff", "Show more" under a file's last
  hunk, a
  failed load's Try again, the branch chip, a job that opens on the forge, on a return visit a
  file row's reason that goes to its thread (`since::marks`: why a file wants another look is on
  its row of the list, and the Since your review card is one line) and, while hover cards
  are on, the people at its head (`hover::person_stop`). A diff's lines and the faces down its
  threads stay out: C, N, P, R and E (resolve the thread the keys are on) reach those, and the diff
  itself is one stop, whose arrows move a line cursor that Return comments on. Rune's Tab walks only
  the rows that are built, so `src/ui/detail/walk.rs` sends a Tab that left the list, the diff or
  the Conversation on to the next row with a stop: a new kind of row with a control needs a line in
  `Drawn::stops`, and one in the diff needs a line in `diff_view::next_stop`. A stop every file or thread has (Viewed, a thread's place) keeps its tip for the
  pointer (`detail::down_the_page`), so Tab down a long page opens no card at each; one-off stops
  show theirs on focus. A comment box takes the caret through `detail::focus_draft`: a thread on a line has a
  card on both tabs, and only the open tab's builds its box.
- The What's New sheet (`src/ui/whats_new.rs`) plays its entry's demo on a timeline of chapters
  and beats, each beat a pose. `whats_new/demo.rs` says every demo's beats, lengths, stills and
  poster moment, and draws review commit by commit; `demo/returning.rs` draws the return to a
  review. Their code goes through `demo::code`, a `DiffView` that builds every row. A demo is a `releases::Demo` variant drawn with the app's own pieces over made-up data,
  on a stage that takes no pointer. `demo::moves` says which beats arrive with motion: a
  chapter's arrival always, and what happens inside one only where the app itself would move.
- A list moved through from the search field over it (the command palette, the reviewer picker)
  goes through `src/ui/listnav.rs`: rune-kit's headless `list_nav` says which keys are the list's
  (↑ ↓, ⌃N ⌃P, Page Up and Down; Home and End while nothing is typed), a press goes round the
  ends and a held key stops at them, and `listnav::rows` is the listbox that builds only the rows
  in view (`El::virtual_rows`), its options saying where they stand in the set. The field keeps
  the caret and names the row with `active_descendant`; what a row is, and its ranking, stay each
  list's own.
- `src/data/insights.rs` counts the queue already in memory four ways (how long reviews have waited
  on me, who is waiting, where my own stand, my reviews per day) against a clock it's handed, and
  writes each finding as a sentence; `src/ui/insights.rs` sets them beside rune-kit's `BarChart` and
  `LineChart` in a sheet. The charts are ink (`insights::ink`); clay is only what a chart's sentence
  counts, which `marks()` beside each `headline` says, laid over the kit's bars and line where the
  last layout put them (the kit colours a whole series at once). Experimental: behind Settings → Experimental → Insights
  (`prefs.experimental_insights`), opened by the Insights command. It never asks a forge, and its
  colophon says what the loaded queue can't show.
- A thread under a line of the Changes tab is one of the kit's annotations (`diff_view::under_line`): its line is tinted, and its card stands `THREAD_INSET` in with the fold mark in that margin (`threads::fold_mark`). In Split it stands in its side's column. The Conversation tab's cards have no mark.
- A thread folds to one row (`threads::folded`: faces, first words, replies, state; one Tab stop, which `next_stop` counts). The state is `App::thread_folds`, keyed "request id|thread id" like `folders`, true when open, kept while the app runs and not saved; with no entry `threads::starts_open` decides (a resolved thread folds unless something in it is unseen or pending or a reply is being written). Jumps to a thread (`go(Jump::Line)`), R and a resolve unfold or pin it; Fold Thread, Fold All Threads and Unfold All Threads are commands with no default keys.
- Find in a review (`src/ui/detail/find.rs`, matching in `src/data/find.rs`) is rune-kit's `FindBar`
  floating over the open tab. Experimental: behind Settings → Experimental → Find in a review
  (`prefs.experimental_find`); off, ⌘F is the queue's filter. It searches the diff's own lines, so
  folded and hidden files count and unfold when a match in one is stepped to; its highlights only
  paint, and `poll` keeps it true to the page.
- `src/ui/hover.rs` is the experimental hover card (Settings → Experimental → Previews on hover,
  `prefs.experimental_hover_cards`): one rune-kit `HoverCard` for the window, hung from a `!12` pill
  or a person's picture, timed by the kit's headless hover-card machine through `poll`. It says only
  what the store already has (`references` looks a number up in the lists; nothing is fetched), and
  a press, a scroll, a key or a change of review takes it down.
- A comment on several lines (`src/ui/detail/ranges.rs`): drag down the line numbers in Changes, or
  Shift-click one, and one comment goes on the lines between. Experimental: behind Settings →
  Experimental → Comment on several lines (`prefs.experimental_line_ranges`). The gesture and the
  lit lines are the kit's own selection; `ranges.rs` keeps what it picked to one side and one hunk.
  The kit finds the line under a drag from its row estimates and doesn't scroll at the edge, so over
  wrapped lines or a long way Shift-click is the exact one. A thread's lines are `Position::line_range`, in GitLab's shape (GitHub's `start_line` is
  put the same way); posting them is tested against the forges' documented shapes only.
- The Ask chat (`src/ui/ask.rs`) is one virtual list: `rows_of` says which rows the entries make,
  by entry id, and `chat_row` builds a row only while it's in or near the view, so a chunk of an
  answer or a key typed under a long chat costs what's on screen.
- Ask is reached from the review itself (`src/data/ask/review.rs` holds the fixed questions and the
  held-comments attachment). Every hunk header of an open request has Ask (attaches the hunk, asks
  nothing) and Explain (attaches it and sends `EXPLAIN_HUNK`; mid-answer it only fills the box).
  They're for the pointer, not Tab stops (a hunk repeats down the page); the commands "Ask About
   This Hunk" and "Explain This Hunk" (no default keys) act on the current hunk.
  The Finish Review panel's "Check my review" attaches my held comments (40 at most, 2,000
  characters each) and types `CHECK_REVIEW` into the box without sending: they're private drafts,
  so they leave only when I press Return, with the attachment shown and removable. A drafted
  comment's card offers Add to Review / Start a Review by `ask::card_action`, the comment box's rule.
- A changed picture (`src/ui/detail/image_diff.rs`) shows its old and new versions where a binary
  file says "No changes to show", and over an SVG's lines: side by side at one scale, under a
  divider that's a slider, or one over the other. Experimental: behind Settings → Experimental →
  Compare changed pictures (`prefs.experimental_image_diff`); the way of comparing is one setting
  (`prefs.picture_mode`). Each side is a file at a commit (`ImageSource::File`, read with
  `Forge::file_bytes` through the CLI, up to `PICTURE_CAP`), asked for once its row has been on
  screen and never offline; `ui::images` says what it came to (`Side`). The row is one height in
  every state. It's in file mode only: by commit, a picture keeps its notice.
- `src/ui/detail/diff_view.rs` draws every diff of the Changes tab with one rune-kit `DiffView` per
  request: its files in the order they're to be read and as the quick filter leaves them, a
  comparison between checkpoints, and Commits. `Entries` is the one map between the kit's file index
  (`e`) and what it stands for (`Entry::File(f)`, or `Entry::Section(c)`, a commit's head, which is
  a kit file with no lines); functions other modules call take `f`. `data/patch.rs` turns Mrow's
  files into the kit's. `follow` (in `poll`) builds and lays out a request's `DiffState` when its
  files, order, or two folds or more change, opening again whatever unchanged lines were open, and
  keeps its threads, comment box and lit lines in step; `detail::go` drives it for every jump. What stands under a file's header (exports, an SVG's
  pictures, the author's note, "Show the diff") is `under_header`, drawn on the row after it, since
  the kit pins a header only once its whole row has scrolled away. Ask and Explain are laid over the
  hunk's header by `decorate_row`, and so is `more` put under a file's last line: the kit draws
  nothing for the lines after the last hunk until it has the file's text, so "Show more" stands
  there, wherever `goes_on` says the file may go on, and reads it. A place in Changes is a file and a row within it
  (`row_in_file`). A file's index `f` means nothing without its list: a comparison between
  checkpoints has fewer files than All Changes, and commits have others again. `Jump::File` is a
  place among the files on show and `Jump::Whole` one in All Changes, which is what threads, the
  review panel and Since your review go by. `order::Rank` is a place in the order files are drawn
  in, `App`'s `FoldKey` says which of the three lists a fold is of, `guide::viewed` reads the marks
  of the list on show, and `Spy::follow` moves the marks when the list changes. The kit writes
  zero-width spaces into long lines, so a test comparing drawn code strips them.
- Inline is the kit's unified layout of other lines: `patch::inline` makes a removed line and the
  added one the kit paired it with, when `styler::edit` reads one as an edit of the other, one
  unchanged line holding the new text. So the kit gives the row both numbers, one cursor stop, the
  new text to copy and the threads of either line. A row is an edited one when its two numbers are
  two of Mrow's lines. The files as parsed stay in `Shown::parsed` meanwhile, for the way back.
  `src/ui/detail/line_rows.rs` adds what the kit doesn't draw, in place in the kit's own row, from
  `decorate_row`: the struck words, the tint, the screen reader's label, and in every layout the
  sign beside a changed line's numbers, in the room the kit leaves there. It also has a long line
  wrap as code: set in where it goes on, marked there, and no operator cut in two. A row it has
  dressed is kept for as long as the kit keeps its own.
- A copy from the diff is the lines' own text (`src/ui/detail/copying.rs`), read from the rows as
  they're laid out, so neither a line that isn't drawn nor the size of the diff cuts it short: a
  removed line counts in Unified and Inline, and Split copies the column a drag began in or a click
  picked (`Shown::picked`). What stands between the lines isn't among them.
- `src/ui/detail/hunks.rs` tracks the hunk keyed by the first visible diff row, or the one a jump
  aimed at until the reader scrolls. L and H move between hunks, within a single commit in
  Commits mode. Commands reach the current file, its context, and the hunk's first changed line.
  Go Back keeps 16 places per request in memory (`detail::history`).
- The top of the Changes tab is built to keep code on the first screen. Under a review's bar is one pinned strip (`detail::moved::strip`, `strip_words`, `strip_button`): the notice that new commits arrived and the quick filter's "N hidden" are rows of it, and a new pinned row must be one too. "Since your review" (`src/ui/detail/since.rs`) is a head of one line and at most three files, ranked, with "N more" for the rest. Below the Wide room the list's toolbar stays one line (the diff's layout is `detail::diff_menu`). In the Wide room the quick filter's chips go on that toolbar while they measure to fit (`detail::chips_on_toolbar`, from `App::card_width`: whole, tight with the viewed bar gone and the reading order's menu as "Order", or that with the diff's layout as the menu a narrow card has), and keep their own row only when they don't; anything added to the toolbar must be counted there, which `a_wider_card_never_has_the_taller_toolbar` checks.
- Reading a review (`src/ui/detail/guide.rs`) is on for every open request I review (`guide::guided`): the Overview card (`guide::overview`, which leads with Since your review when there is one), the reading order (`guide::applies`: only while a file changed again or the author's walkthrough names one; `prefs.reading_order` turns it off from the line over the list, `guide::order_line`, or on a return visit from `guide::order_menu` in the list's toolbar), V going on through it and back to Overview, and the author's notes. What stays behind Settings → Experimental → Checkpoints and function analysis (`prefs.experimental_guided_review`, the key's old name kept) is `guide::local_tools`: checkpoints saved on this device, comparing two revisions and Analyze functions, all read from a clone. A new control of the first kind must not read that preference.
- `src/data/mine.rs` works out where each of my own merge requests stands (`Standing`), its
  one-line next step, and stacks (requests targeting each other's branches), from the shared
  models only. The store turns that into the Mine list's lines; `src/ui/mine.rs` draws them.
- All accounts (the account switcher's last choice, ⌃0 or Alt+0; `prefs.all_accounts`, only while two
  accounts are enabled) puts both queues in each list. `Store::combined()` says so; `open_view`,
  `done_view` and `mine_view` are what the lists draw from (`open`, `done`, `mine` stay the account
  on show's), and `store.forge` goes on being the account on show, which selecting a row doesn't
  move while combined. Every action goes by the request's own `item.kind()` and `item.cli()`, never
  `store.forge`; who I am is `me_of(item.kind())`. Rows then open their meta line with the forge's
  mark (`mark` through `sidebar_row`, `quiet_row` and Mine's `item_row`). The palette's "Go to"
  searches `Store::listed_everywhere` (all four lists of every enabled account) and `go_to` opens a
  pick in its list and, unless combined, its account. Self-tests read which CLI an action reached
  from `cli::TAPE`.
- The queue (`src/ui/sidebar.rs`) is a list box that keeps the keyboard itself: its rows are
  `option`s that never take focus, the selected one named with `active_descendant`, each with its
  place among the requests (`places`). The keys go through `sidebar::stops`, the rows they can
  stand on in the order drawn: rune-kit's `list_nav` decodes the arrows, Home, End and the paging
  keys, which stop on the heads of folds and stacks too; j and k step through requests alone. A
  head is a real button (`sidebar::head`) the arrows focus, so a new kind of head needs a `Stop`.
  The inbox's list (`src/ui/inbox.rs`) takes the same keys with the keyboard on a request's row.
  A first load draws `sidebar::loading`, rune-kit `Skeleton` rows as tall as the list's row estimate.
  The filter over it shows its keys on its own face (`sidebar::filter_keys`): the command's keycaps at the
  field's end while it's empty and the caret is elsewhere, inert and hidden from a screen reader, which
  hears them as the field's description. They show only where the field (`filter_room`) holds its
  placeholder whole with 12 points clear of them, so a narrow sidebar keeps the words.
- Unsent comments are kept in `drafts.json` (`src/data/drafts.rs`). A draft on a line belongs to
  that line: it's kept with the line's own text and the head (`Mark`), and whenever the diff under
  it is another one (a launch, a push, a reload) `find_line` puts it where the line is now, or on
  no line. `Saver::follow` does that for the drafts in memory each poll, so a `DraftKey::Line`'s
  index never outlives its diff. It works out where every draft goes before moving any, so two
  are in each other's way only when they'd end on the same line (then it's neither's), never
  because of the order they're looked at in; a draft on a line the diff leaves out (`Context`) stands only
  while the head does. One that can't be placed is *unplaced*: kept in the file, and shown by
  `src/ui/detail/unplaced.rs` as a row of the pinned strip with Copy and Discard (scene
  `unplaced-draft`). Nothing there posts, and only Discard or the thirty days lets one go.
- Toasts: `store.show(text)` says one and knows nothing of how it looks; `src/ui/toasts.rs` takes
  them each poll into rune-kit's `ToastStack` (stacking, one said again rings, timers held while
  the pointer or keyboard is on the stack or the window is hidden). A toast offers Undo only through
  `store::Reversal`, which is for changes kept on this device (snooze, mute): never one a forge heard.
  The stack is drawn over the sheets and panels, and while one is open it's placed as part of that
  modal (`anchored_scope` on `overlay::front`'s key), so Undo is pressed over it instead of closing it.
  Each is a kit `Toast` drawn as a pill no wider than its words (360 points at most), with Undo on
  the message's own line and no close button; a window shows one per 200 points of its height, three
  at most. People are told "messages", never "toasts". `poll` announces a message once and the
  toast is a status that doesn't speak, so nothing is said twice. ⌘Z runs the Undo command while a
  message offers it: `on_key` answers, never a menu key equivalent, which would take ⌘Z from text fields.
- Tips are Rune's `El::help` in rune-kit's compact tooltip look, set once for the window
  (`tips::look`, kept on `ui::Look`; `ui::view` hands it to `Cx::help_look`, and any other window's
  view must too). The look brings the timing: 600 ms, at once within 300 ms of one hiding and on
  keyboard focus, and no fade under Reduce Motion. Keys never go in a tip's words: `src/ui/tips.rs`
  draws them after as keycaps (`.tip(text, keys)`, `.tip_for(text, command)`, `Tip` for rows), from
  `actions::keys_for`, so my own shortcuts show, and tells a screen reader the keys once, as the
  control's shortcut. A control whose face already says the words gets a tip only for its keys
  (`.tip_if_keys`), and text that may be cut short gets `help_when_truncated`. Since the keyboard
  landing on a control opens its tip, that is for Tab stops only. What the arrows move through
  (the header's tabs on both strips, a review's tabs, the queue's fold and stack heads through
  `sidebar::head`, the file list's rows) has its tip for the pointer alone: `Tip::for_pointer` lays
  it over the control on a layer that takes no focus (`Tip::cover`, placed under any part with a
  tip of its own), and `detail::path_tip` puts a file row's on its name. A pane's divider has two:
  its keys when the keyboard lands on it, its gestures under the pointer.
- What floats over the window goes through `src/ui/overlay.rs`: `overlay::sheet` (rune-kit's
  `Dialog`, centred over a scrim: Settings, What's New) and `overlay::Panel` (rune-kit's popover
  surface hanging from a control: the inbox, the review panel, the reviewer picker). Their surface,
  hairline, scrim and shadows are mapped once in `Pal::kit()`. Each closes itself on Escape through
  its modal, the topmost first, so `actions::on_key` only steps aside for them.
  `overlay::front` names the one in front (a new sheet or panel goes in it), and `overlay::follow`
  closes the review panel or the reviewer picker once its request is no longer the one on the card.
- `src/ui/windows.rs` is the experimental review windows (Settings → Experimental → Review
  windows, `prefs.experimental_windows`): a request in a Rune shared window of its own. Each has a
  `Seat` (its request as the selection, its own palette, lightbox, drawn menu, review panel,
  reviewer picker, find, hover card, snooze calendar and stack of toasts, and its own clock) that `App::turn_scope_with_key` swaps into `App` for that
  window's turns, so everything that reads `store.selected()` acts on the window's request. A new
  field on `App` that's one-per-window belongs in `windows::Stage`; one keyed by request stays
  shared. Commands run through `actions::dispatch` whatever keys they have, which hands the
  queue's, Ask's and the sheets' (Settings, Insights) to the main window (`windows::place`);
  what the store says goes on the stack of the window in front (`Windows::hears`);
  `store.windowed` keeps a windowed request's changes and threads across a refresh,
  the page's rows are kept for each request on screen and read by request (`detail::kept_page`), so
  one window's keys never find another's rows, and
  `windows::on_screen` is every request some window shows, for anything that lets go of what's
  off screen (`ui::rest`). The saved window frame is the main window's alone.
- The header's Search field (`ui::search_button`) is the pointer's way into the command palette: a
  200-point field at wide sizes, its icon in a compact window, with the palette's keys on its face
  or in its tip and a tip that says what it finds. It never filters: ⌘K and ⌘F are the queue's
  filter (and Find in a review), whose field is the sidebar's. It stays enabled on the first-run
  card, where the palette still runs commands.
- The header's tabs are `src/ui/tabs.rs`: a hand-drawn row made a tab list by Rune's headless
  `aria_tab_list`/`aria_tab` (arrows move focus, Return opens: showing a request marks it read). It
  squeezes tabs to 88 points, and only when they still don't fit becomes a scroller with faded edges.
  Experimental, behind Settings → Experimental → Reorder tabs by dragging
  (`prefs.experimental_tab_reorder`): the same tabs on rune-kit's `TabStrip` (`movable`), which
  moves them by a drag or ⌥← and ⌥→ and keeps the order (`Store::move_tab`). That strip reads its own
  kit (`tabs::kit`: Rune's title, dot and separators clear) and `movable_tab` lays Mrow's label, dot
  and close button over each tab, so the two look alike; change a tab's look in both.
  A review's own tabs (`detail::bar`) are Rune's headless `Tabs` around `ChromeButton`s.
- The sidebar's divider and Ask's are `src/ui/panes.rs`: separators made of the pieces rune-kit's
  `SplitView` is made of (`PaneState` for a width in its range and its default, the headless
  `split_drag` machine for the pointer and the arrow keys, `Grip` for a drag whose release is
  lost), inside Mrow's own shell. The widths stay `App::sidebar_width` and `ask_width`, saved to
  the same settings on release; `motion::dock` still opens and closes the panes, and a drag stops
  at a pane's narrowest instead of closing it.
- High-frequency changes (tab switches, list moves, per-line hover buttons) land instantly; keep
  motion for occasional transitions.

## Rules

- Screenshots and bench fixtures contain confidential work data. Never commit them or copy them
  into `apps/web`; use fictional data.
