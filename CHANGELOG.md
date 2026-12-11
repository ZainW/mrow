# Changelog

What changed in each release of the Mrow app.
## 0.6.0 (2026-12-11)

### New

- Panes, sheets and popovers move instead of snapping

### Fixed

- A changed account refreshes the queue however Settings closes

## 0.5.0 (2026-12-10)

### New

- Favourite and default reviewers (#48)
- Hide tests, stories and generated files in Changes (experimental) (#51)
- An experimental Shape tab that reads a request as projections (#52)
- Reference links, streamed answers and rune-notify banners

### Fixed

- Select and copy across lines in the Changes view (#49)
- Open pop-up menus on Linux (#50)
- Reach the new controls by keyboard, and read them in the light theme
- The Shape tab's own states, and the page it leaves behind
- The Shape ledger draws at most a screenful, not a monorepo
- Shape's states, favourites across hosts, and light-theme contrast

## 0.4.1 (2026-12-06)

### New

- What's New entries live in releases.json, and release-demo.sh records the demo for the site

### Fixed

- A closed palette or title editor stays closed when its field blurs
- Small text in the light theme, hovered buttons and changed-line numbers are easier to read
- The reviewer picker stops at the last person and keeps the pick in view
- Added and removed counts line up in columns, and code blocks scroll instead of wrapping
- Waiting and snoozed requests show two lines of title, and a failed pipeline shows an X
- Toasts no longer cover the tabs, and an empty To review says you're caught up
- The inbox fits its events, and notification settings say what they do
- Settings help and muted text in the dark theme are easier to read, and settings controls are named for screen readers
- Ask's send and stop buttons are readable in every theme
- The reviewer picker shows it's searching instead of "Nobody matches"
- Screen readers announce toasts
- Pressing Edit while a title or description is saving keeps the edit
- Try Again in Ask keeps the message you hadn't sent

## 0.4.0 (2026-12-05)

### New

- Swap between 41 Rex themes from a redesigned settings sheet (#33)
- The agent can edit and run commands on my own requests (#32)
- Review a request commit by commit, and unified/inline/split diffs (#34)
- A What's New sheet after each update, with a live demo of review by commit
- GitHub releases lead with What's New and a GIF of its demo, and the sheet links the changelog

### Fixed

- Settings run from the command palette no longer reopens the palette
- The Files/Commits switch stays put, and commit review labels say less

## 0.3.1 (2026-11-23)

### Fixed

- Open threads no longer hold the merge of an approved request (#31)

## 0.3.0 (2026-11-23)

### New

- Open threads don't block merging, and actions show as done once the forge confirms them (#20)
- Steer the Ask agent mid-answer (#21)
- Command palette, review keys, file folders, snoozing, and opening filled from disk (#23)
- Requests I asked changes on wait in a fold until the author pushes (#28)

### Fixed

- Rune update, and macOS no longer aborts on an accessibility query about itself (#19)
- The inbox count sits beside the bell instead of over it (#24)
- Claude runs on Claude Code itself, with its own model list (#25)
- Comments drafted in Ask post on their lines instead of the whole request (#27)

### Faster

- Faster releases: notarize the macOS image once, and quicker Linux packages (#18)

## 0.2.0 (2026-11-16)

### New

- A review in three tabs instead of one long page (#14)
- Finish a review in the app: resolve threads, pending reviews, and Request Changes (#15)
- Pipeline jobs with per-job retry, diff context, editing my comments, managing my own requests, loading ahead, and Mermaid diagrams (#16)

## 0.1.1 (2026-11-14)

### New

- A disk image for macOS beside the archive, to download and drag into Applications (#9)

### Fixed

- Sign and notarize the macOS release with a Developer ID (#11)

## 0.1.0 (2026-11-13)

### New

- Mrow, the reviews waiting on you from GitLab and GitHub, for macOS and Linux
- Ask Claude, opencode or pi, and post the comments they draft after you approve them (#4)
- One Mrow per user on Linux; Rust 1.100, the latest Rune and newer dependencies (#5)
- Mine, your own requests by whose move it is, with stacks that fold to what's on you
- Merge your own requests, turn on auto-merge, mark a draft ready, and merge a stack from the bottom up
- An inbox behind the bell for what changed, and notifications per kind of event, on macOS and Linux
- Charis SIL for reading text on macOS and Linux, and type sizes on whole points
- A review as one page with a contents rail, thread counts per file, and J and K to step through it
- Your own requests on the one page too, ending with what's left before they merge, and a slimmer contents rail
- A narrower queue by default, with tabs that wrap instead of clipping when it is dragged narrow

### Faster

- A contents rail that builds only the rows in sight, so a request touching thousands of files scrolls like a small one

