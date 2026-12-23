# Mrow

The GitLab merge requests and GitHub pull requests waiting on your review, in a native app for macOS
and Linux. It's written in Rust and drawn with [Rune](https://github.com/anomalyco/rune), Anomaly's
GPU UI library. Warm paper in light mode, neutral ink in dark, one clay accent; Inter for the
interface and Geist Mono for code.

All forge access goes through the `glab` and `gh` CLIs, which keep their own tokens; Mrow never
sees them. It keeps its settings, unsent comment drafts and a cache of the last queue and
recently opened requests on disk, and talks to nothing but those CLIs and the Ask agent you pick
(Cursor's agent, Claude Code, opencode or pi). Pictures in descriptions and comments are fetched
with `curl` (GitLab uploads go through `glab` and are cached). Release builds also fetch
`latest.json` from this repository's GitHub releases with `curl` every few hours, sending no
more than a `Mrow/<version>` user agent (Settings → Updates turns that off).

## Install

The latest release, for macOS (Apple silicon) or Linux (x86_64, arm64):

```sh
curl -fsSL https://mrow.wania.app/install | bash
```

Release builds update themselves: a new version downloads in the background, is checked against
the signature and checksum in its release, and goes in place when you click **Restart to Update**
in the sidebar (or in Settings). `mrow --update` does it from a terminal, and `mrow --version`
says which you have. If Mrow sits somewhere it can't write (say `/usr/bin`), it says so and
points you at the release instead.

## Build it

You need a Rust toolchain and a signed-in `glab` (`glab auth login`) and/or `gh` (`gh auth login`).
Run these from `apps/desktop`.

**macOS 15+**

```sh
scripts/install.sh       # release build into ~/Applications/Mrow.app, then opens it
scripts/bundle.sh        # dist/Mrow.app, without installing
scripts/dmg.sh           # dist/mrow-macos-aarch64.dmg from that bundle (releases zip it as mrow-<version>-macos-aarch64.zip)
```

**Linux** (X11 or Wayland, with a Vulkan driver)

```sh
# Debian/Ubuntu build packages; Fedora: libxkbcommon-devel wayland-devel
sudo apt-get install libxkbcommon-dev libwayland-dev pkg-config
scripts/package-linux.sh             # dist/mrow-linux-<arch>.tar.gz
scripts/package-linux.sh --install   # also into ~/.local (bin, desktop entry, icon)
```

At run time it needs `libxkbcommon-x11-0` and a Vulkan driver (`mesa-vulkan-drivers` covers
Intel, AMD and software rendering).

**Linux tarball from a Mac**: `scripts/docker-linux.sh` builds it in a Debian container, for the
container's architecture (arm64 on Apple silicon). Use `PLATFORM=linux/amd64` for x86_64.

On Linux, settings live in `~/.config/mrow` and scratch files in `~/.cache/mrow` (or the
`XDG_*` folders). Notifications work on both (on Linux through the desktop's notification daemon); the Dock
badge is macOS-only for now.

## What it does

- **Two accounts, one switcher**: GitLab and GitHub each have their own queue, and the switcher at
  the top of the sidebar flips between them or chooses **All accounts**, which puts both queues in
  every list and marks each row with its forge. Both refresh together, so the badge and
  notifications cover both. Turn either off, or point it at a self-hosted or Enterprise host, in
  Settings. The command palette's **Go to** finds a request in any list of either account; the
  **Search** field in the window's header opens it, as ⇧⌘P does.
- **Four lists**: *To review* (your turn), *Reviewed* (you approved, commented or asked for
  changes, still open), *Mine* (the ones you opened) and *Done* (merged or closed recently). The
  review lists are grouped by when you were asked: Today, Yesterday, This week, This month, Older.
- **First run**: when no account works yet, a card says for each forge whether its tool is
  missing, at the wrong path, switched off in Settings, or installed and signed out. It gives the
  next step (an install or sign-in command to copy, or a link) and **Check Again**, and goes once
  one account is signed in.
- **Mine**: your own requests sorted by whose move it is: *Your move* (ready to merge first, then
  changes requested, a failed pipeline, conflicts, open threads), *Waiting on reviewers* and
  *Drafts*. Each row says its next step, and the marks above the list filter by standing. A
  request of yours opens on that next step, with the button for it: **Merge** (it asks once more
  first), **Merge When Ready** (the forge's auto-merge) or **Mark Ready**. Its page ends with
  what's left before it merges; a line there goes to what it names (the open thread, the
  pipeline, the part below it in a stack).
- **Stacks**: requests that target each other's branches show as one group, bottom first. A stack
  shows the parts that are on you and folds the rest into a count; click the fold or the stack's
  name (or press →) to see every part. **Merge the Stack** on a ready bottom part merges it,
  then each part above it as soon as that one is approved and green, and stops at the first that
  isn't. Mrow has to stay open while it does. On a review, Overview shows where the request sits
  in its stack, including context parts you weren't asked to review, and jumps between them.
- **Reviews**: three tabs under a bar that keeps Approve / Revoke and the way out to the forge
  in reach. Overview is the ask and the description rendered natively; Changes is the list of
  files (by folder past eight, the folders open as deep as fits the first screen), then every
  file's diff with syntax highlighting and line numbers (comment threads under
  their line); Conversation is every thread, then a comment box. Each tab keeps its place, a
  thread's file and line jump to that line in Changes, and each file shows its thread count,
  filled when there's a reply you haven't seen.
- **Tabs**: keep several reviews open; a single click previews, a double click keeps.
- **Ask**: a chat with the coding agent you choose — Cursor's agent, Claude Code, opencode or
  pi — about the open review, beside the card. On your own requests, Settings → Ask can let the
  agent edit files and run commands in a checkout of the branch; opencode only reads. Comments
  the agent drafts post only when you approve them.
- **Inbox**: the bell at the top of the sidebar counts requests with something new since you last
  looked, one row per request grouping its updates: a review asked of you or asked again, new
  commits on a request you asked changes on, a reply to you, a mention, and on your own requests
  an approval, changes asked for, a failed pipeline, new threads, ready to merge, merged or
  closed. Click a row to open the thing that changed (the thread, the failed job, the new
  commits); mark one or all done, or press Delete on a row. Mrow works these out by comparing each
  refresh with the last, so the first refresh finds nothing and your own approvals and merges
  don't count.
- **Notifications**: one per request when something set to Notify happens (review requests and
  re-requests, new commits pushed, changes asked for, a failed pipeline, ready to merge, replies
  to you and mentions, by default). Settings → Notifications sets each kind to Notify, Inbox or
  Off.
- Unread dots (on Mine, from the inbox), a badge with what's waiting on you, and a refresh every
  5 minutes (configurable) and whenever you come back to the app.

GitHub keeps no per-reviewer state, so yours is pieced together from review requests and your
latest review. Revoking an approval dismisses your review, which needs maintainer rights there.

## Finishing a review

**Review** (⇧⌘R) opens the Finish Review panel before anything goes out. It lists every comment
held in your review, in the order Changes shows its files, with **Edit** and **Delete**, how many
files you viewed, and the keys for Comment (⌘↩), Approve (⇧⌘↩) and Request Changes (⌥⌘↩). The
summary is in the panel too; nothing posts until you choose one of the three.

When you comment on a line, reply to a thread or comment on the whole request, you can start a
review or add the comment to your pending review on the forge instead of posting it at once.
Held comments and replies stay there, shown in place in the diff and the conversation, until you
submit the review. GitHub can't hold a comment on the whole pull request or a reply to a
conversation comment in a review, so those post straight away and the summary stands in.

## Since your review

After you submit a review in Mrow and the author pushes again, **Since your review** in Overview
and Changes list the files to revisit: patches that changed, files new to or gone from the diff,
unviewed files, unseen replies in your threads and threads left on older lines. Mrow compares
against your Viewed marks and the file list saved with the review, and says when it lacks enough
information to compare. In Changes the card is one line, and each file’s own row in the list says why it wants another
look, the most pressing reason first; an unseen reply or a thread on older lines opens that thread.
This works without a clone and without any experiment.

## Reading a review

On an open request you review, Overview ends in one card. On a first visit it says how many
files there are and, when the author wrote a walkthrough, how many steps; **Start Reading** opens
the first file. After you've viewed some files, or the author has pushed again, it reads
**Continue Reading**, and leads with what changed since your review. Nothing needs switching on.

Changes lists the files in reading order, but only when the request gives one: files changed
since you viewed them come first, then the author's walkthrough, then the other files in the
forge's order. A line above the list says why ("2 walkthrough steps · 3 other files"). Choose **As the forge
lists them** there to turn it off; Mrow remembers the choice. On a return visit, where Since your
review has already named the files, the choice sits in the list's toolbar and the line is left out.
A request with no walkthrough and no file to revisit lists its files as the forge does. J and K
follow whichever order shows. Press **V** in Files to mark the current file viewed and go on;
while a reading order applies, after the last visible file you return to Overview, which says how many files the quick filter
is still hiding and offers **Show All**. Mrow tracks paths and patch digests, so renames can
appear as new files and rebases can bring files back.

Authors can use **Edit** on their own request (or the **Edit Title and Description** command) to
add a Markdown walkthrough.
Use exact repository paths in backticks. For example,

```md
## Review guide
- `src/export/cursor.rs` — Check how the cursor advances
- `tests/export_paging.rs` — Verify the empty batch case
```

Mrow reads up to 24 unique steps. The author's notes appear above the matching diffs.
A path outside the diff never opens a local file.

## Checkpoints and function analysis (experimental)

Turn on **Checkpoints and function analysis** in Settings → Experimental. It reads your local
clone, so it isn't on for everyone; the setting is the old Guided review switch.

### Compare two revisions

This also saves a local comparison checkpoint after an approval or a submitted
review. Use **⋯** in Changes to save or clear this checkpoint manually. After another
push, use **Since checkpoint** in the Changes toolbar for the local comparison.
Switch to **All changes** to comment on lines in the forge diff.
Viewing a partial patch leaves the full file unviewed unless the patches match.

Comparison reads both commits from the clone configured in Ask. It never checks out
a branch or fetches. A rebase can include upstream changes. Without a checkpoint,
**Analyze functions** compares the request base and head.

Expand the function count under a file to see changed functions and possible callers.
Tree-sitter recognizes named Rust, JavaScript and TypeScript functions. A unique
identical body suggests a move or rename. Matching calls by name in changed files can
miss macros, dynamic dispatch and unchanged callers or include unrelated matches.
Comparisons are limited to 100 files, 200 hunks and a combined 12 MB budget. Source
blobs over 1 MB or beyond the remaining budget are skipped for syntax analysis.

**Ask** on a hunk attaches a short excerpt to your draft. Remove the attachment or
type a question and send it to your configured agent. Attaching code sends nothing.

## Quick filter in Changes

In Files, chips under the Files and Commits switch hide **Tests**, **Stories** and **Generated**
files, with the number in each category; they hide the files from the list and their diffs, and
the choice is remembered for every request. While anything is hidden, a line above Changes says
how many files are hidden and how many open threads are on them, with **Show All** to bring them
back. This needs no
experiment switched on. The **Exported changes** chip shows only files whose exported
declarations changed.

## Exported changes

In **Changes**, a file's **exported** count marks changed lines starting with `pub` in Rust
or `export` in JavaScript and TypeScript. Expand the count under the file header to jump to
those lines. A changed declaration can count on both sides of the diff. The **Exported changes**
chip in the quick filter shows only files with those changes.

## Keys

On Linux, Ctrl stands in for ⌘, and the account switch is Alt+1 / Alt+2 / Alt+0.

| | |
|---|---|
| ⌃1 ⌃2 ⌃0 | Account 1, account 2, All accounts |
| ⌘1 ⌘2 ⌘3 ⌘4 | To review, Reviewed, Mine, Done |
| → ← | In Mine: show every part of a stack, fold it again |
| ⌥⌘1 ⌥⌘2 ⌥⌘3 | The Overview, Changes and Conversation tabs |
| ⇧⌘P, or the header's Search field | Command palette: run a command, or go to a request in any list |
| J K | Next / previous file in Changes |
| L H | Next / previous hunk in Changes |
| ⌘[ | Go back to the place before a jump in this review |
| N P, ⇧N ⇧P | Next / previous open thread, all threads |
| V | Mark the file viewed and go on to the next in the order showing |
| R C E | Reply to the thread, comment, resolve or reopen the thread |
| ⇧⌘R | Finish Review |
| ⌥⌘] ⌥⌘[ | Next / previous review |
| ⌘K, or ⌘F (finds in an open review with Find in a review on) | Filter the list |
| ⌘R | Refresh |
| ⇧⌘I | Inbox |
| ⌘O | Open in the forge |
| ⇧⌘A | Approve |
| ⇧⌘C | Copy link |
| ⌘T, ⌘W, ⌥⌘W | Keep in a tab, close the tab, close the others |
| ⌃Tab, ⇧⌘] ⇧⌘[ | Next / previous tab |
| ⌘↩ | Post or hold the comment; in Finish Review, Comment |
| ⌘Z | Take back a snooze or mute while its message is up |
| ⌃⌘S | Toggle the sidebar |
| ⌘L, ⇧⌘L, ⌥⌘L | Ask an agent, new chat, choose the model |

## Development

```sh
cargo build && scripts/test.sh
target/debug/mrow --queue github        # live, read-only check of a forge mapping (or gitlab)
target/debug/mrow --scene to-review --size 1240x820 --snap out.png   # fictional scene to PNG
```

`src/data` holds forge access (`cli.rs`, `gitlab.rs`, `github.rs`), the models and the store;
`src/data/paths.rs` is where per-platform folders and tool lookup live. `src/ui` is the view.

To see why an agent or a window misbehaves: `mrow --ask-models [question]` checks the Ask agents,
`MROW_ACP_LOG=<file>` logs what they and Mrow say to each other, and `~/.cache/mrow/rune.log` keeps
what Rune reports about itself.

To time it, build with `cargo build --profile perf --features profile`. `RUNE_FRAME_LOG=frames.jsonl`
with `--script` and `--frames` writes each frame's timings, `mrow --bench-ask <folder>` times a long
Ask chat on made-up data, and `mrow --bench <folder>` replays a recorded queue. Recordings are
confidential: keep them out of the repository.

`src/data/update.rs` is the updater. Only builds made with `MROW_UPDATES=1` (the release
workflow sets it) update themselves. To try an update before publishing it, point a release
build at a folder holding `latest.json`, its `.sig` and the archive:
`MROW_UPDATE_FEED=file:///path/to/feed mrow --update`. The manifest must still be signed with
the release key.
